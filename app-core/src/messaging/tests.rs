//! Two (or three) messengers on loopback, each with its own encrypted
//! database and a hand-filled directory.

use super::*;
use crate::identity::MemoryStore;
use std::path::PathBuf;

pub(super) struct Node {
    pub(super) m: Messenger,
    pub(super) rx: Receiver<UiEvent>,
    pub(super) key: PublicId,
    pub(super) dir: Arc<MapDirectory>,
    /// Last, so it is dropped last.
    pub(super) tmp: TmpDir,
}

/// Deleted after the messenger (fields drop in order): on Windows the
/// database cannot be removed while it is open, and connection threads
/// may hold it for a moment after shutdown.
pub(super) struct TmpDir(PathBuf);

impl Drop for TmpDir {
    fn drop(&mut self) {
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl std::ops::Deref for TmpDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

pub(super) fn node(name: &str) -> Node {
    let me = Identity::generate().unwrap();
    let key = me.public();
    let tmp = std::env::temp_dir().join(format!(
        "mymsg-msgr-{}-{name}-{}",
        std::process::id(),
        &crate::discovery::announce::instance_name(&key)[..8]
    ));
    let db = Database::open(&tmp.join("db"), &MemoryStore::default()).unwrap();
    let dir = Arc::new(MapDirectory::default());
    let (m, rx) = Messenger::start(me, db, dir.clone(), 0, &tmp.join("avatars")).unwrap();
    Node {
        m,
        rx,
        key,
        dir,
        tmp: TmpDir(tmp),
    }
}

impl Node {
    pub(super) fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.m.port()))
    }

    /// Make `other` visible to `self` (as discovery would) and return its contact id.
    pub(super) fn sees(&self, other: &Node, name: &str) -> ContactId {
        self.dir.set(other.key, other.addr(), name);
        self.m.peer_seen(other.key, name)
    }

    /// The first event matching `pred` within `within`.
    pub(super) fn wait(
        &self,
        within: Duration,
        pred: impl Fn(&UiEvent) -> bool,
    ) -> Option<UiEvent> {
        let end = Instant::now() + within;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(e) if pred(&e) => return Some(e),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    pub(super) fn drain(&self) {
        while self.rx.try_recv().is_ok() {}
    }
}

pub(super) fn pair() -> (Node, Node, ContactId, ContactId) {
    let (a, b) = (node("a"), node("b"));
    let b_at_a = a.sees(&b, "Somying");
    let a_at_b = b.sees(&a, "Somchai");
    a.drain();
    b.drain();
    (a, b, b_at_a, a_at_b)
}

pub(super) const SEC: Duration = Duration::from_secs(1);

#[test]
fn a_message_arrives_within_a_second_and_is_delivered() {
    let (a, b, b_at_a, a_at_b) = pair();
    let start = Instant::now();
    let sent = a.m.send_text(b_at_a, "สวัสดีสมหญิง").unwrap();
    assert_eq!(sent.status, MessageStatus::Sent);
    assert_eq!(sent.id.0[..6], new_message_id(sent.created_at).0[..6]);

    let got = b
        .wait(SEC, |e| matches!(e, UiEvent::Message(_)))
        .expect("arrived");
    assert!(start.elapsed() < SEC);
    let UiEvent::Message(m) = got else {
        unreachable!()
    };
    assert_eq!(m.body, "สวัสดีสมหญิง");
    assert_eq!(m.id, sent.id);
    assert_eq!(m.created_at, sent.created_at);
    assert_eq!(m.contact, a_at_b);

    assert!(a.wait(SEC, |e| matches!(e, UiEvent::Status { status: MessageStatus::Delivered, id, .. } if *id == sent.id)).is_some());
    assert_eq!(
        a.m.conversation(b_at_a).unwrap()[0].status,
        MessageStatus::Delivered
    );
    assert_eq!(b.m.conversation(a_at_b).unwrap().len(), 1);

    // First contact remembered the keys on both sides (TOFU).
    assert_eq!(a.m.contact(b_at_a).unwrap().state, TrustState::Unverified);
    assert_eq!(b.m.contact(a_at_b).unwrap().state, TrustState::Unverified);
}

