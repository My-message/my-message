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
    // Every message goes through the queue; the pump sends it at once.
    assert_eq!(sent.status, MessageStatus::Queued);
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
        auto: false,
        reply: None,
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
fn offline_peer_keeps_the_composer_and_queues_messages_but_not_secrets() {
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
    let queued = a.m.send_text(b_at_a, "hello?").unwrap();
    assert_eq!(queued.status, MessageStatus::Queued);
    assert!(matches!(
        a.m.send_secret(b_at_a, "psst-offline"),
        Err(SendError::Offline)
    ));
    assert!(!a.m.db_contains("psst-offline"), "secrets are never queued");
    let conv = a.m.conversation(b_at_a).unwrap();
    assert_eq!(conv.len(), 1);
    assert_eq!(conv[0].status, MessageStatus::Queued);
    assert_eq!(a.m.pending(b_at_a), 1);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none(),
        "nothing sent while offline"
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
    assert!(
        b.wait(
            SEC * 2,
            |e| matches!(e, UiEvent::Message(m) if m.body == "hello?")
        )
        .is_some()
    );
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

    // Queued; the pump's attempt meets the wrong key and stops there.
    let waiting = a.m.send_text(b_at_a, "are you there?").unwrap();
    assert!(
        a.wait(SEC * 2, |e| matches!(
            e,
            UiEvent::Composer {
                state: Composer::KeyChanged,
                ..
            }
        ))
        .is_some()
    );
    assert!(matches!(
        a.m.contact(b_at_a).unwrap().state,
        TrustState::KeyChanged(_)
    ));
    assert_eq!(a.m.composer(b_at_a), Composer::KeyChanged);
    // More messages still wait, and nothing goes out while the key changed.
    a.m.send_text(b_at_a, "again").unwrap();
    a.m.inner.pump_once();
    let conv = a.m.conversation(b_at_a).unwrap();
    assert!(
        conv.iter()
            .filter(|m| m.id == waiting.id || m.body == "again")
            .all(|m| m.status == MessageStatus::Queued)
    );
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

// ----- outgoing queue (offline-delivery) ----------------------------------

fn bodies_from(n: &Node, contact: ContactId) -> Vec<String> {
    n.m.conversation(contact)
        .unwrap()
        .into_iter()
        .map(|m| m.body)
        .collect()
}

fn status_of(n: &Node, contact: ContactId, id: MessageId) -> MessageStatus {
    n.m.conversation(contact)
        .unwrap()
        .into_iter()
        .find(|m| m.id == id)
        .unwrap()
        .status
}

/// Wait until `id` reaches `want` at `n`, polling the database.
fn until_status(n: &Node, contact: ContactId, id: MessageId, want: MessageStatus) -> bool {
    let end = Instant::now() + SEC * 10;
    while Instant::now() < end {
        if status_of(n, contact, id) == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn go_offline(a: &Node, b: &Node) {
    a.dir.remove(&b.key);
    a.m.presence_changed(&b.key);
}

fn come_back(a: &Node, b: &Node) {
    a.dir.set(b.key, b.addr(), "Somying");
    a.m.presence_changed(&b.key);
}

#[test]
fn queued_messages_arrive_in_order_when_the_contact_comes_back() {
    let (a, b, b_at_a, a_at_b) = pair();
    go_offline(&a, &b);
    let sent: Vec<_> = ["หนึ่ง", "สอง", "สาม"]
        .iter()
        .map(|t| {
            std::thread::sleep(Duration::from_millis(3)); // distinct times
            a.m.send_text(b_at_a, t).unwrap()
        })
        .collect();
    assert_eq!(a.m.pending(b_at_a), 3);
    assert_eq!(a.m.pending_total(), 3);

    let start = Instant::now();
    come_back(&a, &b);
    for m in &sent {
        assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    }
    assert!(start.elapsed() < SEC * 10);
    assert_eq!(bodies_from(&b, a_at_b), ["หนึ่ง", "สอง", "สาม"]);
    // The recipient keeps the time each was written.
    let got = b.m.conversation(a_at_b).unwrap();
    assert!(
        got.iter()
            .zip(&sent)
            .all(|(g, s)| g.created_at == s.created_at)
    );
    assert_eq!(a.m.pending(b_at_a), 0);
}

#[test]
fn a_changed_key_holds_the_queue_until_the_user_accepts_it() {
    let (a, b, b_at_a, _) = pair();
    a.m.mark_verified(b_at_a).unwrap();
    // Bob is gone; "Bob" comes back with another key.
    let newbob = node("newbob");
    let a_at_new = newbob.sees(&a, "Somchai");
    a.m.inner.drop_session(&b.key);
    a.dir.set(b.key, newbob.addr(), "Somying");
    drop(b);

    let m = a.m.send_text(b_at_a, "รอก่อน").unwrap();
    assert!(
        a.wait(SEC * 2, |e| matches!(
            e,
            UiEvent::Composer {
                state: Composer::KeyChanged,
                ..
            }
        ))
        .is_some()
    );
    a.m.inner.pump_once();
    assert_eq!(status_of(&a, b_at_a, m.id), MessageStatus::Queued);
    assert!(
        newbob
            .wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none()
    );

    // The user accepts the new key: the queue goes out to it.
    a.dir.set(newbob.key, newbob.addr(), "Somying");
    a.m.accept_new_key(b_at_a).unwrap();
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    assert_eq!(bodies_from(&newbob, a_at_new), ["รอก่อน"]);
}

#[test]
fn cancelled_messages_never_leave_and_old_ones_expire_and_can_be_retried() {
    let (a, b, b_at_a, a_at_b) = pair();
    go_offline(&a, &b);
    let gone = a.m.send_text(b_at_a, "ยกเลิกแล้ว").unwrap();
    assert_eq!(a.m.cancel_message(gone.id).unwrap(), b_at_a);
    assert!(matches!(
        a.m.cancel_message(gone.id),
        Err(SendError::NotQueued)
    ));

    // A message written 8 days ago expires on the next pump pass.
    let old = StoredMessage {
        id: new_message_id(1),
        contact: b_at_a,
        direction: Direction::Outgoing,
        body: "เก่ามาก".into(),
        created_at: now_ms() - 8 * 86_400_000,
        status: MessageStatus::Queued,
        auto: false,
        reply: None,
        edit: Default::default(),
    };
    lock(&a.m.inner.db).insert_message(&old).unwrap();
    a.m.inner.pump_once();
    assert_eq!(status_of(&a, b_at_a, old.id), MessageStatus::Failed);
    assert!(a.wait(SEC, |e| matches!(e, UiEvent::Status { id, status: MessageStatus::Failed, .. } if *id == old.id)).is_some());

    // Retry puts it back; it goes out once the contact is back.
    let back = a.m.retry_message(old.id).unwrap();
    assert_eq!(back.status, MessageStatus::Queued);
    come_back(&a, &b);
    assert!(until_status(&a, b_at_a, old.id, MessageStatus::Delivered));
    assert_eq!(bodies_from(&b, a_at_b), ["เก่ามาก"]);
}

#[test]
fn a_full_queue_refuses_more() {
    let (a, b, b_at_a, _) = pair();
    go_offline(&a, &b);
    for i in 0..MAX_QUEUED {
        a.m.send_text(b_at_a, &format!("{i}")).unwrap();
    }
    assert!(matches!(
        a.m.send_text(b_at_a, "one too many"),
        Err(SendError::QueueFull)
    ));
}

#[test]
fn sending_again_after_a_lost_ack_shows_the_message_once() {
    let (a, b, b_at_a, a_at_b) = pair();
    let m = a.m.send_text(b_at_a, "ครั้งเดียว").unwrap();
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));

    // As if the ack was lost and the connection dropped: back in the queue.
    a.m.inner.drop_session(&b.key);
    lock(&a.m.inner.db)
        .set_message_status(m.id, MessageStatus::Queued)
        .unwrap();
    a.m.inner.wake();
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    assert_eq!(bodies_from(&b, a_at_b), ["ครั้งเดียว"]);
}

#[test]
fn a_contact_that_never_answers_does_not_hold_up_the_others() {
    let a = node("a");
    // A listener that accepts connections but never says a word: a
    // handshake with it waits for the full timeout.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let ghost = Identity::generate().unwrap().public();
    a.dir.set(ghost, silent.local_addr().unwrap(), "Ghost");
    let ghost_at_a = a.m.peer_seen(ghost, "Ghost");
    let b = node("b");
    let b_at_a = a.sees(&b, "Somying");
    assert!(
        ghost_at_a.0 < b_at_a.0,
        "the ghost comes first in the queue"
    );
    let a_at_b = b.sees(&a, "Somchai");

    a.m.send_text(ghost_at_a, "ไม่มีใครตอบ").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let start = Instant::now();
    let m = a.m.send_text(b_at_a, "ถึงก่อน").unwrap();
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    assert!(start.elapsed() < SEC * 2, "took {:?}", start.elapsed());
    assert_eq!(bodies_from(&b, a_at_b), ["ถึงก่อน"]);
    drop(silent);
}

// ----- sending to several people (multi-recipient-send) ---------------------

/// `a` plus `n` others who all see each other; returns each other's id at
/// `a` and `a`'s id at them.
pub(super) fn crowd(n: usize) -> (Node, Vec<(Node, ContactId, ContactId)>) {
    let a = node("a");
    let others = (0..n)
        .map(|i| {
            let o = node(&format!("p{i}"));
            let at_a = a.sees(&o, &format!("คน{i}"));
            let a_at = o.sees(&a, "Somchai");
            (o, at_a, a_at)
        })
        .collect();
    a.drain();
    (a, others)
}

#[test]
fn one_message_to_three_people_lands_in_each_chat_separately() {
    let (a, others) = crowd(3);
    let ids: Vec<_> = others.iter().map(|(_, at_a, _)| *at_a).collect();
    let res = a.m.send_text_to_many(&ids, "ประชุมย้ายไปห้อง 3").unwrap();
    assert_eq!(res.len(), 3);
    let sent: Vec<_> = res.into_iter().map(|(_, r)| r.unwrap()).collect();
    let mut unique: Vec<_> = sent.iter().map(|m| m.id).collect();
    unique.dedup();
    assert_eq!(
        unique.len(),
        3,
        "each person gets a message id of their own"
    );
    for ((o, at_a, a_at), m) in others.iter().zip(&sent) {
        assert_eq!(m.contact, *at_a);
        assert!(until_status(&a, *at_a, m.id, MessageStatus::Delivered));
        assert_eq!(bodies_from(o, *a_at), ["ประชุมย้ายไปห้อง 3"]);
        assert_eq!(bodies_from(&a, *at_a), ["ประชุมย้ายไปห้อง 3"]);
    }
    // Repeats are sent once; too many recipients and too long are refused.
    let twice = a.m.send_text_to_many(&[ids[0], ids[0]], "ครั้งเดียว").unwrap();
    assert_eq!(twice.len(), 1);
    let many: Vec<_> = (0..=MAX_RECIPIENTS as u64).map(ContactId).collect();
    assert!(matches!(
        a.m.send_text_to_many(&many, "x"),
        Err(SendError::TooManyRecipients)
    ));
    let long = "ก".repeat(MAX_BODY_BYTES);
    assert!(matches!(
        a.m.send_text_to_many(&ids, &long),
        Err(SendError::TooLong)
    ));
}

#[test]
fn a_full_queue_for_one_person_does_not_stop_the_others() {
    let (a, others) = crowd(3);
    let (full, full_at_a, _) = &others[0];
    a.dir.remove(&full.key);
    a.m.presence_changed(&full.key);
    for i in 0..MAX_QUEUED {
        a.m.send_text(*full_at_a, &format!("{i}")).unwrap();
    }
    let ids: Vec<_> = others.iter().map(|(_, at_a, _)| *at_a).collect();
    let res = a.m.send_text_to_many(&ids, "ทุกคน").unwrap();
    assert!(matches!(res[0], (id, Err(SendError::QueueFull)) if id == *full_at_a));
    for ((o, at_a, a_at), (_, r)) in others.iter().zip(&res).skip(1) {
        let m = r.as_ref().unwrap();
        assert!(until_status(&a, *at_a, m.id, MessageStatus::Delivered));
        assert_eq!(bodies_from(o, *a_at), ["ทุกคน"]);
    }
}

#[test]
fn twenty_people_get_one_message_each_within_ten_seconds() {
    let (a, others) = crowd(20);
    let ids: Vec<_> = others.iter().map(|(_, at_a, _)| *at_a).collect();
    let start = Instant::now();
    let res = a.m.send_text_to_many(&ids, "ถึงทุกคน").unwrap();
    for ((_, at_a, _), (_, r)) in others.iter().zip(&res) {
        let m = r.as_ref().unwrap();
        assert!(until_status(&a, *at_a, m.id, MessageStatus::Delivered));
    }
    assert!(start.elapsed() < SEC * 10, "took {:?}", start.elapsed());
    for (o, _, a_at) in &others {
        assert_eq!(bodies_from(o, *a_at), ["ถึงทุกคน"], "exactly once");
    }
}

// ----- away auto-reply -----------------------------------------------------

/// Messages from `who` that reached `n`, as (body, auto), oldest first.
fn incoming(n: &Node, who: ContactId) -> Vec<(String, bool)> {
    n.m.conversation(who)
        .unwrap()
        .into_iter()
        .filter(|m| m.direction == Direction::Incoming)
        .map(|m| (m.body, m.auto))
        .collect()
}

fn auto_replied(e: &UiEvent) -> bool {
    matches!(e, UiEvent::AutoReplied(_))
}

#[test]
fn away_answers_each_person_once() {
    let (a, b, b_at_a, a_at_b) = pair();
    b.m.set_auto_reply(Some("ประชุมอยู่ครับ".into()));

    a.m.send_text(b_at_a, "หนึ่ง").unwrap();
    let Some(UiEvent::AutoReplied(r)) = b.wait(SEC, auto_replied) else {
        panic!("no auto-reply")
    };
    assert_eq!(
        (r.contact, r.body.as_str(), r.auto),
        (a_at_b, "ประชุมอยู่ครับ", true)
    );
    assert_eq!(r.direction, Direction::Outgoing);

    // It reaches a marked as an auto-reply, as a message a can see.
    let Some(UiEvent::Message(got)) = a.wait(SEC, |e| matches!(e, UiEvent::Message(_))) else {
        panic!("auto-reply did not arrive")
    };
    assert!(got.auto);
    assert_eq!(got.body, "ประชุมอยู่ครับ");

    // A second message gets no second answer.
    a.m.send_text(b_at_a, "สอง").unwrap();
    assert!(b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).is_some());
    assert!(b.wait(SEC / 2, auto_replied).is_none());
    assert_eq!(incoming(&a, b_at_a), [("ประชุมอยู่ครับ".to_owned(), true)]);
    // b's side keeps the answer, marked, in the chat with a.
    let mine: Vec<_> =
        b.m.conversation(a_at_b)
            .unwrap()
            .into_iter()
            .filter(|m| m.direction == Direction::Outgoing)
            .map(|m| m.auto)
            .collect();
    assert_eq!(mine, [true]);
}

