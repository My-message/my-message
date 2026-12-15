//! File transfers between two messengers on loopback.

use super::files::Hook;
use super::tests::{Node, SEC, pair};
use super::*;
use crate::transfer::incoming::STAGING_DIR;
use crate::transfer::manifest::hash_file;
use crate::transfer::{FailReason, ManifestEntry, RejectReason, TransferId, TransferStatus};

const MIB: usize = 1 << 20;

/// Deterministic, non-repeating-looking bytes.
fn data(len: usize, seed: u8) -> Vec<u8> {
    let mut x = 0x9e37_79b9_u32 ^ u32::from(seed);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

impl Node {
    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.tmp.join("out").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn inbox(&self) -> PathBuf {
        self.tmp.join("inbox")
    }

    fn offered(&self) -> TransferInfo {
        match self.wait(SEC * 3, |e| matches!(e, UiEvent::TransferOffered(_))) {
            Some(UiEvent::TransferOffered(t)) => t,
            _ => panic!("no offer arrived"),
        }
    }

    fn status(&self, id: TransferId, within: Duration, want: TransferStatus) -> bool {
        self.wait(
            within,
            |e| matches!(e, UiEvent::Transfer { id: i, status, .. } if *i == id && *status == want),
        )
        .is_some()
    }

    fn received(&self, within: Duration) -> Vec<PathBuf> {
        match self.wait(within, |e| matches!(e, UiEvent::TransferReceived { .. })) {
            Some(UiEvent::TransferReceived { paths, .. }) => paths,
            _ => panic!("transfer not received"),
        }
    }
}

fn nothing_written(dir: &Path) -> bool {
    !dir.exists() || std::fs::read_dir(dir).unwrap().next().is_none()
}

#[test]
fn an_offer_waits_for_consent_and_writes_nothing() {
    let (a, b, b_at_a, a_at_b) = pair();
    let f = a.file("รายงาน.pdf", &data(300_000, 1));
    let id = a.m.send_files(b_at_a, &[f]).unwrap();

    let offer = b.offered();
    assert_eq!(offer.id, id);
    assert_eq!(offer.contact, a_at_b);
    assert_eq!(offer.name, "รายงาน.pdf");
    assert_eq!((offer.files, offer.total), (1, 300_000));
    assert_eq!(offer.status, TransferStatus::Offered);
    std::thread::sleep(SEC / 2);
    assert!(nothing_written(&b.inbox()));

    // Declining: the sender is told, and still nothing is written.
    b.m.reject_transfer(id).unwrap();
    assert!(a.status(
        id,
        SEC * 2,
        TransferStatus::Rejected(RejectReason::Declined)
    ));
    assert!(nothing_written(&b.inbox()));
    assert_eq!(a.m.transfer(id).unwrap().done, 0);
}

#[test]
fn an_accepted_file_arrives_with_a_matching_hash() {
    let (a, b, b_at_a, _) = pair();
    let bytes = data(5 * MIB + 123, 2);
    let f = a.file("data.bin", &bytes);
    let id = a.m.send_files(b_at_a, std::slice::from_ref(&f)).unwrap();
    b.offered();
    b.m.accept_transfer(id, &b.inbox()).unwrap();

    let paths = b.received(SEC * 10);
    assert_eq!(paths, [b.inbox().join("data.bin")]);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), bytes);
    assert!(a.status(id, SEC * 2, TransferStatus::Done));
    assert!(!b.inbox().join(STAGING_DIR).exists(), "no leftovers");

    // Both sides keep it in the history.
    let h = b.m.transfer_history().unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].status, TransferStatus::Done.code());
    assert_eq!(h[0].size, bytes.len() as u64);
    let sent = &a.m.transfer_history().unwrap()[0];
    assert_eq!(sent.status, TransferStatus::Done.code());
    // Each side knows where its copy is: the source, and what arrived.
    assert_eq!(
        sent.local_path.as_deref(),
        Some(f.display().to_string().as_str())
    );
    assert_eq!(
        h[0].local_path.as_deref(),
        Some(paths[0].display().to_string().as_str())
    );
}

