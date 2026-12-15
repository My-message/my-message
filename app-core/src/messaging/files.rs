//! File transfers between two messengers.
//!
//! ```text
//!  sender                         receiver
//!    | -- FileOffer (chat) -------->  |  nothing on disk; at most 5 waiting
//!    | <------- FileAccept (chat) --  |  user pressed "รับไฟล์" (or auto)
//!    | == new Noise channel ========> |
//!    | -- Open{id} -----------------> |
//!    | <------ Resume{entry,offset} - |  from the .part files on disk
//!    | -- Chunk ... EntryDone ------> |  hash checked, file moved into place
//!    | <-------- Finished{ok} ------- |
//! ```
//!
//! If the data connection drops, the sender dials again every
//! [`RETRY_DELAY`] for up to [`RESUME_WINDOW`], and the receiver answers with
//! where its files end. Pause closes the data connection on both sides
//! without forgetting anything.

use super::*;
use crate::channel::ChannelCloser;
use crate::db::TransferRecord;
use crate::transfer::manifest::{self, ManifestError};
use crate::transfer::{
    CHUNK_SIZE, DataMsg, FailReason, Incoming, IncomingError, MAX_PENDING_PER_PEER, ManifestEntry,
    RejectReason, TransferId, TransferStatus, total_size,
};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// How long an interrupted transfer waits for the connection to come back.
pub const RESUME_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Pause between reconnection attempts.
pub const RETRY_DELAY: Duration = Duration::from_secs(1);
/// A data connection with no traffic for this long is dropped (and resumed).
const DATA_IDLE: Duration = Duration::from_secs(30);
/// The receiver hashes the last file before answering; allow for big ones.
const FINISH_WAIT: Duration = Duration::from_secs(120);
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// What the transfer center shows for one transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferInfo {
    pub id: TransferId,
    pub contact: ContactId,
    pub outgoing: bool,
    /// First top-level file or folder name.
    pub name: String,
    pub files: usize,
    pub total: u64,
    pub done: u64,
    pub status: TransferStatus,
}

pub(super) struct Transfer {
    contact: ContactId,
    key: PublicId,
    outgoing: bool,
    entries: Vec<ManifestEntry>,
    total: u64,
    status: TransferStatus,
    created_at: i64,
    done: u64,
    /// Last time data moved (or the transfer was accepted / resumed).
    last_activity: Instant,
    /// The open data connection, to cut it on pause or cancel.
    conn: Option<ChannelCloser>,
    /// Sender: the files to read, in manifest order.
    sources: Vec<PathBuf>,
    /// Sender: a thread is sending (or retrying).
    pumping: bool,
    /// Receiver: `None` until accepted, and while a data connection uses it.
    incoming: Option<Incoming>,
    receiving: bool,
    local_path: Option<PathBuf>,
}

impl Transfer {
    fn info(&self, id: TransferId) -> TransferInfo {
        TransferInfo {
            id,
            contact: self.contact,
            outgoing: self.outgoing,
            name: top_name(&self.entries),
            files: self.entries.len(),
            total: self.total,
            done: self.done,
            status: self.status,
        }
    }

    fn cut(&mut self) {
        if let Some(c) = self.conn.take() {
            c.close();
        }
    }
}

fn top_name(entries: &[ManifestEntry]) -> String {
    entries
        .first()
        .and_then(|e| e.path.split('/').next())
        .unwrap_or_default()
        .to_owned()
}

fn manifest_hash(entries: &[ManifestEntry]) -> [u8; 32] {
    let mut bytes = Vec::new();
    ciborium::into_writer(entries, &mut bytes).expect("encoding to memory");
    *blake3::hash(&bytes).as_bytes()
}

/// Test hook: act once the receiver has this many bytes.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(super) enum Hook {
    /// Drop the data connection, as a network failure would.
    Cut(u64),
    /// Press pause on the receiving side.
    Pause(u64),
}

/// Why a data connection ended.
enum Stop {
    /// Status is no longer Active (paused, cancelled, done, failed).
    NotActive,
    /// Network trouble: try again.
    Retry,
}

impl From<ChannelError> for Stop {
    fn from(_: ChannelError) -> Self {
        Self::Retry
    }
}

impl From<std::io::Error> for Stop {
    fn from(_: std::io::Error) -> Self {
        Self::Retry
    }
}

struct Progress {
    last: Instant,
    bytes_at_last: u64,
}

impl Progress {
    fn new(done: u64) -> Self {
        Self {
            last: Instant::now(),
            bytes_at_last: done,
        }
    }
}