#[test]
fn going_away_again_answers_again_and_coming_back_stops() {
    let (a, b, b_at_a, _) = pair();
    b.m.set_auto_reply(Some("ไม่อยู่".into()));
    a.m.send_text(b_at_a, "หนึ่ง").unwrap();
    assert!(b.wait(SEC, auto_replied).is_some());

    // A new spell away: a is answered again.
    b.m.set_auto_reply(Some("พักเที่ยง".into()));
    a.m.send_text(b_at_a, "สอง").unwrap();
    let Some(UiEvent::AutoReplied(r)) = b.wait(SEC, auto_replied) else {
        panic!("not answered again")
    };
    assert_eq!(r.body, "พักเที่ยง");

    // Back: no more answers.
    b.m.set_auto_reply(None);
    a.m.send_text(b_at_a, "สาม").unwrap();
    assert!(b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).is_some());
    assert!(b.wait(SEC / 2, auto_replied).is_none());

    // Blank text is the same as off.
    b.m.set_auto_reply(Some("   ".into()));
    a.m.send_text(b_at_a, "สี่").unwrap();
    assert!(b.wait(SEC, |e| matches!(e, UiEvent::Message(_))).is_some());
    assert!(b.wait(SEC / 2, auto_replied).is_none());
}

#[test]
fn two_people_away_do_not_answer_each_other() {
    let (a, b, b_at_a, a_at_b) = pair();
    a.m.set_auto_reply(Some("a ไม่อยู่".into()));
    b.m.set_auto_reply(Some("b ไม่อยู่".into()));

    a.m.send_text(b_at_a, "ฝากไว้ก่อนออก").unwrap();
    assert!(b.wait(SEC, auto_replied).is_some());
    // a gets b's answer, and does not answer it.
    assert!(
        a.wait(SEC, |e| matches!(e, UiEvent::Message(m) if m.auto))
            .is_some()
    );
    assert!(a.wait(SEC / 2, auto_replied).is_none());
    assert!(incoming(&b, a_at_b).iter().all(|(_, auto)| !auto));
}