#[test]
fn a_folder_arrives_with_its_structure() {
    let (a, b, b_at_a, _) = pair();
    // 214 files in nested folders, including an empty one.
    let mut expected = Vec::new();
    for i in 0..214 {
        let rel = format!("โปรเจกต์/{}/{}/file-{i}.txt", i % 7, i % 3);
        let bytes = if i == 0 {
            Vec::new()
        } else {
            data(i * 37, i as u8)
        };
        a.file(&rel, &bytes);
        expected.push((rel, bytes));
    }
    let id =
        a.m.send_files(b_at_a, &[a.tmp.join("out").join("โปรเจกต์")])
            .unwrap();
    let offer = b.offered();
    assert_eq!(offer.files, 214);
    b.m.accept_transfer(id, &b.inbox()).unwrap();

    assert_eq!(b.received(SEC * 10), [b.inbox().join("โปรเจกต์")]);
    for (rel, bytes) in expected {
        assert_eq!(std::fs::read(b.inbox().join(&rel)).unwrap(), bytes, "{rel}");
    }
}

#[test]
fn existing_files_are_not_overwritten() {
    let (a, b, b_at_a, _) = pair();
    std::fs::create_dir_all(b.inbox()).unwrap();
    std::fs::write(b.inbox().join("a.txt"), b"mine").unwrap();
    let id =
        a.m.send_files(b_at_a, &[a.file("a.txt", b"theirs")])
            .unwrap();
    b.offered();
    b.m.accept_transfer(id, &b.inbox()).unwrap();
    assert_eq!(b.received(SEC * 5), [b.inbox().join("a (1).txt")]);
    assert_eq!(std::fs::read(b.inbox().join("a.txt")).unwrap(), b"mine");
}

#[test]
fn a_flood_of_offers_shows_at_most_five() {
    let (a, b, b_at_a, _) = pair();
    let f = a.file("x.txt", b"x");
    let ids: Vec<TransferId> = (0..50)
        .map(|_| a.m.send_files(b_at_a, std::slice::from_ref(&f)).unwrap())
        .collect();

    let mut shown = 0;
    while b
        .wait(SEC, |e| matches!(e, UiEvent::TransferOffered(_)))
        .is_some()
    {
        shown += 1;
    }
    assert_eq!(shown, 5);
    let busy = TransferStatus::Rejected(RejectReason::Busy);
    let end = Instant::now() + SEC * 3;
    while Instant::now() < end
        && ids
            .iter()
            .filter(|id| a.m.transfer(**id).unwrap().status == busy)
            .count()
            < 45
    {
        std::thread::sleep(POLL);
    }
    let refused = ids
        .iter()
        .filter(|id| a.m.transfer(**id).unwrap().status == busy)
        .count();
    assert_eq!(refused, 45);
    assert!(nothing_written(&b.inbox()));

    // Answering one frees a place.
    let waiting: Vec<_> =
        b.m.transfers()
            .into_iter()
            .filter(|t| t.status == TransferStatus::Offered)
            .collect();
    assert_eq!(waiting.len(), 5);
    b.m.reject_transfer(waiting[0].id).unwrap();
    a.m.send_files(b_at_a, &[f]).unwrap();
    b.offered();
}

#[test]
fn dangerous_names_are_refused_before_anything_is_written() {
    let (a, b, b_at_a, a_at_b) = pair();
    let c = a.m.contact(b_at_a).unwrap();
    for bad in [
        "../../startup/evil.exe",
        "/etc/cron.d/evil",
        "C:\\Windows\\evil.dll",
        "C:/Windows/evil.dll",
        "ok/../../evil",
        "CON",
        "folder/nul.txt",
        "evil.exe:stream",
        "trailing. ",
    ] {
        let id = TransferId::random();
        let offer = Wire::FileOffer {
            id: id.0,
            entries: vec![ManifestEntry {
                path: bad.into(),
                size: 1,
                hash: [0; 32],
            }],
        };
        a.m.inner.deliver(&c, &offer, None).unwrap();
        let e = b.wait(SEC * 2, |e| {
            matches!(e, UiEvent::TransferRefusedName { .. })
        });
        assert_eq!(
            e,
            Some(UiEvent::TransferRefusedName {
                contact: a_at_b,
                path: bad.into()
            }),
            "{bad}"
        );
    }
    assert!(b.m.transfers().is_empty());
    assert!(nothing_written(&b.inbox()));
    assert!(!b.tmp.join("startup").exists());
}