#[test]
fn the_same_message_sent_twice_shows_once() {
    let (a, b, b_at_a, a_at_b) = pair();
    let c = a.m.contact(b_at_a).unwrap();
    let w = Wire::Msg {
        id: new_message_id(now_ms()).0,
        created_at: now_ms(),
        body: "once".into(),
    };
    a.m.inner.deliver(&c, &w, None).unwrap();
    a.m.inner.deliver(&c, &w, None).unwrap();
    // And once more over a brand-new connection, as after a network hiccup.
    a.m.inner.drop_session(&b.key);
    a.m.inner.deliver(&c, &w, None).unwrap();

    assert!(b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).is_some());
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none()
    );
    assert_eq!(b.m.conversation(a_at_b).unwrap().len(), 1);
}

#[test]
fn opening_the_chat_sends_a_read_receipt() {
    let (a, b, b_at_a, a_at_b) = pair();
    let m1 = a.m.send_text(b_at_a, "one").unwrap();
    let m2 = a.m.send_text(b_at_a, "two").unwrap();
    for _ in 0..2 {
        b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).unwrap();
    }
    assert_eq!(b.m.mark_read(a_at_b).unwrap(), 2);
    assert_eq!(b.m.mark_read(a_at_b).unwrap(), 0);

    for id in [m1.id, m2.id] {
        assert!(
            a.wait(SEC, |e| matches!(e, UiEvent::Status { status: MessageStatus::Read, id: i, .. } if *i == id))
                .is_some()
        );
    }
    assert!(
        a.m.conversation(b_at_a)
            .unwrap()
            .iter()
            .all(|m| m.status == MessageStatus::Read)
    );
    assert!(
        b.m.conversation(a_at_b)
            .unwrap()
            .iter()
            .all(|m| m.status == MessageStatus::Read)
    );
}

#[test]
fn offline_peer_disables_the_composer_and_refuses_new_messages() {
    let (a, b, b_at_a, _) = pair();
    assert_eq!(a.m.composer(b_at_a), Composer::Enabled);

    a.dir.remove(&b.key);
    a.m.presence_changed(&b.key);
    assert_eq!(
        a.wait(SEC, |e| matches!(e, UiEvent::Composer { .. })),
        Some(UiEvent::Composer {
            contact: b_at_a,
            state: Composer::Offline
        })
    );
    assert!(matches!(
        a.m.send_text(b_at_a, "hello?"),
        Err(SendError::Offline)
    ));
    assert!(matches!(
        a.m.send_secret(b_at_a, "psst"),
        Err(SendError::Offline)
    ));
    assert!(
        a.m.conversation(b_at_a).unwrap().is_empty(),
        "nothing queued"
    );

    a.dir.set(b.key, b.addr(), "Somying");
    a.m.presence_changed(&b.key);
    assert_eq!(
        a.wait(SEC, |e| matches!(e, UiEvent::Composer { .. })),
        Some(UiEvent::Composer {
            contact: b_at_a,
            state: Composer::Enabled
        })
    );
    a.m.send_text(b_at_a, "back").unwrap();
}