#[test]
fn a_secret_is_answered_too() {
    let (a, b, b_at_a, _) = pair();
    b.m.set_auto_reply(Some("ไม่อยู่".into()));
    a.m.send_secret(b_at_a, "ความลับ").unwrap();
    let Some(UiEvent::AutoReplied(r)) = b.wait(SEC, auto_replied) else {
        panic!("secret not answered")
    };
    // The answer is an ordinary message, never a secret.
    assert!(r.auto);
    assert!(
        a.wait(SEC, |e| matches!(e, UiEvent::Message(m) if m.auto))
            .is_some()
    );
}

// ----- replies -------------------------------------------------------------

fn next_message(n: &Node) -> StoredMessage {
    match n.wait(SEC * 5, |e| matches!(e, UiEvent::Message(_))) {
        Some(UiEvent::Message(m)) => m,
        _ => panic!("no message arrived"),
    }
}

fn quote(m: &StoredMessage) -> (MessageId, bool, &str) {
    let q = m.reply.as_ref().expect("not a reply");
    (q.id, q.mine, q.text.as_str())
}

#[test]
fn a_reply_quotes_their_message_or_ours_on_both_sides() {
    let (a, b, b_at_a, a_at_b) = pair();
    let question = b.m.send_text(a_at_b, "ส่งไฟล์รายงานให้หน่อยค่ะ").unwrap();
    let got = next_message(&a);
    assert_eq!(got.id, question.id);

    // a answers b's message: on a it quotes b (not mine), on b it quotes b's own.
    let answer = a.m.send_reply(b_at_a, "ส่งแล้วครับ", question.id).unwrap();
    assert_eq!(quote(&answer), (question.id, false, "ส่งไฟล์รายงานให้หน่อยค่ะ"));
    let at_b = next_message(&b);
    assert_eq!(at_b.body, "ส่งแล้วครับ");
    assert_eq!(quote(&at_b), (question.id, true, "ส่งไฟล์รายงานให้หน่อยค่ะ"));
    // Kept that way on both sides.
    assert_eq!(
        a.m.conversation(b_at_a).unwrap().last().unwrap().reply,
        answer.reply
    );
    assert_eq!(
        b.m.conversation(a_at_b).unwrap().last().unwrap().reply,
        at_b.reply
    );

    // a quotes its own message: mine on a, theirs on b.
    let own = a.m.send_reply(b_at_a, "แก้นิดนึง", answer.id).unwrap();
    assert_eq!(quote(&own), (answer.id, true, "ส่งแล้วครับ"));
    assert_eq!(quote(&next_message(&b)), (answer.id, false, "ส่งแล้วครับ"));
}