#[test]
fn a_hash_mismatch_fails_and_leaves_nothing() {
    let (a, b, b_at_a, _) = pair();
    let f = a.file("doc.txt", &data(2 * MIB, 3));
    let id = a.m.send_files(b_at_a, std::slice::from_ref(&f)).unwrap();
    b.offered();
    // The file changes (same size) after it was offered.
    std::fs::write(&f, data(2 * MIB, 4)).unwrap();
    b.m.accept_transfer(id, &b.inbox()).unwrap();

    let failed = TransferStatus::Failed(FailReason::HashMismatch);
    assert!(b.status(id, SEC * 5, failed));
    assert!(a.status(id, SEC * 5, failed));
    assert!(!b.inbox().join("doc.txt").exists());
    assert!(!b.inbox().join(STAGING_DIR).exists());
}

#[test]
fn a_dropped_connection_resumes_where_it_stopped() {
    let (a, b, b_at_a, _) = pair();
    let size = 64 * MIB + 17;
    let bytes = data(size, 5);
    let f = a.file("big.bin", &bytes);
    let id = a.m.send_files(b_at_a, &[f]).unwrap();
    b.offered();
    *lock(&b.m.inner.hook) = Some(Hook::Cut(size as u64 * 3 / 10));
    b.m.accept_transfer(id, &b.inbox()).unwrap();

    let Some(UiEvent::TransferResumed { from, .. }) =
        a.wait(SEC * 20, |e| matches!(e, UiEvent::TransferResumed { .. }))
    else {
        panic!("did not resume")
    };
    // It continued from about 30%, at a whole chunk, not from zero.
    assert!(from >= (size as u64 * 3 / 10) - MIB as u64, "{from}");
    assert_eq!(from % MIB as u64, 0);
    let paths = b.received(SEC * 30);
    assert_eq!(
        hash_file(&paths[0]).unwrap(),
        *blake3::hash(&bytes).as_bytes()
    );
    assert!(a.status(id, SEC * 2, TransferStatus::Done));
}

#[test]
fn pause_stops_the_data_and_resume_continues() {
    let (a, b, b_at_a, _) = pair();
    let size = 32 * MIB;
    let bytes = data(size, 6);
    let id = a.m.send_files(b_at_a, &[a.file("p.bin", &bytes)]).unwrap();
    b.offered();
    *lock(&b.m.inner.hook) = Some(Hook::Pause(size as u64 / 4));
    b.m.accept_transfer(id, &b.inbox()).unwrap();

    assert!(b.status(id, SEC * 10, TransferStatus::Paused));
    assert!(a.status(id, SEC * 3, TransferStatus::Paused));
    std::thread::sleep(SEC / 2);
    let held = b.m.transfer(id).unwrap().done;
    std::thread::sleep(SEC);
    assert_eq!(
        b.m.transfer(id).unwrap().done,
        held,
        "data moved while paused"
    );
    assert!(held < size as u64);
    assert!(!b.inbox().join("p.bin").exists());

    // Either side may continue it; here the sender does.
    a.drain();
    a.m.resume_transfer(id).unwrap();
    let paths = b.received(SEC * 20);
    assert_eq!(std::fs::read(&paths[0]).unwrap(), bytes);
    assert!(
        a.wait(
            SEC,
            |e| matches!(e, UiEvent::TransferResumed { from, .. } if *from > 0)
        )
        .is_some()
            || a.m.transfer(id).unwrap().status == TransferStatus::Done
    );
}

#[test]
fn cancelling_on_the_receiver_deletes_the_partial_file() {
    let (a, b, b_at_a, _) = pair();
    let id =
        a.m.send_files(b_at_a, &[a.file("c.bin", &data(16 * MIB, 7))])
            .unwrap();
    b.offered();
    *lock(&b.m.inner.hook) = Some(Hook::Pause(4 * MIB as u64));
    b.m.accept_transfer(id, &b.inbox()).unwrap();
    assert!(b.status(id, SEC * 10, TransferStatus::Paused));
    assert!(b.inbox().join(STAGING_DIR).exists());

    b.m.cancel_transfer(id).unwrap();
    assert!(a.status(id, SEC * 3, TransferStatus::Cancelled));
    assert!(!b.inbox().join(STAGING_DIR).exists());
    assert!(b.m.resume_transfer(id).is_err());
}