#[test]
fn secret_burns_on_both_sides_and_never_reaches_the_database() {
    let (a, b, b_at_a, a_at_b) = pair();
    // A normal message first, so each database has something in it.
    a.m.send_text(b_at_a, "normal").unwrap();
    b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).unwrap();

    let body = "รหัสตู้เซฟ 4321 secret-marker";
    assert_eq!(a.m.supports_secrets(b_at_a), Some(true));
    let id = a.m.send_secret(b_at_a, body).unwrap();
    let Some(UiEvent::SecretReceived {
        contact, id: rid, ..
    }) = b.wait(SEC, |e| matches!(e, UiEvent::SecretReceived { .. }))
    else {
        panic!("secret not received")
    };
    assert_eq!((contact, rid), (a_at_b, id));
    assert!(a.m.secret_exists(id) && b.m.secret_exists(id));
    assert!(!a.m.db_contains("secret-marker"));
    assert!(!b.m.db_contains("secret-marker"));
    assert!(a.m.db_contains("normal"), "the check itself works");

    // Held briefly: shown, then blurred again, not burned.
    assert_eq!(b.m.reveal_secret(id).unwrap().as_str(), body);
    b.m.hide_secret(id);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::SecretBurned { .. }))
            .is_none()
    );

    // Held for 10 s in total (time fast-forwarded): burned on both sides.
    b.m.reveal_secret(id).unwrap();
    lock(&b.m.inner.secrets).hide(&id, Instant::now() + READ_TIME);
    assert!(
        b.wait(
            SEC * 2,
            |e| matches!(e, UiEvent::SecretBurned { id: i, .. } if *i == id)
        )
        .is_some()
    );
    assert!(
        a.wait(
            SEC * 2,
            |e| matches!(e, UiEvent::SecretOpened { id: i, .. } if *i == id)
        )
        .is_some()
    );
    assert!(!a.m.secret_exists(id));
    assert!(!b.m.secret_exists(id));
    assert!(b.m.reveal_secret(id).is_none());
    assert!(!a.m.db_contains("secret-marker"));
    assert!(!b.m.db_contains("secret-marker"));
}

#[test]
fn a_fake_key_at_the_contacts_address_blocks_sending() {
    let (a, b, b_at_a, _) = pair();
    a.m.send_text(b_at_a, "hi").unwrap();
    a.m.mark_verified(b_at_a).unwrap();

    // Bob goes away; Mallory announces herself at "Bob's" address.
    let mallory = node("mallory");
    a.m.inner.drop_session(&b.key);
    a.dir.set(b.key, mallory.addr(), "Somying");
    drop(b);

    let err = a.m.send_text(b_at_a, "are you there?").unwrap_err();
    assert!(matches!(err, SendError::KeyChanged), "{err:?}");
    assert!(matches!(
        a.m.contact(b_at_a).unwrap().state,
        TrustState::KeyChanged(_)
    ));
    assert_eq!(a.m.composer(b_at_a), Composer::KeyChanged);
    assert!(
        a.wait(SEC, |e| matches!(
            e,
            UiEvent::Composer {
                state: Composer::KeyChanged,
                ..
            }
        ))
        .is_some()
    );
    assert!(matches!(
        a.m.send_text(b_at_a, "again"),
        Err(SendError::KeyChanged)
    ));
    // Mallory received nothing.
    assert!(
        mallory
            .wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none()
    );
}

#[test]
fn hidden_user_only_hears_from_verified_contacts() {
    let (a, b, b_at_a, a_at_b) = pair();
    let stranger = node("stranger");
    let b_at_s = stranger.sees(&b, "Somying");
    b.m.set_hidden(true);
    // Still New at B: comparing codes remembers and verifies the key at once.
    b.m.mark_verified(a_at_b).unwrap();

    a.m.send_text(b_at_a, "from a friend").unwrap();
    assert!(
        b.wait(
            SEC,
            |e| matches!(e, UiEvent::Message(m) if m.body == "from a friend")
        )
        .is_some()
    );

    let _ = stranger.m.send_text(b_at_s, "from a stranger");
    assert!(
        b.wait(
            SEC,
            |e| matches!(e, UiEvent::Message(m) if m.body == "from a stranger")
        )
        .is_none()
    );
}