#[test]
fn a_reply_quotes_only_its_own_conversation_and_cuts_long_text() {
    let (a, b, b_at_a, a_at_b) = pair();
    let c = node("c");
    let c_at_a = a.sees(&c, "Kamon");
    c.sees(&a, "Somchai");
    let elsewhere = a.m.send_text(c_at_a, "เรื่องลับกับกมล").unwrap();
    assert!(matches!(
        a.m.send_reply(b_at_a, "ตอบ", elsewhere.id),
        Err(SendError::UnknownMessage)
    ));
    assert!(matches!(
        a.m.send_reply(b_at_a, "ตอบ", MessageId([9; 16])),
        Err(SendError::UnknownMessage)
    ));

    let long = "ก".repeat(1000);
    let original = b.m.send_text(a_at_b, &long).unwrap();
    next_message(&a);
    let r = a.m.send_reply(b_at_a, "ยาวไป", original.id).unwrap();
    let expected = format!("{}…", "ก".repeat(MAX_QUOTE_CHARS));
    assert_eq!(quote(&r).2, expected);
    assert_eq!(quote(&next_message(&b)).2, expected);
}

#[test]
fn a_reply_queued_while_they_are_offline_arrives_with_its_quote() {
    let (a, b, b_at_a, a_at_b) = pair();
    let question = b.m.send_text(a_at_b, "พรุ่งนี้ว่างไหม").unwrap();
    next_message(&a);
    go_offline(&a, &b);
    let r = a.m.send_reply(b_at_a, "ว่างครับ", question.id).unwrap();
    assert_eq!(a.m.pending(b_at_a), 1);
    come_back(&a, &b);
    assert!(until_status(&a, b_at_a, r.id, MessageStatus::Delivered));
    let at_b = b.m.conversation(a_at_b).unwrap();
    let got = at_b.iter().find(|m| m.id == r.id).unwrap();
    assert_eq!(quote(got), (question.id, true, "พรุ่งนี้ว่างไหม"));
}