#[test]
fn verified_contacts_can_be_accepted_automatically() {
    let (a, b, b_at_a, a_at_b) = pair();
    b.m.set_auto_accept(Some(b.inbox()));
    // Not verified yet: still asks.
    let id = a.m.send_files(b_at_a, &[a.file("1.txt", b"one")]).unwrap();
    assert_eq!(b.offered().id, id);

    // Talk first (TOFU remembers the key), then compare codes.
    b.m.send_text(a_at_b, "รหัสตรงกันนะ").unwrap();
    b.m.mark_verified(a_at_b).unwrap();
    a.m.send_files(b_at_a, &[a.file("2.txt", b"two")]).unwrap();
    assert_eq!(b.received(SEC * 5), [b.inbox().join("2.txt")]);
}

#[test]
fn only_the_offering_peer_can_open_its_data_connection() {
    let (a, b, b_at_a, _) = pair();
    let id =
        a.m.send_files(b_at_a, &[a.file("s.txt", b"secret plans")])
            .unwrap();
    b.offered();
    b.m.accept_transfer(id, &b.inbox()).unwrap();
    // A third party guesses the id and races to deliver its own data.
    let c = super::tests::node("c");
    let mut ch = Channel::connect(b.addr(), &c.m.inner.me, None).unwrap();
    ch.send(&DataMsg::Open { id: id.0 }.encode()).unwrap();
    assert!(ch.recv().is_err(), "the receiver must hang up on it");
    assert_eq!(
        std::fs::read(&b.received(SEC * 5)[0]).unwrap(),
        b"secret plans"
    );
}

/// 1 GB end to end. Slow (disk-bound): run with `--ignored`.
#[test]
#[ignore = "writes 2 GB to the temp folder"]
fn a_one_gigabyte_file_arrives_intact() {
    let (a, b, b_at_a, _) = pair();
    let src = a.tmp.join("out").join("1gb.bin");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    {
        use std::io::Write;
        let mut f = std::io::BufWriter::new(File::create(&src).unwrap());
        let block = data(MIB, 9);
        for i in 0..1024u32 {
            f.write_all(&i.to_le_bytes()).unwrap();
            f.write_all(&block[4..]).unwrap();
        }
    }
    let started = Instant::now();
    let id = a.m.send_files(b_at_a, std::slice::from_ref(&src)).unwrap();
    b.offered();
    b.m.accept_transfer(id, &b.inbox()).unwrap();
    let paths = b.received(Duration::from_secs(600));
    let secs = started.elapsed().as_secs_f64();
    assert_eq!(std::fs::metadata(&paths[0]).unwrap().len(), 1 << 30);
    assert_eq!(hash_file(&paths[0]).unwrap(), hash_file(&src).unwrap());
    eprintln!("1 GiB in {secs:.1} s ({:.0} MiB/s)", 1024.0 / secs);
}

use std::fs::File;

// ----- file offers for offline contacts (offline-delivery) -------------------

fn offline(a: &Node, b: &Node) {
    a.dir.remove(&b.key);
    a.m.presence_changed(&b.key);
}

fn back(a: &Node, b: &Node) {
    a.dir.set(b.key, b.addr(), "Somying");
    a.m.presence_changed(&b.key);
}

#[test]
fn a_folder_for_an_offline_contact_waits_then_is_offered() {
    let (a, b, b_at_a, a_at_b) = pair();
    offline(&a, &b);
    a.file("งาน/a.txt", b"one");
    a.file("งาน/ย่อย/b.txt", b"two");
    let folder = a.tmp.join("out").join("งาน");

    let id = a.m.send_files(b_at_a, &[folder]).unwrap();
    let outbox = a.m.outbox();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].id, id.0);
    assert_eq!(outbox[0].files.len(), 2);
    assert_eq!(outbox[0].status, crate::db::OutboxStatus::Waiting);
    assert_eq!(a.m.pending(b_at_a), 1);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::TransferOffered(_)))
            .is_none()
    );

    back(&a, &b);
    let offer = b.offered();
    assert_eq!(offer.contact, a_at_b);
    assert_eq!((offer.name.as_str(), offer.files), ("งาน", 2));
    // Gone from the outbox once offered; the receiver still has to accept.
    let end = Instant::now() + SEC * 3;
    while !a.m.outbox().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(a.m.outbox().is_empty());
    assert_eq!(offer.status, TransferStatus::Offered);
}