impl Messenger {
    /// Offer files and folders to `to`. Each file is hashed first, so this
    /// takes a while for big files: call it off the UI thread.
    ///
    /// If `to` is not reachable now (offline, key changed, or earlier file
    /// offers still wait), the choice is remembered instead and offered when
    /// it comes back; the returned id is then the outbox entry's.
    pub fn send_files(&self, to: ContactId, sources: &[PathBuf]) -> Result<TransferId, SendError> {
        let c = lock(&self.inner.book)
            .get(to)
            .cloned()
            .ok_or(SendError::UnknownContact)?;
        let waiting = lock(&self.inner.db).waiting_files_count(to)? > 0;
        if !waiting && self.inner.sendable(to).is_ok() {
            match self.inner.offer_now(&c, sources) {
                Err(SendError::Offline | SendError::Channel(_)) => {}
                r => return r,
            }
        }
        self.inner.queue_files(to, sources)
    }

    /// Offer the same files and folders to each of `to`. Every file is
    /// hashed once, however many people get it. Each person gets an offer of
    /// their own (accepted, paused or declined on its own); people who are
    /// not reachable now get it through the outbox, as with `send_files`.
    pub fn send_files_to_many(
        &self,
        to: &[ContactId],
        sources: &[PathBuf],
    ) -> Result<PerRecipient<TransferId>, SendError> {
        let to = distinct(to);
        if to.len() > MAX_RECIPIENTS {
            return Err(SendError::TooManyRecipients);
        }
        let mut built: Option<(Vec<ManifestEntry>, Vec<PathBuf>)> = None;
        let mut out = Vec::with_capacity(to.len());
        // Reachable people first: an unreachable one may take a while.
        let mut order = to;
        order.sort_by_key(|id| self.inner.sendable(*id).is_err());
        for id in order {
            let Some(c) = lock(&self.inner.book).get(id).cloned() else {
                out.push((id, Err(SendError::UnknownContact)));
                continue;
            };
            let waiting = lock(&self.inner.db).waiting_files_count(id)? > 0;
            if !waiting && self.inner.sendable(id).is_ok() {
                if built.is_none() {
                    built = Some(manifest::build(sources)?);
                }
                let (entries, files) = built.clone().expect("built above");
                match self
                    .inner
                    .offer_built(&c, entries, files, sources.first().cloned())
                {
                    Err(SendError::Offline | SendError::Channel(_)) => {}
                    r => {
                        out.push((id, r));
                        continue;
                    }
                }
            }
            out.push((id, self.inner.queue_files(id, sources)));
        }
        Ok(out)
    }

    /// File offers waiting in the outbox (waiting or failed), oldest first.
    pub fn outbox(&self) -> Vec<crate::db::OutboxFile> {
        lock(&self.inner.db).outbox_files().unwrap_or_default()
    }

    /// Forget a file offer in the outbox, whatever its state.
    pub fn cancel_outbox_file(&self, id: [u8; 16]) -> Result<(), SendError> {
        let contact = lock(&self.inner.db)
            .outbox_files()?
            .into_iter()
            .find(|f| f.id == id)
            .map(|f| f.contact)
            .ok_or(SendError::NoSuchTransfer)?;
        lock(&self.inner.db).delete_outbox_file(id)?;
        self.inner.emit(UiEvent::OutboxChanged(contact));
        Ok(())
    }

    /// Accept an offer: files will be saved under `dest`. Names already
    /// there get a number (`report (1).pdf`).
    pub fn accept_transfer(&self, id: TransferId, dest: &Path) -> Result<(), SendError> {
        self.inner.accept_transfer(id, dest)
    }

    /// Decline an offer. The sender sees "ถูกปฏิเสธ" and no data is sent.
    pub fn reject_transfer(&self, id: TransferId) -> Result<(), SendError> {
        let contact = {
            let mut ts = lock(&self.inner.transfers);
            let t = ts.get_mut(&id).ok_or(SendError::NoSuchTransfer)?;
            if t.outgoing || t.status != TransferStatus::Offered {
                return Err(SendError::NoSuchTransfer);
            }
            t.status = TransferStatus::Rejected(RejectReason::Declined);
            t.contact
        };
        self.inner.persist(id);
        self.inner.status_changed(id);
        self.inner.tell(
            contact,
            &Wire::FileReject {
                id: id.0,
                reason: RejectReason::Declined.code(),
            },
        );
        Ok(())
    }

