//! The channel end to end over real TCP sockets.
//!
//! * A machine answering with a fake key makes the contact `KeyChanged` and
//!   nothing is sent (task 5.2).
//! * A relay in the middle records every byte on the wire, as a packet
//!   capture would; no message text, file name or identity key may appear in
//!   it (task 5.3, see docs/security-check.md).

use app_core::channel::{Channel, ChannelError};
use app_core::identity::{Identity, PublicId};
use app_core::trust::{HandshakeCheck, Observation, TrustBook, TrustState};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;

fn verified(book: &mut TrustBook, key: PublicId, name: &str) -> app_core::trust::ContactId {
    let Observation::NewContact(id) = book.observe(key, name, |_| false) else {
        panic!("new contact expected")
    };
    book.first_contact(id).unwrap();
    book.codes_match(id).unwrap();
    id
}

#[test]
fn fake_key_at_a_known_contacts_address_blocks_sending() {
    let (alice, bob, mallory) = (
        Identity::generate().unwrap(),
        Identity::generate().unwrap(),
        Identity::generate().unwrap(),
    );
    let mut book = TrustBook::default();
    let bob_id = verified(&mut book, bob.public(), "Bob");

    // Mallory sits at the address where Bob was last seen.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        Channel::accept(s, &mallory).map(|_| ())
    });

    let contact = book.get(bob_id).unwrap().clone();
    assert!(contact.can_send());
    let err = Channel::connect(addr, &alice, Some(contact.key)).unwrap_err();
    let ChannelError::KeyMismatch(mismatch) = err else {
        panic!("expected KeyMismatch, got {err:?}")
    };
    let actual = mismatch.actual;
    // Bob's real key is not online anywhere: rule A says key changed.
    let check = book.check_handshake(bob_id, actual, false).unwrap();
    assert_eq!(check, HandshakeCheck::KeyChanged);

    let c = book.get(bob_id).unwrap();
    assert!(matches!(c.state, TrustState::KeyChanged(_)));
    assert!(!c.can_send());
    assert!(!c.can_send_over(&actual));
    // Mallory never completed the handshake, so she got nothing from Alice.
    assert!(server.join().unwrap().is_err());
}

/// Forward bytes between `client` and `server`, appending all of them to `log`.
fn pump(mut from: TcpStream, mut to: TcpStream, log: Arc<Mutex<Vec<u8>>>) {
    let mut buf = [0u8; 8192];
    loop {
        match from.read(&mut buf) {
            Ok(0) | Err(_) => {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            Ok(n) => {
                log.lock().unwrap().extend_from_slice(&buf[..n]);
                if to.write_all(&buf[..n]).is_err() {
                    return;
                }
            }
        }
    }
}

/// A TCP relay in front of `target` that records the traffic. Returns the
/// relay's address.
fn capturing_relay(target: SocketAddr, log: Arc<Mutex<Vec<u8>>>) -> SocketAddr {
    let relay = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = relay.local_addr().unwrap();
    thread::spawn(move || {
        let (client, _) = relay.accept().unwrap();
        let server = TcpStream::connect(target).unwrap();
        let (c2, s2) = (client.try_clone().unwrap(), server.try_clone().unwrap());
        let l2 = log.clone();
        let up = thread::spawn(move || pump(client, server, log));
        let down = thread::spawn(move || pump(s2, c2, l2));
        up.join().unwrap();
        down.join().unwrap();
    });
    addr
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn wire_capture_shows_no_plaintext() {
    let (alice, bob) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let (a_pub, b_pub) = (alice.public(), bob.public());

    let message = "สวัสดีครับ plaintext-marker-message 12345";
    let file_name = "รายงานลับ-Q4-plaintext-marker.pdf";
    let reply = "reply-plaintext-marker";

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (s, _) = listener.accept().unwrap();
        let mut ch = Channel::accept(s, &bob).unwrap();
        let got = (ch.recv().unwrap(), ch.recv().unwrap());
        ch.send(reply.as_bytes()).unwrap();
        // Wait for the client to close so the relay sees everything.
        assert!(matches!(ch.recv(), Err(ChannelError::Closed)));
        got
    });

    let log = Arc::new(Mutex::new(Vec::new()));
    let relay = capturing_relay(target, log.clone());

    let mut ch = Channel::connect(relay, &alice, Some(b_pub)).unwrap();
    ch.send(message.as_bytes()).unwrap();
    ch.send(file_name.as_bytes()).unwrap();
    assert_eq!(ch.recv().unwrap(), reply.as_bytes());
    let (_r, w, _) = ch.split();
    w.close();

    let (m, f) = server.join().unwrap();
    assert_eq!(m, message.as_bytes());
    assert_eq!(f, file_name.as_bytes());

    let wire = log.lock().unwrap().clone();
    assert!(
        wire.len() > message.len() + file_name.len(),
        "capture is empty"
    );
    for (what, bytes) in [
        ("message", message.as_bytes()),
        ("file name", file_name.as_bytes()),
        ("reply", reply.as_bytes()),
        ("ascii marker", b"plaintext-marker".as_slice()),
        ("thai text", "สวัสดี".as_bytes()),
        ("Alice's identity key", a_pub.as_bytes().as_slice()),
        ("Bob's identity key", b_pub.as_bytes().as_slice()),
        ("Alice's Noise key", &a_pub.noise_static_public()),
        ("Bob's Noise key", &b_pub.noise_static_public()),
    ] {
        assert!(!contains(&wire, bytes), "{what} visible on the wire");
    }
    eprintln!("captured {} bytes, no plaintext found", wire.len());
}