#[test]
fn a_source_removed_while_waiting_is_not_offered() {
    let (a, b, b_at_a, _) = pair();
    offline(&a, &b);
    let f = a.file("ร่าง.txt", b"draft");
    a.m.send_files(b_at_a, std::slice::from_ref(&f)).unwrap();
    std::fs::remove_file(&f).unwrap();

    back(&a, &b);
    assert!(
        a.wait(
            SEC * 3,
            |e| matches!(e, UiEvent::OutboxChanged(c) if *c == b_at_a)
        )
        .is_some()
    );
    let end = Instant::now() + SEC * 3;
    while a.m.outbox()[0].status == crate::db::OutboxStatus::Waiting && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(a.m.outbox()[0].status, crate::db::OutboxStatus::SourceGone);
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::TransferOffered(_)))
            .is_none()
    );
    assert_eq!(a.m.pending(b_at_a), 0);
}

#[test]
fn a_waiting_file_expires_and_a_cancelled_one_is_never_offered() {
    let (a, b, b_at_a, _) = pair();
    offline(&a, &b);
    let old = crate::db::OutboxFile {
        id: [8; 16],
        contact: b_at_a,
        picked: vec!["nowhere".into()],
        files: vec![],
        created_at: now_ms() - 8 * 86_400_000,
        status: crate::db::OutboxStatus::Waiting,
    };
    lock(&a.m.inner.db).insert_outbox_file(&old).unwrap();
    a.m.inner.pump_once();
    assert_eq!(a.m.outbox()[0].status, crate::db::OutboxStatus::Expired);

    let f = a.file("ไม่ส่งแล้ว.txt", b"x");
    let id = a.m.send_files(b_at_a, &[f]).unwrap();
    a.m.cancel_outbox_file(id.0).unwrap();
    assert!(matches!(
        a.m.cancel_outbox_file(id.0),
        Err(SendError::NoSuchTransfer)
    ));
    assert_eq!(a.m.outbox().len(), 1, "only the expired one is left");

    back(&a, &b);
    assert!(
        b.wait(SEC, |e| matches!(e, UiEvent::TransferOffered(_)))
            .is_none()
    );
}

// ----- files to several people (multi-recipient-send) -----------------------

#[test]
fn one_file_to_two_online_and_one_offline_person() {
    let (a, others) = super::tests::crowd(3);
    let (off, off_at_a, _) = &others[2];
    offline(&a, off);
    let f = a.file("แผนงาน.pdf", &data(200_000, 7));
    let ids: Vec<_> = others.iter().map(|(_, at_a, _)| *at_a).collect();
    let res = a.m.send_files_to_many(&ids, &[f]).unwrap();
    assert_eq!(res.len(), 3);
    assert!(res.iter().all(|(_, r)| r.is_ok()));

    let mut offers = Vec::new();
    for (o, _, a_at) in &others[..2] {
        let t = o.offered();
        assert_eq!((t.contact, t.name.as_str()), (*a_at, "แผนงาน.pdf"));
        offers.push(t);
    }
    assert_ne!(offers[0].id, offers[1].id, "an offer each");
    let outbox = a.m.outbox();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].contact, *off_at_a);
    assert_eq!(
        a.m.transfers().iter().filter(|t| t.outgoing).count(),
        2,
        "two real transfers, one waiting in the outbox"
    );

    // The first declines; the second still receives the file.
    let (p0, _, _) = &others[0];
    let (p1, _, _) = &others[1];
    p0.m.reject_transfer(offers[0].id).unwrap();
    assert!(a.status(
        offers[0].id,
        SEC * 3,
        TransferStatus::Rejected(RejectReason::Declined)
    ));
    p1.m.accept_transfer(offers[1].id, &p1.inbox()).unwrap();
    let got = p1.received(SEC * 10);
    assert_eq!(std::fs::read(&got[0]).unwrap(), data(200_000, 7));
}

#[test]
fn files_get_no_away_auto_reply() {
    let (a, b, b_at_a, _) = pair();
    b.m.set_auto_reply(Some("ไม่อยู่".into()));
    let f = a.file("แผน.pdf", &data(10_000, 2));
    a.m.send_files(b_at_a, &[f]).unwrap();
    b.offered();
    assert!(
        b.wait(SEC / 2, |e| matches!(e, UiEvent::AutoReplied(_)))
            .is_none()
    );
    assert!(a.m.conversation(b_at_a).unwrap().is_empty());
}