    /// Pause an active transfer, from either side.
    pub fn pause_transfer(&self, id: TransferId) -> Result<(), SendError> {
        let contact = self.inner.pause_local(id)?;
        self.inner.tell(contact, &Wire::FilePause { id: id.0 });
        Ok(())
    }

    /// Continue a paused transfer from where it stopped.
    pub fn resume_transfer(&self, id: TransferId) -> Result<(), SendError> {
        let contact = self.inner.resume_local(id)?;
        self.inner.tell(contact, &Wire::FileResume { id: id.0 });
        Ok(())
    }

    /// Stop for good. A receiver deletes what it had not finished.
    pub fn cancel_transfer(&self, id: TransferId) -> Result<(), SendError> {
        let contact = self.inner.cancel_local(id)?;
        self.inner.tell(contact, &Wire::FileCancel { id: id.0 });
        Ok(())
    }

    /// Accept offers from verified contacts without asking, into `dir`.
    /// `None` (the default) asks every time.
    pub fn set_auto_accept(&self, dir: Option<PathBuf>) {
        *lock(&self.inner.auto_accept) = dir;
    }

    /// Everything in the transfer center since the app started.
    pub fn transfers(&self) -> Vec<TransferInfo> {
        let mut v: Vec<_> = lock(&self.inner.transfers)
            .iter()
            .map(|(id, t)| t.info(*id))
            .collect();
        v.sort_by_key(|t| t.id);
        v
    }

    pub fn transfer(&self, id: TransferId) -> Option<TransferInfo> {
        lock(&self.inner.transfers).get(&id).map(|t| t.info(id))
    }

    /// The transfer history kept in the database.
    pub fn transfer_history(&self) -> Result<Vec<TransferRecord>, DbError> {
        lock(&self.inner.db).transfers()
    }
}

impl Inner {
    /// Build the manifest (hashing every file) and send the offer now.
    pub(super) fn offer_now(
        self: &Arc<Self>,
        c: &Contact,
        sources: &[PathBuf],
    ) -> Result<TransferId, SendError> {
        let (entries, files) = manifest::build(sources)?;
        self.offer_built(c, entries, files, sources.first().cloned())
    }

    /// Send an offer for a manifest that was already built (and hashed).
    pub(super) fn offer_built(
        self: &Arc<Self>,
        c: &Contact,
        entries: Vec<ManifestEntry>,
        files: Vec<PathBuf>,
        picked: Option<PathBuf>,
    ) -> Result<TransferId, SendError> {
        let id = TransferId::random();
        let t = Transfer {
            contact: c.id,
            key: c.key,
            outgoing: true,
            total: total_size(&entries),
            entries: entries.clone(),
            status: TransferStatus::Offered,
            created_at: now_ms(),
            done: 0,
            last_activity: Instant::now(),
            conn: None,
            sources: files,
            pumping: false,
            incoming: None,
            receiving: false,
            // The first thing picked: the history then knows where it is.
            local_path: picked,
        };
        lock(&self.transfers).insert(id, t);
        let offer = Wire::FileOffer { id: id.0, entries };
        if let Err(e) = self.deliver(c, &offer, Some(Capabilities::FILE_TRANSFER)) {
            lock(&self.transfers).remove(&id);
            return Err(e);
        }
        self.persist(id);
        self.status_changed(id);
        Ok(id)
    }

    /// Remember a file offer for later: what was picked, and every file in
    /// it with its size and modification time (no hashing yet).
    pub(super) fn queue_files(
        &self,
        to: ContactId,
        sources: &[PathBuf],
    ) -> Result<TransferId, SendError> {
        let mut files = Vec::new();
        for s in sources {
            list_files(s, &mut files)?;
        }
        let id = TransferId::random();
        lock(&self.db).insert_outbox_file(&crate::db::OutboxFile {
            id: id.0,
            contact: to,
            picked: sources
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            files,
            created_at: now_ms(),
            status: crate::db::OutboxStatus::Waiting,
        })?;
        self.emit(UiEvent::OutboxChanged(to));
        self.wake();
        Ok(id)
    }