// ----- reactions -----------------------------------------------------------

/// The next reaction event at `n`: (message, mine, emoji).
fn next_reaction(n: &Node) -> (MessageId, bool, Option<String>) {
    match n.wait(SEC * 5, |e| matches!(e, UiEvent::Reaction { .. })) {
        Some(UiEvent::Reaction {
            id, mine, emoji, ..
        }) => (id, mine, emoji),
        _ => panic!("no reaction arrived"),
    }
}

fn shown(n: &Node, contact: ContactId, id: MessageId) -> (Option<String>, Option<String>) {
    let r =
        n.m.reactions(contact)
            .unwrap()
            .remove(&id)
            .unwrap_or_default();
    (r.mine, r.theirs)
}

fn s(e: &str) -> Option<String> {
    Some(e.into())
}

/// A node whose app is from before `cap`.
fn node_without(name: &str, cap: Capabilities) -> Node {
    let n = node(name);
    *lock(&n.m.inner.caps) = Capabilities(Capabilities::ALL.0 & !cap.0);
    n
}

/// A node whose app is from before reactions.
fn old_node(name: &str) -> Node {
    node_without(name, Capabilities::REACTIONS)
}

#[test]
fn reactions_show_on_both_sides_change_and_can_be_taken_back() {
    let (a, b, b_at_a, a_at_b) = pair();
    let m = b.m.send_text(a_at_b, "ประชุมบ่ายสามนะคะ").unwrap();
    next_message(&a);

    // a reacts to b's message; b sees it, and nothing is notified as a message.
    assert_eq!(a.m.react(m.id, Some("👍")).unwrap(), b_at_a);
    assert_eq!(next_reaction(&a), (m.id, true, s("👍")));
    assert_eq!(next_reaction(&b), (m.id, false, s("👍")));
    assert_eq!(shown(&b, a_at_b, m.id), (None, s("👍")));

    // A new pick replaces the old one.
    a.m.react(m.id, Some("❤️")).unwrap();
    assert_eq!(next_reaction(&a), (m.id, true, s("❤️")));
    assert_eq!(next_reaction(&b), (m.id, false, s("❤️")));

    // b reacts to its own message too: one each, side by side.
    b.m.react(m.id, Some("😂")).unwrap();
    assert_eq!(next_reaction(&b), (m.id, true, s("😂")));
    assert_eq!(next_reaction(&a), (m.id, false, s("😂")));
    assert_eq!(shown(&a, b_at_a, m.id), (s("❤️"), s("😂")));
    assert_eq!(shown(&b, a_at_b, m.id), (s("😂"), s("❤️")));

    // Taken back.
    a.m.react(m.id, None).unwrap();
    assert_eq!(next_reaction(&b), (m.id, false, None));
    assert_eq!(shown(&b, a_at_b, m.id), (s("😂"), None));
    assert_eq!(shown(&a, b_at_a, m.id), (None, s("😂")));
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none(),
        "a reaction is not a message"
    );
    // Kept when the app opens again.
    assert_eq!(b.m.conversation(a_at_b).unwrap().len(), 1);
}