#[test]
fn a_message_from_an_unknown_key_creates_a_contact() {
    let (a, b) = (node("a"), node("b"));
    let b_at_a = a.sees(&b, "Somying");
    // B has not seen A on the radar yet.
    a.m.send_text(b_at_a, "hello stranger").unwrap();
    let Some(UiEvent::Message(m)) = b.wait(SEC, |e| matches!(e, UiEvent::Message(_))) else {
        panic!("not received")
    };
    let c = b.m.contact(m.contact).unwrap();
    assert_eq!(c.key, a.key);
    assert_eq!(c.state, TrustState::Unverified);
}

#[test]
fn capture_protection_matches_the_platform() {
    assert_eq!(
        capture_protection_supported(),
        cfg!(any(target_os = "windows", target_os = "macos"))
    );
}

fn photo() -> Vec<u8> {
    crate::profile::avatar::tests::jpeg_with_gps(800, 600)
}

#[test]
fn a_new_peer_s_profile_and_avatar_arrive_over_the_channel() {
    let (a, b, _, a_at_b) = pair();
    let signed = a.m.set_my_profile("สมชาย", "บัญชี", Some(&photo())).unwrap();
    assert_eq!(signed.profile.version, 1);
    let short = a.m.my_avatar_short_hash().unwrap();
    assert_eq!(short.len(), 16);

    // B sees A announce profile version 1.
    b.m.peer_announced(a.key, "สมชาย", 1);
    assert!(
        b.wait(
            SEC * 2,
            |e| matches!(e, UiEvent::ProfileChanged(c) if *c == a_at_b)
        )
        .is_some()
    );
    assert_eq!(b.m.profile(a_at_b).unwrap().department, "บัญชี");
    let Some(UiEvent::AvatarReady { path, .. }) =
        b.wait(SEC * 2, |e| matches!(e, UiEvent::AvatarReady { .. }))
    else {
        panic!("avatar not received")
    };
    assert!(path.exists());
    assert_eq!(b.m.avatar_path(a_at_b), Some(path.clone()));
    // What B keeps is its own re-encoding: a valid small WebP.
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.len() <= crate::profile::avatar::MAX_AVATAR_BYTES);
    assert!(image::load_from_memory(&bytes).is_ok());

    // A changes department: a newer version replaces the old one.
    a.m.set_my_profile("สมชาย", "การตลาด", Some(&photo()))
        .unwrap();
    assert!(
        b.wait(SEC * 2, |e| matches!(e, UiEvent::ProfileChanged(_)))
            .is_some()
    );
    assert_eq!(b.m.profile(a_at_b).unwrap().department, "การตลาด");
    assert_eq!(b.m.profile(a_at_b).unwrap().version, 2);
}

#[test]
fn a_cached_avatar_is_not_fetched_again() {
    let (a, b, _, a_at_b) = pair();
    a.m.set_my_profile("A", "", Some(&photo())).unwrap();
    b.m.peer_announced(a.key, "A", 1);
    assert!(
        b.wait(SEC * 2, |e| matches!(e, UiEvent::AvatarReady { .. }))
            .is_some()
    );

    // A bumps its profile with the same photo (same hash): B shows the
    // avatar from its cache and asks A for nothing.
    let before = lock(&b.m.inner.fetcher).due(Instant::now() + Duration::from_secs(3600));
    assert!(before.is_empty());
    a.m.set_my_profile("A", "", Some(&photo())).unwrap();
    let Some(UiEvent::AvatarReady { path, .. }) =
        b.wait(SEC * 2, |e| matches!(e, UiEvent::AvatarReady { .. }))
    else {
        panic!("cached avatar not shown")
    };
    assert_eq!(b.m.avatar_path(a_at_b), Some(path));
    // Nothing is waiting to be fetched.
    assert!(
        lock(&b.m.inner.fetcher)
            .due(Instant::now() + Duration::from_secs(3600))
            .is_empty()
    );
}

