//! One-to-one messages over the encrypted channel: send, receive, drop
//! duplicates, delivered/read receipts, and burn-after-read secrets.
//!
//! [`Messenger`] owns the trust book, the database and one channel per peer.
//! It listens for incoming channels, and dials out when there is something
//! to send. The UI hears about everything through [`UiEvent`]s.
//!
//! Rules it enforces:
//! * chat messages always go through the outgoing queue: they are stored as
//!   `Queued`, and one pump thread sends them in the order written whenever
//!   the contact is reachable (see `offline-delivery`);
//! * nothing is sent to a `KeyChanged` contact, nor over a channel whose
//!   handshake proved any key other than the contact's;
//! * messages are only accepted from a key that is exactly a contact's key;
//! * in hidden mode only verified contacts may connect in;
//! * secrets never touch the database.

pub mod files;
pub mod secret;
pub mod wire;

#[cfg(test)]
mod files_tests;

pub use files::{RESUME_WINDOW, TransferInfo};
pub use secret::{READ_TIME, SecretStore};
pub use wire::{MAX_BODY_BYTES, MAX_QUOTE_CHARS, REACTION_EMOJI, Wire, new_message_id};

use crate::channel::{
    Capabilities, Channel, ChannelError, ChannelReader, ChannelWriter, HANDSHAKE_TIMEOUT,
    HandshakePayload, PeerInfo,
};
use crate::db::{
    Database, DbError, Direction, MessageId, MessageStatus, QUEUE_EXPIRY_MS, Reactions,
    StoredMessage, StoredQuote, now_ms,
};
use crate::discovery::{Discovery, may_connect};
use crate::identity::{Identity, PublicId};
use crate::profile::avatar::Avatar;
use crate::profile::cache::DEFAULT_CACHE_BYTES;
use crate::profile::{
    AvatarCache, AvatarError, AvatarFetcher, AvatarHash, Profile, ProfileBook, SignedProfile,
    normalize_avatar, verify_received_avatar,
};
use crate::transfer::{DataMsg, TransferId, TransferStatus};
use crate::trust::{Contact, ContactId, HandshakeCheck, Observation, TrustBook, TrustState};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const POLL: Duration = Duration::from_millis(50);

/// Our sent messages can be edited or unsent this long after they were
/// written (ms).
pub const EDIT_WINDOW_MS: i64 = 15 * 60 * 1000;
/// Leeway a receiver allows on top of [`EDIT_WINDOW_MS`] (ms).
const EDIT_LEEWAY_MS: i64 = 60 * 1000;

/// "Typing" repeated sooner than this for the same contact is not sent.
pub const TYPING_EVERY: Duration = Duration::from_secs(2);
/// How long a "typing" shows without a new one (the UI's timer).
pub const TYPING_SHOWN_FOR: Duration = Duration::from_secs(6);

/// The queue pump also wakes this often by itself, as a safety net for
/// retries that no presence change triggers.
const PUMP_EVERY: Duration = Duration::from_secs(30);

/// Most messages that may wait for one contact.
pub const MAX_QUEUED: u32 = 200;

/// Most people one message or file offer may be sent to at once.
pub const MAX_RECIPIENTS: usize = 100;

/// The outcome of a send to several people, one entry per person.
pub type PerRecipient<T> = Vec<(ContactId, Result<T, SendError>)>;

/// How long shutdown waits for queue workers still connecting. A worker
/// stuck in a connect gives up by itself once `stop` is set.
const WORKERS_GRACE: Duration = Duration::from_secs(3);

/// Where peers are right now. Discovery is the real one; tests and manually
/// added peers use [`MapDirectory`].
pub trait Directory: Send + Sync {
    /// Address of `key` while it is online, else `None`.
    fn address(&self, key: &PublicId) -> Option<SocketAddr>;
    /// Display name it announced, if known.
    fn name(&self, _key: &PublicId) -> Option<String> {
        None
    }
}

impl Directory for Discovery {
    fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        if self.is_online(key) {
            Discovery::address(self, key)
        } else {
            None
        }
    }

    fn name(&self, key: &PublicId) -> Option<String> {
        self.announcement(key).map(|a| a.name)
    }
}

/// A fixed table of peers.
#[derive(Default)]
pub struct MapDirectory(Mutex<HashMap<PublicId, (SocketAddr, String)>>);

impl MapDirectory {
    pub fn set(&self, key: PublicId, addr: SocketAddr, name: &str) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, (addr, name.to_owned()));
    }

    pub fn remove(&self, key: &PublicId) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
    }
}

impl Directory for MapDirectory {
    fn address(&self, key: &PublicId) -> Option<SocketAddr> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .map(|v| v.0)
    }

    fn name(&self, key: &PublicId) -> Option<String> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .map(|v| v.1.clone())
    }
}

/// What to do with my photo when updating my profile.
#[derive(Clone, Copy, Debug)]
pub enum PhotoChange<'a> {
    Keep,
    Remove,
    /// A PNG, JPEG or WebP picked by the user.
    New(&'a [u8]),
}