#[test]
fn reactions_outside_the_set_or_the_chat_are_refused_and_ignored() {
    let (a, b, b_at_a, a_at_b) = pair();
    let c = node("c");
    let c_at_b = b.sees(&c, "Kamon");
    let mine = a.m.send_text(b_at_a, "สวัสดีครับ").unwrap();
    next_message(&b);
    let elsewhere = b.m.send_text(c_at_b, "เรื่องของกมล").unwrap();

    assert!(matches!(
        a.m.react(mine.id, Some("🤖")),
        Err(SendError::BadReaction)
    ));
    assert!(matches!(
        a.m.react(MessageId([9; 16]), Some("👍")),
        Err(SendError::UnknownMessage)
    ));

    // A peer that sends them anyway: a foreign emoji, another chat's message.
    let to_b = a.m.contact(b_at_a).unwrap();
    for w in [
        Wire::React {
            id: mine.id.0,
            emoji: "🤖".into(),
        },
        Wire::React {
            id: elsewhere.id.0,
            emoji: "👍".into(),
        },
        Wire::React {
            id: mine.id.0,
            emoji: "🙏".into(),
        },
    ] {
        a.m.inner.deliver(&to_b, &w, None).unwrap();
    }
    assert_eq!(next_reaction(&b), (mine.id, false, s("🙏")));
    assert_eq!(shown(&b, a_at_b, mine.id), (None, s("🙏")));
    assert!(b.m.reactions(c_at_b).unwrap().is_empty());
}

#[test]
fn reactions_made_offline_send_only_the_latest_state() {
    let (a, b, b_at_a, a_at_b) = pair();
    let m = b.m.send_text(a_at_b, "ส่งงานแล้วนะ").unwrap();
    next_message(&a);
    go_offline(&a, &b);
    for e in [Some("👍"), Some("❤️"), None, Some("😮")] {
        a.m.react(m.id, e).unwrap();
    }
    // Shown at once on our side.
    assert_eq!(shown(&a, b_at_a, m.id), (s("😮"), None));
    b.drain();
    come_back(&a, &b);
    assert_eq!(next_reaction(&b), (m.id, false, s("😮")));
    assert!(
        b.wait(SEC, |e| matches!(e, UiEvent::Reaction { .. }))
            .is_none(),
        "only the latest state is sent"
    );
    assert_eq!(
        lock(&a.m.inner.db).pending_reaction_count(b_at_a).unwrap(),
        0
    );
}

#[test]
fn an_older_app_online_is_refused_and_one_offline_drops_the_reaction() {
    let (a, b) = (node("a"), old_node("b"));
    let b_at_a = a.sees(&b, "Somying");
    let a_at_b = b.sees(&a, "Somchai");
    a.drain();
    let m = b.m.send_text(a_at_b, "เครื่องผมยังรุ่นเก่า").unwrap();
    next_message(&a);

    // Online with an old app: refused, nothing kept.
    assert!(matches!(
        a.m.react(m.id, Some("👍")),
        Err(SendError::ReactionsUnsupported)
    ));
    assert!(a.m.reactions(b_at_a).unwrap().is_empty());

    // Made while they were away: dropped when they come back old, and the
    // chat is told.
    go_offline(&a, &b);
    a.m.inner.drop_session(&b.key);
    a.m.react(m.id, Some("❤️")).unwrap();
    assert_eq!(next_reaction(&a), (m.id, true, s("❤️")));
    come_back(&a, &b);
    assert_eq!(next_reaction(&a), (m.id, true, None));
    assert!(a.m.reactions(b_at_a).unwrap().is_empty());
    assert_eq!(
        lock(&a.m.inner.db).pending_reaction_count(b_at_a).unwrap(),
        0
    );
}

// ----- typing --------------------------------------------------------------

fn typing_event(n: &Node, within: Duration) -> Option<(ContactId, bool)> {
    match n.wait(within, |e| matches!(e, UiEvent::Typing { .. })) {
        Some(UiEvent::Typing { contact, typing }) => Some((contact, typing)),
        _ => None,
    }
}

/// `a` and `b` with a channel open between them (b wrote to a).
fn talking() -> (Node, Node, ContactId, ContactId) {
    let (a, b, b_at_a, a_at_b) = pair();
    b.m.send_text(a_at_b, "สวัสดีครับ").unwrap();
    next_message(&a);
    b.drain();
    (a, b, b_at_a, a_at_b)
}

#[test]
fn typing_reaches_the_other_side_live_and_is_never_kept() {
    let (a, b, b_at_a, a_at_b) = talking();
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC * 2), Some((a_at_b, true)));
    // Repeated too soon: not sent again.
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC / 2), None);
    a.m.set_typing(b_at_a, false);
    assert_eq!(typing_event(&b, SEC * 2), Some((a_at_b, false)));
    // After a stop, typing again goes at once.
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC * 2), Some((a_at_b, true)));

    // Nothing stored or queued on either side.
    assert_eq!(a.m.conversation(b_at_a).unwrap().len(), 1);
    assert_eq!(b.m.conversation(a_at_b).unwrap().len(), 1);
    assert_eq!(a.m.pending(b_at_a), 0);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none(),
        "typing is not a message"
    );
}