#[test]
fn a_tampered_profile_is_refused_and_the_old_one_stays() {
    let (a, b, b_at_a, a_at_b) = pair();
    a.m.set_my_profile("สมชาย", "บัญชี", None).unwrap();
    b.m.peer_announced(a.key, "สมชาย", 1);
    assert!(
        b.wait(SEC * 2, |e| matches!(e, UiEvent::ProfileChanged(_)))
            .is_some()
    );

    // A sends a version 2 whose department was changed after signing.
    let mut forged = a.m.my_profile();
    forged.profile.version = 2;
    forged.profile.department = "ผู้บริหาร".into();
    let c = a.m.contact(b_at_a).unwrap();
    a.m.inner.deliver(&c, &profile_wire(&forged), None).unwrap();
    assert!(
        b.wait(SEC, |e| matches!(e, UiEvent::ProfileChanged(_)))
            .is_none()
    );
    assert_eq!(b.m.profile(a_at_b).unwrap().department, "บัญชี");
}

#[test]
fn an_avatar_that_does_not_match_its_hash_is_dropped() {
    let (a, b, _, a_at_b) = pair();
    a.m.set_my_profile("A", "", Some(&photo())).unwrap();
    // A serves different bytes under the announced hash.
    if let Some(av) = lock(&a.m.inner.avatar).as_mut() {
        av.webp[40] ^= 0xff;
    }
    b.m.peer_announced(a.key, "A", 1);
    assert!(
        b.wait(
            SEC * 2,
            |e| matches!(e, UiEvent::AvatarRejected { contact } if *contact == a_at_b)
        )
        .is_some()
    );
    assert_eq!(b.m.avatar_path(a_at_b), None);
}

#[test]
fn unrequested_avatars_are_ignored() {
    let (a, b, b_at_a, a_at_b) = pair();
    a.m.set_my_profile("A", "", None).unwrap();
    b.m.peer_announced(a.key, "A", 1);
    assert!(
        b.wait(SEC * 2, |e| matches!(e, UiEvent::ProfileChanged(_)))
            .is_some()
    );
    let junk = vec![1u8; 100];
    let c = a.m.contact(b_at_a).unwrap();
    a.m.inner
        .deliver(
            &c,
            &Wire::Avatar {
                hash: AvatarHash::of(&junk).0,
                data: junk,
            },
            None,
        )
        .unwrap();
    assert!(
        b.wait(SEC, |e| matches!(
            e,
            UiEvent::AvatarReady { .. } | UiEvent::AvatarRejected { .. }
        ))
        .is_none()
    );
    assert_eq!(b.m.avatar_path(a_at_b), None);
}

#[test]
fn a_restored_profile_keeps_its_version_and_photo() {
    let a = node("restore");
    let first = a.m.set_my_profile("สมชาย", "บัญชี", Some(&photo())).unwrap();
    let webp = a.m.my_avatar_webp().unwrap();
    // The next run puts back what was saved.
    let back =
        a.m.restore_my_profile("สมชาย", "บัญชี", Some(webp), first.profile.version);
    assert_eq!(back.profile, first.profile);
    assert!(back.verify(&a.key));
    // Changing only the name keeps the photo and goes up a version.
    let next =
        a.m.update_my_profile("สมชาย ใจดี", "บัญชี", PhotoChange::Keep)
            .unwrap();
    assert_eq!(next.profile.version, first.profile.version + 1);
    assert_eq!(next.profile.avatar, first.profile.avatar);
}

#[test]
fn a_contact_can_be_verified_before_any_message() {
    let (a, b, b_at_a, a_at_b) = pair();
    assert_eq!(a.m.verification_code(b_at_a), b.m.verification_code(a_at_b));
    assert_eq!(a.m.verification_code(b_at_a).unwrap().len(), 8);
    a.m.mark_verified(b_at_a).unwrap();
    assert_eq!(a.m.contact(b_at_a).unwrap().state, TrustState::Verified);
}