    /// Offer `c`'s waiting files in order. A file that changed or vanished
    /// fails that entry only; a delivery failure stops until the next pass.
    pub(super) fn flush_files(self: &Arc<Self>, c: &Contact) -> bool {
        use crate::db::OutboxStatus;
        let waiting: Vec<_> = lock(&self.db)
            .outbox_files()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f.contact == c.id && f.status == OutboxStatus::Waiting)
            .collect();
        for f in waiting {
            if self.stop.load(Ordering::SeqCst) {
                return false;
            }
            if !f.files.iter().all(unchanged) {
                let _ = lock(&self.db).set_outbox_status(f.id, OutboxStatus::SourceGone);
                self.emit(UiEvent::OutboxChanged(c.id));
                continue;
            }
            let picked: Vec<PathBuf> = f.picked.iter().map(PathBuf::from).collect();
            match self.offer_now(c, &picked) {
                Ok(_) => {
                    let _ = lock(&self.db).delete_outbox_file(f.id);
                    self.emit(UiEvent::OutboxChanged(c.id));
                }
                // Read error: the files changed under us after all.
                Err(SendError::Transfer(_) | SendError::Io(_)) => {
                    let _ = lock(&self.db).set_outbox_status(f.id, OutboxStatus::SourceGone);
                    self.emit(UiEvent::OutboxChanged(c.id));
                }
                Err(_) => return false,
            }
        }
        true
    }

    fn status_changed(&self, id: TransferId) {
        let e = lock(&self.transfers).get(&id).map(|t| UiEvent::Transfer {
            id,
            contact: t.contact,
            status: t.status,
        });
        if let Some(e) = e {
            self.emit(e);
        }
    }

    fn persist(&self, id: TransferId) {
        let rec = lock(&self.transfers).get(&id).map(|t| TransferRecord {
            id: id.0,
            contact: t.contact,
            outgoing: t.outgoing,
            name: top_name(&t.entries),
            size: t.total,
            manifest_hash: manifest_hash(&t.entries),
            done_bytes: t.done,
            status: t.status.code(),
            local_path: t.local_path.as_ref().map(|p| p.display().to_string()),
            created_at: t.created_at,
            updated_at: now_ms(),
        });
        if let Some(r) = rec {
            // The history is informational; a failed write does not stop the transfer.
            let _ = lock(&self.db).save_transfer(&r);
        }
    }

    fn set_status(&self, id: TransferId, status: TransferStatus) {
        if let Some(t) = lock(&self.transfers).get_mut(&id) {
            if t.status.is_final() {
                return;
            }
            t.status = status;
            if status.is_final() {
                t.cut();
                t.pumping = false;
            }
        }
        self.persist(id);
        self.status_changed(id);
    }

    /// Best-effort control message over the chat channel.
    fn tell(self: &Arc<Self>, contact: ContactId, w: &Wire) {
        if let Ok(c) = self.sendable(contact) {
            let _ = self.deliver(&c, w, None);
        }
    }

    fn accept_transfer(self: &Arc<Self>, id: TransferId, dest: &Path) -> Result<(), SendError> {
        let contact = {
            let mut ts = lock(&self.transfers);
            let t = ts.get_mut(&id).ok_or(SendError::NoSuchTransfer)?;
            if t.outgoing || t.status != TransferStatus::Offered {
                return Err(SendError::NoSuchTransfer);
            }
            let inc = Incoming::new(dest, &id.to_hex(), t.entries.clone())?;
            t.local_path = inc.top_paths().into_iter().next();
            t.incoming = Some(inc);
            t.status = TransferStatus::Active;
            t.last_activity = Instant::now();
            t.contact
        };
        let c = self.sendable(contact);
        let sent = c.and_then(|c| self.deliver(&c, &Wire::FileAccept { id: id.0 }, None));
        if let Err(e) = sent {
            // Still an offer; the user can try again when the sender is back.
            if let Some(t) = lock(&self.transfers).get_mut(&id) {
                t.incoming = None;
                t.status = TransferStatus::Offered;
            }
            return Err(e);
        }
        self.persist(id);
        self.status_changed(id);
        Ok(())
    }

    fn pause_local(&self, id: TransferId) -> Result<ContactId, SendError> {
        let contact = {
            let mut ts = lock(&self.transfers);
            let t = ts.get_mut(&id).ok_or(SendError::NoSuchTransfer)?;
            if t.status != TransferStatus::Active {
                return Err(SendError::NoSuchTransfer);
            }
            t.status = TransferStatus::Paused;
            t.cut();
            t.contact
        };
        self.persist(id);
        self.status_changed(id);
        Ok(contact)
    }

    fn resume_local(self: &Arc<Self>, id: TransferId) -> Result<ContactId, SendError> {
        let (contact, outgoing) = {
            let mut ts = lock(&self.transfers);
            let t = ts.get_mut(&id).ok_or(SendError::NoSuchTransfer)?;
            if t.status != TransferStatus::Paused {
                return Err(SendError::NoSuchTransfer);
            }
            t.status = TransferStatus::Active;
            t.last_activity = Instant::now();
            (t.contact, t.outgoing)
        };
        self.persist(id);
        self.status_changed(id);
        if outgoing {
            self.start_pump(id);
        }
        Ok(contact)
    }

    fn cancel_local(&self, id: TransferId) -> Result<ContactId, SendError> {
        let contact = {
            let mut ts = lock(&self.transfers);
            let t = ts.get_mut(&id).ok_or(SendError::NoSuchTransfer)?;
            if t.status.is_final() {
                return Err(SendError::NoSuchTransfer);
            }
            t.status = TransferStatus::Cancelled;
            t.cut();
            // If a data connection holds it, the receive loop cleans up.
            if let Some(inc) = t.incoming.take() {
                inc.cleanup();
            }
            t.contact
        };
        self.persist(id);
        self.status_changed(id);
        Ok(contact)
    }

    /// Control messages on the chat channel. `from` is the contact whose
    /// key is exactly the channel's key.
    pub(super) fn file_wire(self: &Arc<Self>, s: &Arc<Session>, from: ContactId, w: Wire) {
        let key = s.peer.key;
        // Every message but an offer must come from the transfer's peer.
        let mine = |id: &[u8; 16], outgoing: bool| {
            lock(&self.transfers)
                .get(&TransferId(*id))
                .is_some_and(|t| t.key == key && t.outgoing == outgoing)
        };
        match w {
            Wire::FileOffer { id, entries } => {
                self.offer_received(s, from, TransferId(id), entries)
            }
            Wire::FileAccept { id } if mine(&id, true) => {
                let id = TransferId(id);
                let ok = lock(&self.transfers).get_mut(&id).is_some_and(|t| {
                    let offered = t.status == TransferStatus::Offered;
                    if offered {
                        t.status = TransferStatus::Active;
                        t.last_activity = Instant::now();
                    }
                    offered
                });
                if ok {
                    self.persist(id);
                    self.status_changed(id);
                    self.start_pump(id);
                }
            }
            Wire::FileReject { id, reason } if mine(&id, true) => {
                let id = TransferId(id);
                let offered = lock(&self.transfers)
                    .get(&id)
                    .is_some_and(|t| t.status == TransferStatus::Offered);
                if offered {
                    self.set_status(
                        id,
                        TransferStatus::Rejected(RejectReason::from_code(reason)),
                    );
                }
            }
            Wire::FilePause { id } if mine(&id, true) || mine(&id, false) => {
                let _ = self.pause_local(TransferId(id));
            }
            Wire::FileResume { id } if mine(&id, true) || mine(&id, false) => {
                let _ = self.resume_local(TransferId(id));
            }
            Wire::FileCancel { id } if mine(&id, true) || mine(&id, false) => {
                let _ = self.cancel_local(TransferId(id));
            }
            _ => {}
        }
    }

    fn offer_received(
        self: &Arc<Self>,
        s: &Arc<Session>,
        from: ContactId,
        id: TransferId,
        entries: Vec<ManifestEntry>,
    ) {
        let refuse = |reason: RejectReason| {
            let _ = s.send(&Wire::FileReject {
                id: id.0,
                reason: reason.code(),
            });
        };
        if let Err(e) = manifest::validate(&entries) {
            refuse(RejectReason::BadName);
            let path = match e {
                ManifestError::BadName { path, .. } => path,
                _ => top_name(&entries),
            };
            self.emit(UiEvent::TransferRefusedName {
                contact: from,
                path,
            });
            return;
        }
        {
            let mut ts = lock(&self.transfers);
            if ts.contains_key(&id) {
                return;
            }
            let waiting = ts
                .values()
                .filter(|t| !t.outgoing && t.contact == from && t.status == TransferStatus::Offered)
                .count();
            if waiting >= MAX_PENDING_PER_PEER {
                drop(ts);
                refuse(RejectReason::Busy);
                return;
            }
            ts.insert(
                id,
                Transfer {
                    contact: from,
                    key: s.peer.key,
                    outgoing: false,
                    total: total_size(&entries),
                    entries,
                    status: TransferStatus::Offered,
                    created_at: now_ms(),
                    done: 0,
                    last_activity: Instant::now(),
                    conn: None,
                    sources: Vec::new(),
                    pumping: false,
                    incoming: None,
                    receiving: false,
                    local_path: None,
                },
            );
        }
        self.persist(id);
        let verified = lock(&self.book)
            .get(from)
            .is_some_and(|c| c.state == TrustState::Verified);
        let auto = lock(&self.auto_accept).clone().filter(|_| verified);
        if let Some(dir) = auto
            && self.accept_transfer(id, &dir).is_ok()
        {
            return;
        }
        if let Some(info) = lock(&self.transfers).get(&id).map(|t| t.info(id)) {
            self.emit(UiEvent::TransferOffered(info));
        }
    }

    // ----- sender -----------------------------------------------------------

    fn start_pump(self: &Arc<Self>, id: TransferId) {
        {
            let mut ts = lock(&self.transfers);
            let Some(t) = ts.get_mut(&id) else { return };
            if t.pumping || !t.outgoing {
                return;
            }
            t.pumping = true;
        }
        let me = self.clone();
        std::thread::spawn(move || me.pump(id));
    }

    /// Send until done, retrying dropped connections within the window.
    fn pump(self: Arc<Self>, id: TransferId) {
        loop {
            match self.send_data(id) {
                Ok(()) | Err(Stop::NotActive) => break,
                Err(Stop::Retry) => {}
            }
            let expired = lock(&self.transfers)
                .get(&id)
                .is_none_or(|t| t.last_activity.elapsed() > RESUME_WINDOW);
            if expired {
                self.set_status(id, TransferStatus::Failed(FailReason::TimedOut));
                break;
            }
            std::thread::sleep(RETRY_DELAY);
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
        }
        if let Some(t) = lock(&self.transfers).get_mut(&id) {
            t.pumping = false;
            t.conn = None;
        }
    }

    fn active(&self, id: TransferId) -> Result<(), Stop> {
        let ok = !self.stop.load(Ordering::Relaxed)
            && lock(&self.transfers)
                .get(&id)
                .is_some_and(|t| t.status == TransferStatus::Active);
        if ok { Ok(()) } else { Err(Stop::NotActive) }
    }

    fn send_data(self: &Arc<Self>, id: TransferId) -> Result<(), Stop> {
        self.active(id)?;
        let (key, entries, sources) = {
            let ts = lock(&self.transfers);
            let t = ts.get(&id).ok_or(Stop::NotActive)?;
            (t.key, t.entries.clone(), t.sources.clone())
        };
        let addr = self.dir.address(&key).ok_or(Stop::Retry)?;
        let ch = Channel::connect(addr, &self.me, Some(key))?;
        let (mut reader, mut writer, _) = ch.split();
        if let Some(t) = lock(&self.transfers).get_mut(&id) {
            t.conn = writer.closer().ok();
        }
        // A pause between the check above and storing the closer.
        self.active(id)?;
        writer.send(&DataMsg::Open { id: id.0 }.encode())?;
        reader.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let Some(DataMsg::Resume { entry, offset }) = DataMsg::decode(&reader.recv()?) else {
            return Err(Stop::Retry);
        };
        let first = entry as usize;
        if first > entries.len() || (first < entries.len() && offset > entries[first].size) {
            self.set_status(id, TransferStatus::Failed(FailReason::Protocol));
            return Err(Stop::NotActive);
        }
        let before: u64 = entries[..first].iter().map(|e| e.size).sum::<u64>() + offset;
        self.set_done(id, before);
        if before > 0 {
            self.emit(UiEvent::TransferResumed { id, from: before });
        }
        let mut progress = Progress::new(before);
        let mut done = before;
        let mut buf = vec![0u8; CHUNK_SIZE];
        for (i, e) in entries.iter().enumerate().skip(first) {
            let mut at = if i == first { offset } else { 0 };
            let mut f = match File::open(&sources[i]) {
                Ok(f) => f,
                Err(_) => {
                    self.set_status(id, TransferStatus::Failed(FailReason::Disk));
                    return Err(Stop::NotActive);
                }
            };
            f.seek(SeekFrom::Start(at))?;
            while at < e.size {
                self.active(id)?;
                let want = (e.size - at).min(CHUNK_SIZE as u64) as usize;
                let n = read_full(&mut f, &mut buf[..want])?;
                if n == 0 {
                    // The file shrank; the receiver's size check reports it.
                    break;
                }
                writer.send(
                    &DataMsg::Chunk {
                        entry: i as u32,
                        offset: at,
                        data: buf[..n].to_vec(),
                    }
                    .encode(),
                )?;
                at += n as u64;
                done += n as u64;
                self.moved(id, done, &mut progress);
            }
            writer.send(&DataMsg::EntryDone { entry: i as u32 }.encode())?;
        }
        reader.set_read_timeout(Some(FINISH_WAIT))?;
        match DataMsg::decode(&reader.recv()?) {
            Some(DataMsg::Finished { ok: true, .. }) => {
                self.set_status(id, TransferStatus::Done);
                Ok(())
            }
            Some(DataMsg::Finished { ok: false, .. }) => {
                self.set_status(id, TransferStatus::Failed(FailReason::HashMismatch));
                Ok(())
            }
            _ => Err(Stop::Retry),
        }
    }

    fn set_done(&self, id: TransferId, done: u64) {
        if let Some(t) = lock(&self.transfers).get_mut(&id) {
            t.done = done;
            t.last_activity = Instant::now();
        }
    }

    /// Record progress, and tell the UI at most every [`PROGRESS_EVERY`].
    fn moved(&self, id: TransferId, done: u64, p: &mut Progress) {
        let total = {
            let mut ts = lock(&self.transfers);
            let Some(t) = ts.get_mut(&id) else { return };
            t.done = done;
            t.last_activity = Instant::now();
            t.total
        };
        let dt = p.last.elapsed();
        if dt >= PROGRESS_EVERY || done == total {
            let bytes = done.saturating_sub(p.bytes_at_last);
            let bytes_per_sec = (bytes as f64 / dt.as_secs_f64().max(1e-3)) as u64;
            *p = Progress::new(done);
            self.emit(UiEvent::TransferProgress {
                id,
                done,
                total,
                bytes_per_sec,
            });
        }
    }

    // ----- receiver ---------------------------------------------------------

    /// A data connection opened for transfer `id`.
    pub(super) fn receive(
        self: &Arc<Self>,
        mut reader: ChannelReader,
        mut writer: ChannelWriter,
        peer: &PeerInfo,
        id: TransferId,
    ) {
        let Some(mut inc) = self.take_incoming(id, peer, &writer) else {
            writer.close();
            return;
        };
        let result = self.receive_into(&mut reader, &mut writer, id, &mut inc);
        writer.close();
        let mut ts = lock(&self.transfers);
        let Some(t) = ts.get_mut(&id) else { return };
        t.receiving = false;
        t.conn = None;
        if t.status.is_final() {
            if t.status != TransferStatus::Done {
                inc.cleanup();
            }
        } else {
            t.incoming = Some(inc);
        }
        drop(ts);
        if let Err(Some(reason)) = result {
            self.set_status(id, TransferStatus::Failed(reason));
        }
    }

    /// The transfer's writer, once no other connection is using it. A newer
    /// connection replaces a stale one.
    fn take_incoming(
        &self,
        id: TransferId,
        peer: &PeerInfo,
        w: &ChannelWriter,
    ) -> Option<Incoming> {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            {
                let mut ts = lock(&self.transfers);
                let t = ts.get_mut(&id)?;
                if t.outgoing || t.key != peer.key || t.status != TransferStatus::Active {
                    return None;
                }
                if let Some(inc) = t.incoming.take() {
                    t.receiving = true;
                    t.conn = w.closer().ok();
                    t.last_activity = Instant::now();
                    return Some(inc);
                }
                if !t.receiving {
                    return None;
                }
                t.cut();
            }
            if Instant::now() > end {
                return None;
            }
            std::thread::sleep(POLL);
        }
    }

    /// `Err(None)`: the connection ended, keep what we have.
    /// `Err(Some(r))`: the transfer failed.
    fn receive_into(
        self: &Arc<Self>,
        reader: &mut ChannelReader,
        writer: &mut ChannelWriter,
        id: TransferId,
        inc: &mut Incoming,
    ) -> Result<(), Option<FailReason>> {
        let disk = |_| Some(FailReason::Disk);
        let (entry, offset) = inc.resume_point().map_err(disk)?;
        let mut done = inc.received();
        self.set_done(id, done);
        writer
            .send(&DataMsg::Resume { entry, offset }.encode())
            .map_err(|_| None)?;
        reader.set_read_timeout(Some(DATA_IDLE)).map_err(|_| None)?;
        let mut progress = Progress::new(done);
        loop {
            if self.active(id).is_err() {
                return Err(None);
            }
            let bytes = reader.recv().map_err(|_| None)?;
            match DataMsg::decode(&bytes) {
                Some(DataMsg::Chunk {
                    entry,
                    offset,
                    data,
                }) => {
                    inc.write(entry, offset, &data).map_err(|e| match e {
                        IncomingError::Io(_) => Some(FailReason::Disk),
                        _ => Some(FailReason::Protocol),
                    })?;
                    done += data.len() as u64;
                    self.moved(id, done, &mut progress);
                    #[cfg(test)]
                    self.run_hook(id, done);
                }
                Some(DataMsg::EntryDone { entry }) => match inc.finish_entry(entry) {
                    Ok(_) if inc.is_complete() => {
                        let _ = writer.send(
                            &DataMsg::Finished {
                                ok: true,
                                reason: None,
                            }
                            .encode(),
                        );
                        let paths = inc.top_paths();
                        self.set_status(id, TransferStatus::Done);
                        let contact = lock(&self.transfers).get(&id).map(|t| t.contact);
                        if let Some(contact) = contact {
                            self.emit(UiEvent::TransferReceived { id, contact, paths });
                        }
                        return Ok(());
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let reason = match e {
                            IncomingError::HashMismatch | IncomingError::Incomplete => {
                                FailReason::HashMismatch
                            }
                            IncomingError::Io(_) | IncomingError::Path(_) => FailReason::Disk,
                            _ => FailReason::Protocol,
                        };
                        let _ = writer.send(
                            &DataMsg::Finished {
                                ok: false,
                                reason: Some(format!("{e}")),
                            }
                            .encode(),
                        );
                        inc.cleanup();
                        return Err(Some(reason));
                    }
                },
                _ => return Err(Some(FailReason::Protocol)),
            }
        }
    }

    #[cfg(test)]
    fn run_hook(self: &Arc<Self>, id: TransferId, done: u64) {
        let hook = {
            let mut h = lock(&self.hook);
            match *h {
                Some(Hook::Cut(at) | Hook::Pause(at)) if done >= at => h.take(),
                _ => None,
            }
        };
        match hook {
            Some(Hook::Cut(_)) => {
                if let Some(t) = lock(&self.transfers).get_mut(&id) {
                    t.cut();
                }
            }
            Some(Hook::Pause(_)) => {
                if let Ok(contact) = self.pause_local(id) {
                    // The real API sends this from the UI thread; here we are
                    // on the data thread, so do it on another.
                    let me = self.clone();
                    std::thread::spawn(move || me.tell(contact, &Wire::FilePause { id: id.0 }));
                }
            }
            None => {}
        }
    }

    /// Shutting down: close every data connection so their threads end.
    pub(super) fn cut_all_transfers(&self) {
        for t in lock(&self.transfers).values_mut() {
            t.cut();
        }
    }

    /// Incoming transfers whose connection never came back.
    pub(super) fn expire_transfers(&self) {
        let expired: Vec<TransferId> = lock(&self.transfers)
            .iter()
            .filter(|(_, t)| {
                !t.outgoing
                    && t.status == TransferStatus::Active
                    && !t.receiving
                    && t.last_activity.elapsed() > RESUME_WINDOW
            })
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            if let Some(inc) = lock(&self.transfers)
                .get_mut(&id)
                .and_then(|t| t.incoming.take())
            {
                inc.cleanup();
            }
            self.set_status(id, TransferStatus::Failed(FailReason::TimedOut));
        }
    }
}

/// Read until `buf` is full or the file ends.
fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

impl From<ManifestError> for SendError {
    fn from(e: ManifestError) -> Self {
        Self::Transfer(e.to_string())
    }
}

impl From<IncomingError> for SendError {
    fn from(e: IncomingError) -> Self {
        Self::Transfer(e.to_string())
    }
}

fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Every regular file at or under `path`, with size and modification time.
fn list_files(path: &Path, out: &mut Vec<crate::db::OutboxSource>) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        let mut children: Vec<_> = std::fs::read_dir(path)?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<_, _>>()?;
        children.sort();
        for child in children {
            list_files(&child, out)?;
        }
    } else if meta.is_file() {
        out.push(crate::db::OutboxSource {
            path: path.to_string_lossy().into_owned(),
            size: meta.len(),
            mtime_ms: mtime_ms(&meta),
        });
    }
    Ok(())
}

/// The file is still there with the same size and modification time.
fn unchanged(s: &crate::db::OutboxSource) -> bool {
    std::fs::metadata(&s.path)
        .is_ok_and(|m| m.is_file() && m.len() == s.size && mtime_ms(&m) == s.mtime_ms)
}