#[test]
fn typing_is_not_dialled_for() {
    let (a, b, b_at_a, _) = pair();
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC), None);
    assert!(lock(&a.m.inner.sessions).is_empty(), "no channel opened");
}

#[test]
fn typing_stays_quiet_when_switched_off_or_hidden_from_the_unverified() {
    let (a, b, b_at_a, a_at_b) = talking();
    a.m.set_share_typing(false);
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC), None);

    // Still shows theirs.
    b.m.set_typing(a_at_b, true);
    assert_eq!(typing_event(&a, SEC * 2), Some((b_at_a, true)));

    a.m.set_share_typing(true);
    a.m.set_hidden(true);
    a.m.set_typing(b_at_a, false);
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC), None, "hidden: b is not verified");
    a.m.mark_verified(b_at_a).unwrap();
    a.m.set_typing(b_at_a, false);
    assert_eq!(typing_event(&b, SEC * 2), Some((a_at_b, false)));
}

#[test]
fn an_older_app_gets_no_typing() {
    let (a, b) = (node("a"), node_without("b", Capabilities::TYPING));
    let b_at_a = a.sees(&b, "Somying");
    let a_at_b = b.sees(&a, "Somchai");
    b.m.send_text(a_at_b, "รุ่นเก่าครับ").unwrap();
    next_message(&a);
    b.drain();
    a.m.set_typing(b_at_a, true);
    assert_eq!(typing_event(&b, SEC), None);
    // The channel is still fine.
    a.m.send_text(b_at_a, "ได้ครับ").unwrap();
    next_message(&b);
}

// ----- edits and unsends ---------------------------------------------------

fn next_change(n: &Node) -> StoredMessage {
    match n.wait(SEC * 5, |e| matches!(e, UiEvent::MessageChanged(_))) {
        Some(UiEvent::MessageChanged(m)) => m,
        _ => panic!("no change arrived"),
    }
}

/// a wrote `body` to b, and b has it.
fn sent_to_b(body: &str) -> (Node, Node, ContactId, ContactId, StoredMessage) {
    let (a, b, b_at_a, a_at_b) = pair();
    let m = a.m.send_text(b_at_a, body).unwrap();
    next_message(&b);
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    a.drain();
    (a, b, b_at_a, a_at_b, m)
}

#[test]
fn an_edit_and_an_unsend_show_on_both_sides_without_a_new_message() {
    let (a, b, b_at_a, a_at_b, m) = sent_to_b("ประชุม 14.00");
    let edited = a.m.edit_message(m.id, "ประชุม 15.00").unwrap();
    assert_eq!(edited.body, "ประชุม 15.00");
    assert!(edited.edit.edited_at.is_some());
    assert_eq!(next_change(&a).id, m.id);
    let at_b = next_change(&b);
    assert_eq!((at_b.id, at_b.body.as_str()), (m.id, "ประชุม 15.00"));
    assert_eq!(at_b.edit.edited_at, edited.edit.edited_at);
    assert!(until(|| lock(&a.m.inner.db)
        .pending_change_count(b_at_a)
        .unwrap()
        == 0));
    assert_eq!(
        a.m.conversation(b_at_a).unwrap()[0].edit.change,
        crate::db::Change::None
    );

    a.m.unsend_message(m.id).unwrap();
    let gone = next_change(&b);
    assert!(gone.edit.unsent);
    assert_eq!(gone.body, "");
    let kept = &b.m.conversation(a_at_b).unwrap()[0];
    assert!(kept.edit.unsent);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::Message(_)))
            .is_none(),
        "a change is not a new message"
    );
    // Unsent is final.
    assert!(matches!(
        a.m.edit_message(m.id, "กลับมา"),
        Err(SendError::NotEditable)
    ));
}

/// Poll `f` for up to 5 s.
fn until(f: impl Fn() -> bool) -> bool {
    let end = Instant::now() + SEC * 5;
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn a_message_not_sent_yet_is_edited_here_only() {
    let (a, b, b_at_a, _) = pair();
    go_offline(&a, &b);
    let m = a.m.send_text(b_at_a, "พรุ่งนี้ 9 โมง").unwrap();
    let e = a.m.edit_message(m.id, "พรุ่งนี้ 10 โมง").unwrap();
    assert_eq!(e.body, "พรุ่งนี้ 10 โมง");
    assert_eq!(e.edit.edited_at, None, "no 'edited' mark");
    assert!(matches!(
        a.m.unsend_message(m.id),
        Err(SendError::NotEditable)
    ));
    come_back(&a, &b);
    assert_eq!(next_message(&b).body, "พรุ่งนี้ 10 โมง");
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::MessageChanged(_)))
            .is_none()
    );
}