/// Whether the message box of a chat is usable, and if not, why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Composer {
    Enabled,
    /// Still usable: "ออฟไลน์อยู่ ข้อความจะถูกส่งเมื่ออีกฝ่ายกลับมา". Messages
    /// wait in the queue; secrets cannot be sent.
    Offline,
    /// Red bar: the contact's key changed; the user must decide first.
    KeyChanged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A new incoming message (duplicates are not reported).
    Message(StoredMessage),
    /// The away auto-reply was queued for someone who wrote to us. Shown in
    /// the chat like a message we sent; not something to notify about.
    AutoReplied(StoredMessage),
    /// A reaction to message `id` changed: ours (`mine`) or the contact's.
    /// `None` when it was taken back, or dropped because the contact's app
    /// cannot receive it. Not something to notify about.
    Reaction {
        contact: ContactId,
        id: MessageId,
        mine: bool,
        emoji: Option<String>,
    },
    /// A message was edited or unsent (ours or theirs), or our change of it
    /// was sent or refused. Replace it in the chat; not something to
    /// notify about.
    MessageChanged(StoredMessage),
    /// The contact started (`true`, repeated while they type) or stopped
    /// typing to us. The UI stops showing it by itself after
    /// [`TYPING_SHOWN_FOR`] without a new one.
    Typing {
        contact: ContactId,
        typing: bool,
    },
    /// One of our messages changed status (delivered, read, failed).
    Status {
        contact: ContactId,
        id: MessageId,
        status: MessageStatus,
    },
    Composer {
        contact: ContactId,
        state: Composer,
    },
    /// A secret arrived. Its text is fetched with [`Messenger::reveal_secret`]
    /// while the user holds it, never carried in an event.
    SecretReceived {
        contact: ContactId,
        id: MessageId,
        created_at: i64,
    },
    /// The recipient read our secret; both copies are gone.
    SecretOpened {
        contact: ContactId,
        id: MessageId,
    },
    /// A secret we received was read for 10 s and wiped.
    SecretBurned {
        contact: ContactId,
        id: MessageId,
    },
    /// A contact's trust state or name changed; reload it.
    ContactChanged(ContactId),
    /// A newer verified profile (name, department, avatar hash) arrived.
    ProfileChanged(ContactId),
    /// The contact's avatar is ready at `path` (verified and re-encoded).
    AvatarReady {
        contact: ContactId,
        path: PathBuf,
    },
    /// The avatar received was refused (bad hash, too large, ...): show
    /// initials instead.
    AvatarRejected {
        contact: ContactId,
    },
    /// Someone wants to send files; waiting for "รับไฟล์" or "ปฏิเสธ".
    /// Nothing has been written to disk.
    TransferOffered(TransferInfo),
    /// A file offer waiting for `contact` was added, sent on, failed or
    /// cancelled; reload the outbox and the waiting counts.
    OutboxChanged(ContactId),
    /// A transfer changed status (accepted, paused, done, failed, ...).
    Transfer {
        id: TransferId,
        contact: ContactId,
        status: TransferStatus,
    },
    /// At most four times a second per transfer.
    TransferProgress {
        id: TransferId,
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    /// Sender side: the receiver already had `from` bytes, sending the rest.
    TransferResumed {
        id: TransferId,
        from: u64,
    },
    /// Everything arrived and matched its hash; these are the top-level
    /// files and folders created.
    TransferReceived {
        id: TransferId,
        contact: ContactId,
        paths: Vec<PathBuf>,
    },
    /// An offer was refused because a file name would land outside the
    /// destination folder ("ชื่อไฟล์ไม่ถูกต้อง").
    TransferRefusedName {
        contact: ContactId,
        path: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("no such contact")]
    UnknownContact,
    #[error("the contact is offline")]
    Offline,
    #[error("the contact's key changed; accept or reject it first")]
    KeyChanged,
    #[error("the contact's app does not support secret messages")]
    SecretUnsupported,
    #[error("the contact's app does not support this")]
    Unsupported,
    #[error("no such transfer, or not in a state that allows this")]
    NoSuchTransfer,
    #[error("{0}")]
    Transfer(String),
    #[error("message too long")]
    TooLong,
    #[error("too many messages are already waiting for this contact")]
    QueueFull,
    #[error("the message is no longer waiting to be sent")]
    NotQueued,
    #[error("too many recipients")]
    TooManyRecipients,
    #[error("no such message in this conversation")]
    UnknownMessage,
    #[error("the contact's app does not support reactions")]
    ReactionsUnsupported,
    #[error("not one of the reactions offered")]
    BadReaction,
    #[error("this message cannot be edited or unsent")]
    NotEditable,
    #[error("messages can only be changed within 15 minutes of sending")]
    TooLate,
    #[error("the contact's app does not support editing")]
    EditsUnsupported,
    #[error("an edit cannot be empty")]
    EmptyEdit,
    #[error(transparent)]
    Channel(#[from] ChannelError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Avatar(#[from] AvatarError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

struct Session {
    peer: PeerInfo,
    writer: Mutex<ChannelWriter>,
    alive: AtomicBool,
}

impl Session {
    fn send(&self, w: &Wire) -> Result<(), ChannelError> {
        let r = lock(&self.writer).send(&w.encode());
        if r.is_err() {
            self.close();
        }
        r
    }

    fn close(&self) {
        self.alive.store(false, Ordering::SeqCst);
        lock(&self.writer).close();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The away auto-reply: the text, and who has had it since it was set.
#[derive(Default)]
struct AwayReply {
    text: Option<String>,
    replied: HashSet<ContactId>,
}

struct Inner {
    me: Identity,
    db: Mutex<Database>,
    book: Mutex<TrustBook>,
    dir: Arc<dyn Directory>,
    sessions: Mutex<HashMap<PublicId, Arc<Session>>>,
    secrets: Mutex<SecretStore>,
    events: Mutex<Sender<UiEvent>>,
    hidden: AtomicBool,
    stop: AtomicBool,
    profile: Mutex<SignedProfile>,
    avatar: Mutex<Option<Avatar>>,
    profiles: Mutex<ProfileBook>,
    avatars: Mutex<AvatarCache>,
    fetcher: Mutex<AvatarFetcher>,
    transfers: Mutex<HashMap<TransferId, files::Transfer>>,
    auto_accept: Mutex<Option<PathBuf>>,
    away: Mutex<AwayReply>,
    /// Wakes the queue pump.
    wake: Mutex<Sender<()>>,
    /// Contacts whose queue a worker thread is sending right now.
    flushing: Mutex<HashSet<ContactId>>,
    /// Queue worker threads still running.
    workers: AtomicUsize,
    /// Tell contacts when we type (a setting, on by default).
    share_typing: AtomicBool,
    /// When "typing" last went to each contact.
    typing_sent: Mutex<HashMap<ContactId, Instant>>,
    /// What we offer in handshakes: everything, except in tests that act
    /// as an older build.
    caps: Mutex<Capabilities>,
    #[cfg(test)]
    hook: Mutex<Option<files::Hook>>,
}

pub struct Messenger {
    inner: Arc<Inner>,
    port: u16,
    threads: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for Messenger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Messenger")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Messenger {
    /// Load contacts from `db`, keep peers' avatars in `avatar_dir`, listen
    /// on `port` (0 picks one) and start.
    pub fn start(
        me: Identity,
        db: Database,
        dir: Arc<dyn Directory>,
        port: u16,
        avatar_dir: &Path,
    ) -> Result<(Self, Receiver<UiEvent>), SendError> {
        let book = TrustBook::from_contacts(db.load_contacts()?);
        let avatars = AvatarCache::open(avatar_dir, DEFAULT_CACHE_BYTES)?;
        let profile = SignedProfile::sign(
            &me,
            Profile {
                name: String::new(),
                department: String::new(),
                avatar: None,
                version: 0,
            },
        );
        let listener =
            TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(ChannelError::Io)?;
        listener.set_nonblocking(true).map_err(ChannelError::Io)?;
        let port = listener.local_addr().map_err(ChannelError::Io)?.port();
        let (tx, rx) = channel();
        let (wake_tx, wake_rx) = channel();
        let inner = Arc::new(Inner {
            me,
            db: Mutex::new(db),
            book: Mutex::new(book),
            dir,
            sessions: Mutex::new(HashMap::new()),
            secrets: Mutex::new(SecretStore::default()),
            events: Mutex::new(tx),
            hidden: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            profile: Mutex::new(profile),
            avatar: Mutex::new(None),
            profiles: Mutex::new(ProfileBook::default()),
            avatars: Mutex::new(avatars),
            fetcher: Mutex::new(AvatarFetcher::default()),
            transfers: Mutex::new(HashMap::new()),
            auto_accept: Mutex::new(None),
            away: Mutex::new(AwayReply::default()),
            wake: Mutex::new(wake_tx),
            flushing: Mutex::new(HashSet::new()),
            workers: AtomicUsize::new(0),
            share_typing: AtomicBool::new(true),
            typing_sent: Mutex::new(HashMap::new()),
            caps: Mutex::new(Capabilities::ALL),
            #[cfg(test)]
            hook: Mutex::new(None),
        });
        let a = inner.clone();
        let t = inner.clone();
        let q = inner.clone();
        let threads = vec![
            std::thread::spawn(move || accept_loop(&a, &listener)),
            std::thread::spawn(move || secret_loop(&t)),
            std::thread::spawn(move || pump_loop(&q, &wake_rx)),
        ];
        Ok((
            Self {
                inner,
                port,
                threads,
            },
            rx,
        ))
    }

    /// TCP port the messenger listens on.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn public_key(&self) -> PublicId {
        self.inner.me.public()
    }

    // ----- contacts -------------------------------------------------------

    pub fn contacts(&self) -> Vec<Contact> {
        lock(&self.inner.book).contacts().to_vec()
    }

    pub fn contact(&self, id: ContactId) -> Option<Contact> {
        lock(&self.inner.book).get(id).cloned()
    }

    /// Discovery saw `key` announcing `name`: add or update the contact
    /// (trust rule A applies). Returns the contact the key belongs to.
    pub fn peer_seen(&self, key: PublicId, name: &str) -> ContactId {
        self.inner.observe(key, name)
    }

    /// Call when discovery reports a peer going online or offline, so the
    /// chat's message box is enabled or disabled.
    pub fn presence_changed(&self, key: &PublicId) {
        let id = lock(&self.inner.book)
            .contacts()
            .iter()
            .find(|c| c.key == *key)
            .map(|c| c.id);
        if let Some(id) = id {
            if self.inner.dir.address(key).is_none() {
                self.inner.drop_session(key);
            } else {
                self.inner.wake();
            }
            self.inner.emit(UiEvent::Composer {
                contact: id,
                state: self.composer(id),
            });
        }
    }

    pub fn composer(&self, id: ContactId) -> Composer {
        match self.contact(id) {
            Some(c) if !c.can_send() => Composer::KeyChanged,
            Some(c) if self.inner.dir.address(&c.key).is_some() => Composer::Enabled,
            _ => Composer::Offline,
        }
    }

    /// The user confirmed the 6-digit codes match. A contact never talked
    /// to is remembered (TOFU) and verified in one step.
    pub fn mark_verified(&self, id: ContactId) -> Result<(), SendError> {
        self.inner
            .update_contact(id, |b| {
                b.first_contact(id)?;
                b.codes_match(id)
            })
            .map_err(|_| SendError::UnknownContact)
    }

    /// The 6-digit code to compare with `id`, as "12 34 56".
    pub fn verification_code(&self, id: ContactId) -> Option<String> {
        let c = self.contact(id)?;
        Some(crate::identity::verification_code(
            &self.inner.me.public(),
            &c.key,
        ))
    }

    /// The verified contact whose name this unverified one shares, if any.
    pub fn name_collision(&self, id: ContactId) -> Option<ContactId> {
        lock(&self.inner.book).name_collision(id)
    }

    /// The user accepted a changed key.
    pub fn accept_new_key(&self, id: ContactId) -> Result<(), SendError> {
        self.inner
            .update_contact(id, |b| b.accept_new_key(id))
            .map_err(|_| SendError::UnknownContact)?;
        self.presence_changed(&self.contact(id).ok_or(SendError::UnknownContact)?.key);
        Ok(())
    }

    /// Hidden from the radar: only verified contacts may connect in.
    pub fn set_hidden(&self, hidden: bool) {
        self.inner.hidden.store(hidden, Ordering::SeqCst);
    }

    /// Whether contacts are told when we type.
    pub fn set_share_typing(&self, on: bool) {
        self.inner.share_typing.store(on, Ordering::SeqCst);
    }

    /// Tell `to` that we are typing to them, or stopped. Best effort and
    /// live only: sent over a channel already open to them, if their app
    /// supports it; never dialled for, stored or queued, and never an
    /// error. Not sent when sharing is off, or while hidden to a contact
    /// that is not verified. A "typing" within [`TYPING_EVERY`] of the
    /// last one to the same contact is skipped.
    pub fn set_typing(&self, to: ContactId, typing: bool) {
        let inner = &self.inner;
        if !inner.share_typing.load(Ordering::SeqCst) {
            return;
        }
        let Some(c) = lock(&inner.book).get(to).cloned() else {
            return;
        };
        if inner.hidden.load(Ordering::SeqCst) && c.state != TrustState::Verified {
            return;
        }
        {
            let mut sent = lock(&inner.typing_sent);
            if typing {
                let now = Instant::now();
                if sent
                    .get(&to)
                    .is_some_and(|t| now.duration_since(*t) < TYPING_EVERY)
                {
                    return;
                }
                sent.insert(to, now);
            } else {
                sent.remove(&to);
            }
        }
        let Some(s) = lock(&inner.sessions).get(&c.key).cloned() else {
            return;
        };
        if s.alive.load(Ordering::SeqCst)
            && s.peer.negotiated.supports(Capabilities::TYPING)
            && inner.may_send_over(to, &s.peer.key)
        {
            let _ = s.send(&Wire::Typing { typing });
        }
    }

    // ----- profiles -------------------------------------------------------

    /// Set my name, department and (optionally) photo. The photo is cropped,
    /// shrunk and stripped of metadata; the profile version goes up by one
    /// and the new signed profile is pushed to every open channel. Announce
    /// the returned version and [`Messenger::my_avatar_short_hash`] in
    /// discovery.
    pub fn set_my_profile(
        &self,
        name: &str,
        department: &str,
        photo: Option<&[u8]>,
    ) -> Result<SignedProfile, SendError> {
        let change = match photo {
            Some(p) => PhotoChange::New(p),
            None => PhotoChange::Remove,
        };
        self.update_my_profile(name, department, change)
    }

    /// Like [`Messenger::set_my_profile`], able to keep the current photo.
    pub fn update_my_profile(
        &self,
        name: &str,
        department: &str,
        photo: PhotoChange<'_>,
    ) -> Result<SignedProfile, SendError> {
        let avatar = match photo {
            PhotoChange::New(p) => Some(normalize_avatar(p)?),
            PhotoChange::Remove => None,
            PhotoChange::Keep => lock(&self.inner.avatar).clone(),
        };
        let version = lock(&self.inner.profile).profile.version + 1;
        let signed = SignedProfile::sign(
            &self.inner.me,
            Profile {
                name: name.to_owned(),
                department: department.to_owned(),
                avatar: avatar.as_ref().map(|a| a.hash),
                version,
            },
        );
        *lock(&self.inner.avatar) = avatar;
        *lock(&self.inner.profile) = signed.clone();
        let sessions: Vec<_> = lock(&self.inner.sessions).values().cloned().collect();
        for s in sessions {
            let _ = s.send(&profile_wire(&signed));
        }
        Ok(signed)
    }

    /// Put back the profile saved at the last run, at its saved version, so
    /// the next change gets a higher version than peers already hold.
    /// `avatar_webp` is our own earlier output of [`normalize_avatar`].
    pub fn restore_my_profile(
        &self,
        name: &str,
        department: &str,
        avatar_webp: Option<Vec<u8>>,
        version: u32,
    ) -> SignedProfile {
        let avatar = avatar_webp.map(|webp| Avatar {
            hash: AvatarHash::of(&webp),
            webp,
        });
        let signed = SignedProfile::sign(
            &self.inner.me,
            Profile {
                name: name.to_owned(),
                department: department.to_owned(),
                avatar: avatar.as_ref().map(|a| a.hash),
                version,
            },
        );
        *lock(&self.inner.avatar) = avatar;
        *lock(&self.inner.profile) = signed.clone();
        signed
    }

    /// My avatar as sent to peers (256×256 WebP), to save and to show.
    pub fn my_avatar_webp(&self) -> Option<Vec<u8>> {
        lock(&self.inner.avatar).as_ref().map(|a| a.webp.clone())
    }

    pub fn my_profile(&self) -> SignedProfile {
        lock(&self.inner.profile).clone()
    }

    /// The 16-hex-character avatar hash for the mDNS `av` field.
    pub fn my_avatar_short_hash(&self) -> Option<String> {
        lock(&self.inner.avatar).as_ref().map(|a| a.hash.short())
    }

    /// Discovery saw `key` announce profile version `profile_version`. Adds
    /// the contact like [`Messenger::peer_seen`], and asks for the signed
    /// profile if the announced version is newer than the one we hold.
    pub fn peer_announced(&self, key: PublicId, name: &str, profile_version: u32) -> ContactId {
        let id = self.peer_seen(key, name);
        if lock(&self.inner.profiles).is_newer(&key, profile_version)
            && let Ok(c) = self.inner.sendable(id)
        {
            let _ = self.inner.deliver(&c, &Wire::ProfileGet, None);
        }
        id
    }

    /// The latest verified profile of a contact.
    pub fn profile(&self, id: ContactId) -> Option<Profile> {
        let key = self.contact(id)?.key;
        lock(&self.inner.profiles).get(&key).cloned()
    }

    /// Path of the contact's cached avatar, if we have the current one.
    pub fn avatar_path(&self, id: ContactId) -> Option<PathBuf> {
        let key = self.contact(id)?.key;
        let hash = lock(&self.inner.profiles).get(&key)?.avatar?;
        lock(&self.inner.avatars).get(&key, &hash)
    }

    // ----- messages -------------------------------------------------------

    pub fn conversation(&self, id: ContactId) -> Result<Vec<StoredMessage>, DbError> {
        lock(&self.inner.db).conversation(id)
    }

    /// One stored message, in whichever chat it is.
    pub fn message(&self, id: MessageId) -> Result<Option<StoredMessage>, DbError> {
        lock(&self.inner.db).message(id)
    }

    /// Stored messages containing `needle`, newest first; see
    /// [`Database::search_messages`] for how text matches.
    pub fn search(
        &self,
        needle: &str,
        contact: Option<ContactId>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, DbError> {
        lock(&self.inner.db).search_messages(needle, contact, limit)
    }

    /// Send a chat message. It is stored as `Queued` and handed to the
    /// queue pump, which sends it now if the contact is reachable, or when it
    /// comes back (and, if its key changed, once the user accepts the new
    /// key). Refused only for an unknown contact, a too long body, or a full
    /// queue.
    pub fn send_text(&self, to: ContactId, body: &str) -> Result<StoredMessage, SendError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(SendError::TooLong);
        }
        let msg = self.queue_text(to, body)?;
        self.inner.wake();
        Ok(msg)
    }

    /// Send `body` as a reply to `reply_to`, a message of the conversation
    /// with `to` (theirs or ours). The reply carries the start of it, so
    /// the quote still shows once the original is gone.
    pub fn send_reply(
        &self,
        to: ContactId,
        body: &str,
        reply_to: MessageId,
    ) -> Result<StoredMessage, SendError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(SendError::TooLong);
        }
        let original = lock(&self.inner.db)
            .message_in(to, reply_to)?
            .filter(|m| !m.edit.unsent)
            .ok_or(SendError::UnknownMessage)?;
        let quote = StoredQuote {
            id: original.id,
            mine: original.direction == Direction::Outgoing,
            text: quote_text(&original.body),
        };
        let msg = self.inner.queue_message(to, body, false, Some(quote))?;
        self.inner.wake();
        Ok(msg)
    }

    /// React to message `id` (ours or theirs) with one of
    /// [`REACTION_EMOJI`], replacing our earlier reaction; `None` takes it
    /// back. Kept and sent like a message: now if the contact is reachable,
    /// otherwise when they come back (only the latest state). Refused at
    /// once when the contact is online with an app too old for reactions.
    /// Returns the contact the message belongs to.
    pub fn react(&self, id: MessageId, emoji: Option<&str>) -> Result<ContactId, SendError> {
        if emoji.is_some_and(|e| !REACTION_EMOJI.contains(&e)) {
            return Err(SendError::BadReaction);
        }
        let contact = lock(&self.inner.db)
            .message(id)?
            .ok_or(SendError::UnknownMessage)?
            .contact;
        let key = lock(&self.inner.book)
            .get(contact)
            .map(|c| c.key)
            .ok_or(SendError::UnknownContact)?;
        let too_old = lock(&self.inner.sessions).get(&key).is_some_and(|s| {
            s.alive.load(Ordering::SeqCst) && !s.peer.negotiated.supports(Capabilities::REACTIONS)
        });
        if too_old {
            return Err(SendError::ReactionsUnsupported);
        }
        lock(&self.inner.db).set_my_reaction(id, emoji)?;
        self.inner.emit(UiEvent::Reaction {
            contact,
            id,
            mine: true,
            emoji: emoji.map(str::to_owned),
        });
        self.inner.wake();
        Ok(contact)
    }

    /// Change the text of our message `id`. A message that has not left
    /// yet (queued or failed) just changes here. A sent one can be edited
    /// within [`EDIT_WINDOW_MS`] of being written; the edit is kept and
    /// sent like a message (latest state only). Refused at once when the
    /// contact is online with an app too old for edits.
    pub fn edit_message(&self, id: MessageId, body: &str) -> Result<StoredMessage, SendError> {
        if body.trim().is_empty() {
            return Err(SendError::EmptyEdit);
        }
        if body.len() > MAX_BODY_BYTES {
            return Err(SendError::TooLong);
        }
        let m = self.own_message(id)?;
        if matches!(m.status, MessageStatus::Queued | MessageStatus::Failed)
            && lock(&self.inner.db).edit_unsent_body(id, body)?
        {
            return self.changed(id);
        }
        self.may_change(&m)?;
        if !lock(&self.inner.db).set_my_edit(id, body, now_ms())? {
            return Err(SendError::NotEditable);
        }
        self.inner.wake();
        self.changed(id)
    }

    /// Take back our sent message `id`, within [`EDIT_WINDOW_MS`] of it
    /// being written: its text, its reactions and quotes of it go on both
    /// sides. Sent like a message. A message that has not left yet is
    /// cancelled with [`Messenger::cancel_message`] instead.
    pub fn unsend_message(&self, id: MessageId) -> Result<StoredMessage, SendError> {
        let m = self.own_message(id)?;
        if matches!(m.status, MessageStatus::Queued | MessageStatus::Failed) {
            return Err(SendError::NotEditable);
        }
        self.may_change(&m)?;
        if !lock(&self.inner.db).set_my_unsend(id, now_ms())? {
            return Err(SendError::NotEditable);
        }
        self.inner.wake();
        self.changed(id)
    }

    /// Our message `id`, if it can be changed at all.
    fn own_message(&self, id: MessageId) -> Result<StoredMessage, SendError> {
        let m = lock(&self.inner.db)
            .message(id)?
            .ok_or(SendError::UnknownMessage)?;
        if m.direction != Direction::Outgoing || m.auto || m.edit.unsent {
            return Err(SendError::NotEditable);
        }
        Ok(m)
    }

    /// Whether our sent message `m` may be changed now.
    fn may_change(&self, m: &StoredMessage) -> Result<(), SendError> {
        if now_ms() - m.created_at > EDIT_WINDOW_MS {
            return Err(SendError::TooLate);
        }
        let key = lock(&self.inner.book)
            .get(m.contact)
            .map(|c| c.key)
            .ok_or(SendError::UnknownContact)?;
        let too_old = lock(&self.inner.sessions).get(&key).is_some_and(|s| {
            s.alive.load(Ordering::SeqCst) && !s.peer.negotiated.supports(Capabilities::EDITS)
        });
        if too_old {
            return Err(SendError::EditsUnsupported);
        }
        Ok(())
    }

    /// Message `id` as stored now, reported to the UI.
    fn changed(&self, id: MessageId) -> Result<StoredMessage, SendError> {
        let m = lock(&self.inner.db)
            .message(id)?
            .ok_or(SendError::UnknownMessage)?;
        self.inner.emit(UiEvent::MessageChanged(m.clone()));
        Ok(m)
    }

    /// The reactions in the conversation with `contact`, by message.
    pub fn reactions(&self, contact: ContactId) -> Result<HashMap<MessageId, Reactions>, DbError> {
        lock(&self.inner.db).reactions(contact)
    }

    /// Answer each person who writes (a message or a secret) once with
    /// `text`, until this is called again; `None` stops answering. Every
    /// call starts afresh, so a new spell away answers everyone again.
    /// Auto-replies are never answered, and neither are files.
    pub fn set_auto_reply(&self, text: Option<String>) {
        let mut a = lock(&self.inner.away);
        a.text = text.filter(|t| !t.trim().is_empty() && t.len() <= MAX_BODY_BYTES);
        a.replied.clear();
    }

    /// Send the same text to each of `to`, as a separate message in each
    /// person's own chat (with its own id and status). One person's failure
    /// does not stop the others; the result says how it went for each.
    pub fn send_text_to_many(
        &self,
        to: &[ContactId],
        body: &str,
    ) -> Result<PerRecipient<StoredMessage>, SendError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(SendError::TooLong);
        }
        let to = distinct(to);
        if to.len() > MAX_RECIPIENTS {
            return Err(SendError::TooManyRecipients);
        }
        let out = to
            .into_iter()
            .map(|id| (id, self.queue_text(id, body)))
            .collect();
        self.inner.wake();
        Ok(out)
    }

    /// Store `body` for `to` as a queued message (the pump sends it).
    fn queue_text(&self, to: ContactId, body: &str) -> Result<StoredMessage, SendError> {
        self.inner.queue_message(to, body, false, None)
    }

    /// Cancel a message that is still waiting. Fails with `NotQueued` once
    /// the pump has started sending it (or it is gone).
    pub fn cancel_message(&self, id: MessageId) -> Result<ContactId, SendError> {
        lock(&self.inner.db)
            .delete_queued(id)?
            .ok_or(SendError::NotQueued)
    }

    /// Put a failed message back in the queue, at the end of the chat.
    pub fn retry_message(&self, id: MessageId) -> Result<StoredMessage, SendError> {
        let m = lock(&self.inner.db)
            .requeue_failed(id, now_ms())?
            .ok_or(SendError::NotQueued)?;
        self.inner.wake();
        Ok(m)
    }

    /// Messages and file offers waiting for `id`.
    pub fn pending(&self, id: ContactId) -> u32 {
        self.inner.waiting_for(id)
    }

    /// Messages and file offers waiting for anyone.
    pub fn pending_total(&self) -> u32 {
        let ids = lock(&self.inner.db)
            .contacts_with_queue()
            .unwrap_or_default();
        ids.into_iter().map(|id| self.pending(id)).sum()
    }

    /// The user opened the chat: mark incoming messages read and tell the
    /// sender (if it is online). Returns how many were marked.
    pub fn mark_read(&self, id: ContactId) -> Result<usize, SendError> {
        let ids = lock(&self.inner.db).mark_incoming_read(id)?;
        if ids.is_empty() {
            return Ok(0);
        }
        if let Ok(c) = self.inner.sendable(id) {
            for chunk in ids.chunks(wire::MAX_READ_IDS) {
                let w = Wire::AckRead {
                    ids: chunk.iter().map(|m| m.0).collect(),
                };
                // Best effort: a lost read receipt only leaves "delivered".
                let _ = self.inner.deliver(&c, &w, None);
            }
        }
        Ok(ids.len())
    }

    /// Send a burn-after-read secret. Never stored in the database.
    pub fn send_secret(&self, to: ContactId, body: &str) -> Result<MessageId, SendError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(SendError::TooLong);
        }
        let c = self.inner.sendable(to)?;
        let now = now_ms();
        let id = new_message_id(now);
        let wire = Wire::Secret {
            id: id.0,
            created_at: now,
            body: body.to_owned(),
        };
        self.inner
            .deliver(&c, &wire, Some(Capabilities::SECRET_MESSAGES))?;
        lock(&self.inner.secrets).add_outgoing(id, to, body.to_owned());
        Ok(id)
    }

    /// Whether secrets can be sent to this contact (both apps support them).
    /// `None` when there is no open channel yet to tell.
    pub fn supports_secrets(&self, id: ContactId) -> Option<bool> {
        let key = self.contact(id)?.key;
        lock(&self.inner.sessions)
            .get(&key)
            .filter(|s| s.alive.load(Ordering::SeqCst))
            .map(|s| s.peer.negotiated.supports(Capabilities::SECRET_MESSAGES))
    }

    /// The user is holding a secret bubble: its text, and the read timer runs.
    pub fn reveal_secret(&self, id: MessageId) -> Option<Zeroizing<String>> {
        lock(&self.inner.secrets).reveal(&id, Instant::now())
    }

    /// The user let go of the bubble.
    pub fn hide_secret(&self, id: MessageId) {
        lock(&self.inner.secrets).hide(&id, Instant::now());
    }

    /// Is this secret (sent or received) still held in memory?
    pub fn secret_exists(&self, id: MessageId) -> bool {
        let s = lock(&self.inner.secrets);
        s.has_incoming(&id) || s.has_outgoing(&id)
    }

    /// Per contact: unread incoming messages and time of the newest message.
    pub fn chat_summaries(&self) -> Result<Vec<(ContactId, u32, i64)>, DbError> {
        lock(&self.inner.db).chat_summaries()
    }

    /// Read or change a stored setting (the desktop shell's preferences).
    pub fn setting(&self, key: &str) -> Result<Option<String>, DbError> {
        lock(&self.inner.db).setting(key)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<(), DbError> {
        let db = lock(&self.inner.db);
        match value {
            Some(v) => db.set_setting(key, v),
            None => db.remove_setting(key),
        }
    }

    pub fn retention_days(&self) -> Result<Option<u32>, DbError> {
        lock(&self.inner.db).retention_days()
    }

    pub fn set_retention_days(&self, days: Option<u32>) -> Result<(), DbError> {
        lock(&self.inner.db).set_retention_days(days)
    }

    /// Delete history past the retention setting. The desktop shell runs
    /// it at start, hourly and when the setting changes.
    pub fn purge_expired(&self) -> Result<usize, DbError> {
        lock(&self.inner.db).purge_expired(now_ms())
    }

    /// Before this time (ms since epoch) history is deleted, if retention
    /// is on.
    pub fn retention_cutoff(&self) -> Result<Option<i64>, DbError> {
        lock(&self.inner.db).retention_cutoff(now_ms())
    }

    #[cfg(test)]
    fn db_contains(&self, needle: &str) -> bool {
        lock(&self.inner.db).contains_anywhere(needle)
    }

    pub fn shutdown(mut self) {
        self.stop_all();
    }

    fn stop_all(&mut self) {
        if self.inner.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        for (_, s) in lock(&self.inner.sessions).drain() {
            s.close();
        }
        self.inner.cut_all_transfers();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        let end = Instant::now() + WORKERS_GRACE;
        while self.inner.workers.load(Ordering::SeqCst) > 0 && Instant::now() < end {
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for Messenger {
    fn drop(&mut self) {
        self.stop_all();
    }
}

impl Inner {
    fn emit(&self, e: UiEvent) {
        let _ = lock(&self.events).send(e);
    }

    /// Store a message to `to` as queued, for the pump to send.
    fn queue_message(
        &self,
        to: ContactId,
        body: &str,
        auto: bool,
        reply: Option<StoredQuote>,
    ) -> Result<StoredMessage, SendError> {
        if lock(&self.book).get(to).is_none() {
            return Err(SendError::UnknownContact);
        }
        let now = now_ms();
        let msg = StoredMessage {
            id: new_message_id(now),
            contact: to,
            direction: Direction::Outgoing,
            body: body.to_owned(),
            created_at: now,
            status: MessageStatus::Queued,
            auto,
            reply,
            edit: Default::default(),
        };
        {
            let db = lock(&self.db);
            if db.queued_count(to)? >= MAX_QUEUED {
                return Err(SendError::QueueFull);
            }
            db.insert_message(&msg)?;
        }
        Ok(msg)
    }

    /// `from` wrote to us: send the away auto-reply, if one is set and they
    /// have not had it yet.
    fn auto_reply(&self, from: ContactId) {
        let text = {
            let mut a = lock(&self.away);
            let Some(text) = a.text.clone() else {
                return;
            };
            // Claimed before queueing, so two messages arriving together
            // cannot both get an answer.
            if !a.replied.insert(from) {
                return;
            }
            text
        };
        match self.queue_message(from, &text, true, None) {
            Ok(m) => {
                self.emit(UiEvent::AutoReplied(m));
                self.wake();
            }
            // Their queue is full: try again on their next message.
            Err(_) => {
                lock(&self.away).replied.remove(&from);
            }
        }
    }

    fn wake(&self) {
        let _ = lock(&self.wake).send(());
    }

    fn status(&self, m: &StoredMessage, status: MessageStatus) {
        self.emit(UiEvent::Status {
            contact: m.contact,
            id: m.id,
            status,
        });
    }

    /// One pass of the queue pump: expire what waited too long, then send
    /// what waits for every reachable contact.
    fn pump_once(self: &Arc<Self>) {
        let cutoff = now_ms() - QUEUE_EXPIRY_MS;
        let expired = lock(&self.db).expire_queued(cutoff).unwrap_or_default();
        for m in &expired {
            self.status(m, MessageStatus::Failed);
        }
        let expired_files = lock(&self.db).outbox_files().unwrap_or_default();
        if lock(&self.db).expire_outbox_files(cutoff).unwrap_or(0) > 0 {
            for f in expired_files {
                if f.status == crate::db::OutboxStatus::Waiting && f.created_at < cutoff {
                    self.emit(UiEvent::OutboxChanged(f.contact));
                }
            }
        }
        let ids = lock(&self.db).contacts_with_queue().unwrap_or_default();
        for id in ids {
            if self.stop.load(Ordering::SeqCst) {
                return;
            }
            self.spawn_flush(id);
        }
    }

    /// Send `id`'s queue on a thread of its own, so a contact that is slow
    /// to connect never holds up the others. One thread per contact keeps
    /// that contact's messages in order.
    fn spawn_flush(self: &Arc<Self>, id: ContactId) {
        if !lock(&self.flushing).insert(id) {
            return; // already being sent; that worker looks again before it ends
        }
        self.workers.fetch_add(1, Ordering::SeqCst);
        let inner = self.clone();
        let started = std::thread::Builder::new()
            .name("mymsg-queue".into())
            .spawn(move || {
                inner.flush_until_empty(id);
                inner.workers.fetch_sub(1, Ordering::SeqCst);
            });
        if started.is_err() {
            lock(&self.flushing).remove(&id);
            self.workers.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Flush `id`, and again while more was queued during the flush (a wake
    /// for a contact being flushed is skipped by `spawn_flush`).
    fn flush_until_empty(self: &Arc<Self>, id: ContactId) {
        loop {
            let finished = self.flush(id);
            lock(&self.flushing).remove(&id);
            if !finished || self.stop.load(Ordering::SeqCst) || self.waiting_for(id) == 0 {
                return;
            }
            if !lock(&self.flushing).insert(id) {
                return; // another worker took over
            }
        }
    }

    /// Messages, reactions and file offers waiting for `id`.
    fn waiting_for(&self, id: ContactId) -> u32 {
        let db = lock(&self.db);
        db.queued_count(id).unwrap_or(0)
            + db.pending_change_count(id).unwrap_or(0)
            + db.pending_reaction_count(id).unwrap_or(0)
            + db.waiting_files_count(id).unwrap_or(0)
    }

    /// Send our edits and unsends waiting for `c`, after its messages.
    /// True when none is left. If `c`'s app is too old for them, they stay
    /// here, marked as not seen by `c`.
    fn flush_changes(self: &Arc<Self>, c: &Contact) -> bool {
        let pending = lock(&self.db).pending_changes(c.id).unwrap_or_default();
        for m in pending {
            if self.stop.load(Ordering::SeqCst) {
                return false;
            }
            let at = m.edit.edited_at.unwrap_or(m.created_at);
            let wire = if m.edit.unsent {
                Wire::Unsend { id: m.id.0, at }
            } else {
                Wire::Edit {
                    id: m.id.0,
                    body: m.body.clone(),
                    at,
                }
            };
            match self.deliver(c, &wire, Some(Capabilities::EDITS)) {
                Ok(()) => {
                    let _ = lock(&self.db).change_sent(m.id, m.edit.edited_at);
                }
                Err(SendError::EditsUnsupported) => {
                    let db = lock(&self.db);
                    let _ = db.change_refused(m.id);
                    if let Ok(Some(now)) = db.message(m.id) {
                        drop(db);
                        self.emit(UiEvent::MessageChanged(now));
                    }
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// Send our reactions waiting for `c`, after its messages (a reaction
    /// may be to one of them). True when none is left. If `c`'s app is too
    /// old for reactions, they are dropped, and the chat shows that.
    fn flush_reactions(self: &Arc<Self>, c: &Contact) -> bool {
        let pending = lock(&self.db).pending_reactions(c.id).unwrap_or_default();
        for (id, emoji) in pending {
            if self.stop.load(Ordering::SeqCst) {
                return false;
            }
            let wire = Wire::React {
                id: id.0,
                emoji: emoji.clone().unwrap_or_default(),
            };
            match self.deliver(c, &wire, Some(Capabilities::REACTIONS)) {
                Ok(()) => {
                    let _ = lock(&self.db).reaction_sent(id, emoji.as_deref());
                }
                Err(SendError::ReactionsUnsupported) => {
                    let _ = lock(&self.db).drop_my_reaction(id);
                    self.emit(UiEvent::Reaction {
                        contact: c.id,
                        id,
                        mine: true,
                        emoji: None,
                    });
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// Send `id`'s queued messages in order, stopping at the first failure so
    /// a later message never overtakes an earlier one. True when everything
    /// that was waiting went out (or was given up as undeliverable).
    fn flush(self: &Arc<Self>, id: ContactId) -> bool {
        let Some(c) = lock(&self.book).get(id).cloned() else {
            return false;
        };
        if !c.can_send() || self.dir.address(&c.key).is_none() {
            return false;
        }
        let queue = lock(&self.db).queued_messages(id).unwrap_or_default();
        for m in queue {
            if self.stop.load(Ordering::SeqCst) {
                return false;
            }
            // Cancelled meanwhile: skip it.
            let claimed = lock(&self.db)
                .move_status(m.id, MessageStatus::Queued, MessageStatus::Sent)
                .unwrap_or(false);
            if !claimed {
                continue;
            }
            self.status(&m, MessageStatus::Sent);
            let wire = Wire::Msg {
                id: m.id.0,
                created_at: m.created_at,
                body: m.body.clone(),
                auto: m.auto,
                reply: m.reply.as_ref().map(|q| wire::Quote {
                    id: q.id.0,
                    mine: q.mine,
                    text: q.text.clone(),
                }),
            };
            if self.deliver(&c, &wire, None).is_err() {
                // Back in the queue, unless an ack got here first.
                let back = lock(&self.db)
                    .move_status(m.id, MessageStatus::Sent, MessageStatus::Queued)
                    .unwrap_or(false);
                if back {
                    self.status(&m, MessageStatus::Queued);
                }
                return false;
            }
        }
        if !self.flush_changes(&c) || !self.flush_reactions(&c) {
            return false;
        }
        // Files after the messages: those often say what the file is.
        self.flush_files(&c)
    }

    fn save(&self, id: ContactId) {
        if let Some(c) = lock(&self.book).get(id).cloned() {
            // A failed save only loses a trust update until the next change;
            // the in-memory book stays authoritative for this run.
            let _ = lock(&self.db).save_contact(&c);
        }
        self.emit(UiEvent::ContactChanged(id));
    }

    fn update_contact<T, E>(
        &self,
        id: ContactId,
        f: impl FnOnce(&mut TrustBook) -> Result<T, E>,
    ) -> Result<T, E> {
        let r = f(&mut lock(&self.book))?;
        self.save(id);
        Ok(r)
    }

    fn observe(&self, key: PublicId, name: &str) -> ContactId {
        let dir = self.dir.clone();
        let (obs, before) = {
            let mut book = lock(&self.book);
            let before: Vec<Contact> = book.contacts().to_vec();
            (
                book.observe(key, name, |k| dir.address(k).is_some()),
                before,
            )
        };
        let (id, touched) = match obs {
            Observation::Known(id) | Observation::NewContact(id) | Observation::KeyChanged(id) => {
                (id, vec![id])
            }
            Observation::KeyChangeReverted { contact, newcomer } => {
                (newcomer, vec![contact, newcomer])
            }
        };
        // Save and report only what actually changed.
        for t in touched {
            let after = lock(&self.book).get(t).cloned();
            let old = before.iter().find(|c| c.id == t);
            let changed = match (old, &after) {
                (Some(o), Some(a)) => o.name != a.name || o.state != a.state || o.key != a.key,
                _ => true,
            };
            if changed {
                self.save(t);
            }
        }
        id
    }

    /// The contact, if a message may be sent to it right now.
    fn sendable(&self, id: ContactId) -> Result<Contact, SendError> {
        let c = lock(&self.book)
            .get(id)
            .cloned()
            .ok_or(SendError::UnknownContact)?;
        if !c.can_send() {
            return Err(SendError::KeyChanged);
        }
        if self.dir.address(&c.key).is_none() {
            return Err(SendError::Offline);
        }
        Ok(c)
    }

    fn drop_session(&self, key: &PublicId) {
        if let Some(s) = lock(&self.sessions).remove(key) {
            s.close();
        }
    }

    /// Send `w` to contact `c`, dialling if needed and retrying once on a
    /// fresh channel (receivers drop duplicates by id, so a retry is safe).
    fn deliver(
        self: &Arc<Self>,
        c: &Contact,
        w: &Wire,
        needs: Option<Capabilities>,
    ) -> Result<(), SendError> {
        let mut last = None;
        for _ in 0..2 {
            let s = self.session(c)?;
            if !self.may_send_over(c.id, &s.peer.key) {
                return Err(SendError::KeyChanged);
            }
            if let Some(cap) = needs
                && !s.peer.negotiated.supports(cap)
            {
                return Err(if cap == Capabilities::SECRET_MESSAGES {
                    SendError::SecretUnsupported
                } else if cap == Capabilities::EDITS {
                    SendError::EditsUnsupported
                } else if cap == Capabilities::REACTIONS {
                    SendError::ReactionsUnsupported
                } else {
                    SendError::Unsupported
                });
            }
            match s.send(w) {
                Ok(()) => {
                    self.first_contact(c.id);
                    return Ok(());
                }
                Err(e) => {
                    self.drop_session(&c.key);
                    last = Some(e);
                }
            }
        }
        Err(last.map_or(SendError::Offline, SendError::Channel))
    }

    fn may_send_over(&self, id: ContactId, proven: &PublicId) -> bool {
        lock(&self.book)
            .get(id)
            .is_some_and(|c| c.can_send_over(proven))
    }

    /// TOFU: talking to a `New` contact remembers its key.
    fn first_contact(&self, id: ContactId) {
        let changed = {
            let mut b = lock(&self.book);
            let was_new = b.get(id).is_some_and(|c| c.state == TrustState::New);
            was_new && b.first_contact(id).is_ok()
        };
        if changed {
            self.save(id);
        }
    }

    /// The open session to `c`, or a new one.
    fn session(self: &Arc<Self>, c: &Contact) -> Result<Arc<Session>, SendError> {
        if let Some(s) = lock(&self.sessions).get(&c.key)
            && s.alive.load(Ordering::SeqCst)
        {
            return Ok(s.clone());
        }
        let addr = self.dir.address(&c.key).ok_or(SendError::Offline)?;
        match Channel::connect_with(addr, &self.me, &self.handshake(), Some(c.key)) {
            Ok(ch) => Ok(self.register(ch)),
            Err(ChannelError::KeyMismatch(m)) => {
                // Someone else answered at the contact's address. If the real
                // key is online somewhere else, we just had a stale address.
                let elsewhere = self.dir.address(&c.key).is_some_and(|a| a != addr);
                let check = lock(&self.book).check_handshake(c.id, m.actual, elsewhere);
                if check == Ok(HandshakeCheck::KeyChanged) {
                    self.save(c.id);
                    self.emit(UiEvent::Composer {
                        contact: c.id,
                        state: Composer::KeyChanged,
                    });
                    return Err(SendError::KeyChanged);
                }
                Err(SendError::Channel(ChannelError::KeyMismatch(m)))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// What we tell peers in the handshake.
    fn handshake(&self) -> HandshakePayload {
        HandshakePayload {
            capabilities: *lock(&self.caps),
            ..HandshakePayload::ours(self.me.public())
        }
    }

    /// Keep `ch` as the session for its peer and start reading from it.
    fn register(self: &Arc<Self>, ch: Channel) -> Arc<Session> {
        self.register_with(ch, None)
    }

    /// Like [`Inner::register`], handling `first` (already read) before the rest.
    fn register_with(self: &Arc<Self>, ch: Channel, first: Option<Wire>) -> Arc<Session> {
        let (reader, writer, peer) = ch.split();
        let key = peer.key;
        let s = Arc::new(Session {
            peer,
            writer: Mutex::new(writer),
            alive: AtomicBool::new(true),
        });
        if let Some(old) = lock(&self.sessions).insert(key, s.clone()) {
            // Both sides dialled at once: keep the newest, its reader still
            // drains the old one until it closes.
            old.alive.store(false, Ordering::SeqCst);
        }
        let me = self.clone();
        let session = s.clone();
        std::thread::spawn(move || me.read_loop(reader, &session, first));
        s
    }

    fn read_loop(
        self: Arc<Self>,
        mut reader: ChannelReader,
        s: &Arc<Session>,
        first: Option<Wire>,
    ) {
        if let Some(w) = first {
            self.handle(s, w);
        }
        while !self.stop.load(Ordering::Relaxed) {
            let Ok(bytes) = reader.recv() else { break };
            // Malformed messages are dropped; the channel itself is intact.
            if let Ok(w) = Wire::decode(&bytes) {
                self.handle(s, w);
            }
        }
        s.alive.store(false, Ordering::SeqCst);
        let mut sessions = lock(&self.sessions);
        if sessions
            .get(&s.peer.key)
            .is_some_and(|cur| Arc::ptr_eq(cur, s))
        {
            sessions.remove(&s.peer.key);
        }
    }

    /// `from` edited (`Some(body)`) or unsent their message `id` at `at`.
    /// Applied only to a message they wrote to us, within the edit window
    /// (both times are by their clock), and newer than its last change.
    fn their_change(&self, from: ContactId, id: MessageId, at: i64, body: Option<String>) {
        let db = lock(&self.db);
        let Ok(Some(m)) = db.message_in(from, id) else {
            return;
        };
        let age = at - m.created_at;
        if m.direction != Direction::Incoming
            || !(0..=EDIT_WINDOW_MS + EDIT_LEEWAY_MS).contains(&age)
        {
            return;
        }
        let applied = match &body {
            Some(b) => db.apply_their_edit(from, id, b, at),
            None => db.apply_their_unsend(from, id, at),
        };
        if !matches!(applied, Ok(true)) {
            return;
        }
        if let Ok(Some(now)) = db.message(id) {
            drop(db);
            self.emit(UiEvent::MessageChanged(now));
        }
    }

    /// The contact whose key is exactly `key`, adding a new one if the key is
    /// unknown. `None` if the key is only a pending new key of a contact.
    fn contact_for(&self, key: PublicId) -> Option<ContactId> {
        if let Some(c) = lock(&self.book).contacts().iter().find(|c| c.key == key) {
            return c.can_send_over(&key).then_some(c.id);
        }
        let name = self.dir.name(&key).unwrap_or_default();
        let id = self.observe(key, &name);
        lock(&self.book)
            .get(id)
            .filter(|c| c.can_send_over(&key))
            .map(|c| c.id)
    }

    fn handle(self: &Arc<Self>, s: &Arc<Session>, w: Wire) {
        let Some(from) = self.contact_for(s.peer.key) else {
            return;
        };
        match w {
            Wire::Msg {
                id,
                created_at,
                body,
                auto,
                reply,
            } => {
                let m = StoredMessage {
                    id: MessageId(id),
                    contact: from,
                    direction: Direction::Incoming,
                    body,
                    created_at,
                    status: MessageStatus::Delivered,
                    auto,
                    // What the sender wrote is ours to them, and the other
                    // way round.
                    reply: reply.map(|q| StoredQuote {
                        id: MessageId(q.id),
                        mine: !q.mine,
                        text: q.text,
                    }),
                    edit: Default::default(),
                };
                let new = lock(&self.db).insert_message(&m).unwrap_or(false);
                // Ack duplicates too: the sender may have missed our first ack.
                let _ = s.send(&Wire::AckDelivered { id });
                if new {
                    self.first_contact(from);
                    self.emit(UiEvent::Message(m));
                    if !auto {
                        self.auto_reply(from);
                    }
                }
            }
            Wire::AckDelivered { id } => {
                self.receipt(from, MessageId(id), MessageStatus::Delivered)
            }
            Wire::AckRead { ids } => {
                for id in ids {
                    self.receipt(from, MessageId(id), MessageStatus::Read);
                }
            }
            Wire::Secret {
                id,
                created_at,
                body,
            } => {
                if !s.peer.negotiated.supports(Capabilities::SECRET_MESSAGES) {
                    return;
                }
                let new = lock(&self.secrets).add_incoming(MessageId(id), from, body);
                let _ = s.send(&Wire::AckDelivered { id });
                if new {
                    self.emit(UiEvent::SecretReceived {
                        contact: from,
                        id: MessageId(id),
                        created_at,
                    });
                    self.auto_reply(from);
                }
            }
            Wire::SecretOpened { id } => {
                if lock(&self.secrets).opened(&MessageId(id), from) {
                    self.emit(UiEvent::SecretOpened {
                        contact: from,
                        id: MessageId(id),
                    });
                }
            }
            Wire::ProfileGet => {
                let p = lock(&self.profile).clone();
                let _ = s.send(&profile_wire(&p));
            }
            Wire::Profile {
                name,
                department,
                avatar,
                version,
                signature,
            } => {
                let Ok(signature) = <[u8; 64]>::try_from(signature) else {
                    return;
                };
                let signed = SignedProfile {
                    profile: Profile {
                        name,
                        department,
                        avatar: avatar.map(AvatarHash),
                        version,
                    },
                    signature,
                };
                self.profile_received(s, from, &signed);
            }
            Wire::AvatarGet { hash } => {
                let mine = lock(&self.avatar).clone();
                if let Some(a) = mine.filter(|a| a.hash.0 == hash) {
                    let _ = s.send(&Wire::Avatar { hash, data: a.webp });
                }
            }
            Wire::Avatar { hash, data } => {
                self.avatar_received(from, &s.peer.key, AvatarHash(hash), &data)
            }
            w @ (Wire::FileOffer { .. }
            | Wire::FileAccept { .. }
            | Wire::FileReject { .. }
            | Wire::FilePause { .. }
            | Wire::FileResume { .. }
            | Wire::FileCancel { .. }) => self.file_wire(s, from, w),
            Wire::Edit { id, body, at } => self.their_change(from, MessageId(id), at, Some(body)),
            Wire::Unsend { id, at } => self.their_change(from, MessageId(id), at, None),
            Wire::Typing { typing } => self.emit(UiEvent::Typing {
                contact: from,
                typing,
            }),
            Wire::React { id, emoji } => {
                // Ours to show only: a known reaction, to a message of this
                // conversation. Others (a newer build's emoji, another
                // chat's message) are ignored.
                let emoji = match emoji.as_str() {
                    "" => None,
                    e if REACTION_EMOJI.contains(&e) => Some(emoji),
                    _ => return,
                };
                let id = MessageId(id);
                let db = lock(&self.db);
                if !matches!(db.message_in(from, id), Ok(Some(_))) {
                    return;
                }
                if db.set_their_reaction(id, emoji.as_deref()).is_ok() {
                    drop(db);
                    self.emit(UiEvent::Reaction {
                        contact: from,
                        id,
                        mine: false,
                        emoji,
                    });
                }
            }
            Wire::Unknown => {}
        }
    }

    fn profile_received(&self, s: &Arc<Session>, from: ContactId, signed: &SignedProfile) {
        let key = s.peer.key;
        // A bad signature or an older version is refused; the old profile stays.
        if lock(&self.profiles).accept(&key, signed) != Ok(true) {
            return;
        }
        self.emit(UiEvent::ProfileChanged(from));
        let Some(hash) = signed.profile.avatar else {
            return;
        };
        let cached = lock(&self.avatars).get(&key, &hash);
        let ask = lock(&self.fetcher).want(key, hash, cached.is_some(), Instant::now());
        if let Some(path) = cached {
            self.emit(UiEvent::AvatarReady {
                contact: from,
                path,
            });
        } else if ask {
            let _ = s.send(&Wire::AvatarGet { hash: hash.0 });
        }
    }

    fn avatar_received(&self, from: ContactId, key: &PublicId, hash: AvatarHash, data: &[u8]) {
        // Only an avatar we asked for, matching the signed profile.
        let current = lock(&self.profiles).get(key).and_then(|p| p.avatar);
        if current != Some(hash) || !lock(&self.fetcher).take_expected(key, &hash) {
            return;
        }
        let stored = verify_received_avatar(data, &hash)
            .ok()
            .and_then(|a| lock(&self.avatars).put(key, &hash, &a.webp).ok());
        self.emit(match stored {
            Some(path) => UiEvent::AvatarReady {
                contact: from,
                path,
            },
            None => UiEvent::AvatarRejected { contact: from },
        });
    }

    fn receipt(&self, from: ContactId, id: MessageId, status: MessageStatus) {
        if lock(&self.db)
            .apply_receipt(id, from, status)
            .unwrap_or(false)
        {
            self.emit(UiEvent::Status {
                contact: from,
                id,
                status,
            });
        }
    }

    fn accept(self: &Arc<Self>, stream: TcpStream) {
        let Ok(mut ch) = Channel::respond(stream, &self.me, &self.handshake()) else {
            return;
        };
        let key = ch.peer().key;
        let verified = lock(&self.book)
            .contacts()
            .iter()
            .any(|c| c.key == key && c.state == TrustState::Verified);
        if !may_connect(self.hidden.load(Ordering::SeqCst), verified) {
            let (_, w, _) = ch.split();
            w.close();
            return;
        }
        // The dialler speaks first: a chat message, or `Open` for a
        // transfer's data connection.
        if ch.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).is_err() {
            return;
        }
        let Ok(first) = ch.recv() else { return };
        if let Some(DataMsg::Open { id }) = DataMsg::decode(&first) {
            let (reader, writer, peer) = ch.split();
            self.receive(reader, writer, &peer, TransferId(id));
            return;
        }
        if ch.set_read_timeout(None).is_err() {
            return;
        }
        self.register_with(ch, Wire::decode(&first).ok());
    }
}

/// The start of `body` a reply carries: at most `MAX_QUOTE_CHARS`
/// characters, with `…` when cut.
fn quote_text(body: &str) -> String {
    match body.char_indices().nth(MAX_QUOTE_CHARS) {
        Some((cut, _)) => format!("{}…", &body[..cut]),
        None => body.to_owned(),
    }
}

/// `ids` without repeats, first occurrence kept.
pub(super) fn distinct(ids: &[ContactId]) -> Vec<ContactId> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

/// Runs the queue pump when woken, and every [`PUMP_EVERY`] regardless.
fn pump_loop(inner: &Arc<Inner>, wake: &Receiver<()>) {
    let mut last = Instant::now();
    inner.pump_once();
    while !inner.stop.load(Ordering::SeqCst) {
        match wake.recv_timeout(POLL * 4) {
            Ok(()) => while wake.try_recv().is_ok() {},
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if last.elapsed() >= PUMP_EVERY => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        }
        last = Instant::now();
        inner.pump_once();
    }
}

fn accept_loop(inner: &Arc<Inner>, listener: &TcpListener) {
    while !inner.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let i = inner.clone();
                // Handshakes run on their own thread so a slow peer cannot
                // stall other connections.
                std::thread::spawn(move || i.accept(stream));
            }
            Err(_) => std::thread::sleep(POLL),
        }
    }
}

/// Burns secrets once read for 10 s and tells their senders, and asks for
/// avatars whose once-a-minute wait is over.
fn secret_loop(inner: &Arc<Inner>) {
    while !inner.stop.load(Ordering::Relaxed) {
        std::thread::sleep(POLL * 4);
        let due_avatars = lock(&inner.fetcher).due(Instant::now());
        for (key, hash) in due_avatars {
            let id = lock(&inner.book)
                .contacts()
                .iter()
                .find(|c| c.key == key)
                .map(|c| c.id);
            if let Some(c) = id.and_then(|id| inner.sendable(id).ok()) {
                let _ = inner.deliver(&c, &Wire::AvatarGet { hash: hash.0 }, None);
            }
        }
        inner.expire_transfers();
        let due = lock(&inner.secrets).due(Instant::now());
        for (id, contact) in due {
            inner.emit(UiEvent::SecretBurned { contact, id });
            if let Ok(c) = inner.sendable(contact) {
                // If this fails, the sender's copy stays until it restarts;
                // it is in memory only either way.
                let _ = inner.deliver(&c, &Wire::SecretOpened { id: id.0 }, None);
            }
        }
    }
}

fn profile_wire(p: &SignedProfile) -> Wire {
    Wire::Profile {
        name: p.profile.name.clone(),
        department: p.profile.department.clone(),
        avatar: p.profile.avatar.map(|h| h.0),
        version: p.profile.version,
        signature: p.signature.to_vec(),
    }
}

/// Screen capture can be blocked for the secret-message view on this OS
/// (Windows `SetWindowDisplayAffinity`, macOS `sharingType = none`). On
/// Linux it cannot, and the UI shows the warning the spec asks for.
pub const fn capture_protection_supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

#[cfg(test)]
mod tests;