#[test]
fn only_our_own_recent_messages_can_be_changed() {
    let (a, b, b_at_a, a_at_b, m) = sent_to_b("ส่งแล้ว");
    let theirs = b.m.send_text(a_at_b, "ของบี").unwrap();
    next_message(&a);
    assert!(matches!(
        a.m.edit_message(theirs.id, "แก้ของคนอื่น"),
        Err(SendError::NotEditable)
    ));
    assert!(matches!(
        a.m.edit_message(m.id, "  "),
        Err(SendError::EmptyEdit)
    ));
    assert!(matches!(
        a.m.edit_message(MessageId([9; 16]), "x"),
        Err(SendError::UnknownMessage)
    ));
    lock(&a.m.inner.db)
        .set_created_at(m.id, now_ms() - EDIT_WINDOW_MS - 1000)
        .unwrap();
    assert!(matches!(
        a.m.edit_message(m.id, "สาย"),
        Err(SendError::TooLate)
    ));
    assert!(matches!(a.m.unsend_message(m.id), Err(SendError::TooLate)));
    assert_eq!(a.m.conversation(b_at_a).unwrap()[0].body, "ส่งแล้ว");
}

#[test]
fn changes_that_are_forged_late_or_stale_are_ignored() {
    let (a, b, b_at_a, a_at_b, m) = sent_to_b("ต้นฉบับ");
    let c = node("c");
    let c_at_b = b.sees(&c, "Kamon");
    let elsewhere = b.m.send_text(c_at_b, "ของกมล").unwrap();
    let mine_at_b = b.m.send_text(a_at_b, "ของบีเอง").unwrap();
    next_message(&a);
    let to_b = a.m.contact(b_at_a).unwrap();
    let now = now_ms();
    for w in [
        // b's own message, and a message of b's chat with c.
        Wire::Edit {
            id: mine_at_b.id.0,
            body: "ปลอม".into(),
            at: now,
        },
        Wire::Unsend {
            id: elsewhere.id.0,
            at: now,
        },
        // Made after the window.
        Wire::Edit {
            id: m.id.0,
            body: "สายไป".into(),
            at: m.created_at + EDIT_WINDOW_MS + EDIT_LEEWAY_MS + 1,
        },
        // Before the message was written.
        Wire::Unsend {
            id: m.id.0,
            at: m.created_at - 1,
        },
        Wire::Edit {
            id: m.id.0,
            body: "ใหม่".into(),
            at: m.created_at + 2000,
        },
        // Older than the one applied.
        Wire::Edit {
            id: m.id.0,
            body: "เก่ากว่า".into(),
            at: m.created_at + 1000,
        },
    ] {
        a.m.inner.deliver(&to_b, &w, None).unwrap();
    }
    assert_eq!(next_change(&b).body, "ใหม่");
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::MessageChanged(_)))
            .is_none()
    );
    let at_b = b.m.conversation(a_at_b).unwrap();
    assert_eq!(at_b.iter().find(|x| x.id == m.id).unwrap().body, "ใหม่");
    assert_eq!(
        at_b.iter().find(|x| x.id == mine_at_b.id).unwrap().body,
        "ของบีเอง"
    );
    assert!(!b.m.conversation(c_at_b).unwrap()[0].edit.unsent);
}

#[test]
fn changes_made_offline_send_only_the_latest_state() {
    let (a, b, b_at_a, _, m) = sent_to_b("ร่างแรก");
    go_offline(&a, &b);
    a.m.inner.drop_session(&b.key);
    a.m.edit_message(m.id, "ร่างสอง").unwrap();
    a.m.edit_message(m.id, "ร่างสาม").unwrap();
    a.m.unsend_message(m.id).unwrap();
    assert_eq!(
        a.m.conversation(b_at_a).unwrap()[0].edit.change,
        crate::db::Change::Pending
    );
    b.drain();
    come_back(&a, &b);
    let got = next_change(&b);
    assert!(got.edit.unsent, "only the unsend arrives");
    assert!(
        b.wait(SEC, |e| matches!(e, UiEvent::MessageChanged(_)))
            .is_none()
    );
    assert!(until(|| lock(&a.m.inner.db)
        .pending_change_count(b_at_a)
        .unwrap()
        == 0));
}

#[test]
fn an_older_app_online_is_refused_and_one_offline_marks_the_change() {
    let (a, b) = (node("a"), node_without("b", Capabilities::EDITS));
    let b_at_a = a.sees(&b, "Somying");
    b.sees(&a, "Somchai");
    let m = a.m.send_text(b_at_a, "ข้อความแรก").unwrap();
    next_message(&b);
    assert!(until_status(&a, b_at_a, m.id, MessageStatus::Delivered));
    assert!(matches!(
        a.m.edit_message(m.id, "แก้"),
        Err(SendError::EditsUnsupported)
    ));
    assert_eq!(a.m.conversation(b_at_a).unwrap()[0].body, "ข้อความแรก");

    go_offline(&a, &b);
    a.m.inner.drop_session(&b.key);
    a.m.unsend_message(m.id).unwrap();
    a.drain();
    come_back(&a, &b);
    let refused = next_change(&a);
    assert_eq!(refused.edit.change, crate::db::Change::Refused);
    assert!(refused.edit.unsent, "kept on our side");
    assert!(
        !b.m.conversation(b.m.contacts()[0].id).unwrap()[0]
            .edit
            .unsent
    );
}
