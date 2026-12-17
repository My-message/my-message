//! The encrypted, mutually authenticated channel between two machines:
//! `Noise_XX_25519_ChaChaPoly_BLAKE2s` over TCP.
//!
//! ```text
//!   initiator                          responder
//!   -> e                                            (msg 1, no payload)
//!   <- e, ee, s, es   + responder payload           (msg 2, encrypted)
//!   -> s, se          + initiator payload           (msg 3, encrypted)
//! ```
//!
//! * The Noise static key is derived from the Ed25519 identity (see
//!   `identity`). Each payload carries the Ed25519 key, and the other side
//!   checks that it really maps to the static key just proven, so a peer
//!   cannot claim someone else's identity.
//! * The initiator checks the responder's key against the one it meant to
//!   reach *before* sending message 3, so a wrong machine never learns who
//!   was calling.
//! * Every frame is `len: u32 BE` + body. After the handshake a body is one
//!   or more Noise messages (each at most 65535 bytes), so one application
//!   message can be up to [`MAX_MESSAGE_BYTES`].

pub mod payload;

pub use payload::{Capabilities, HandshakePayload, Negotiated, PayloadError};

use crate::identity::{Identity, PublicId};
use snow::{Builder, HandshakeState, TransportState};
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub const NOISE_PARAMS: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// Mixed into the handshake hash: both sides must agree on it.
const PROLOGUE: &[u8] = b"my-message channel v1";
/// Largest application message one `send` accepts.
pub const MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
/// Time allowed for the whole handshake, so a silent peer cannot hold a
/// connection open.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

const NOISE_MAX: usize = 65535;
const TAG_LEN: usize = 16;
const PLAIN_PIECE: usize = NOISE_MAX - TAG_LEN;
const MAX_FRAME: usize = MAX_MESSAGE_BYTES + (MAX_MESSAGE_BYTES / PLAIN_PIECE + 1) * TAG_LEN;

#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("noise: {0}")]
    Noise(String),
    #[error(transparent)]
    Payload(#[from] PayloadError),
    #[error("incoming frame of {0} bytes is too large")]
    FrameTooLarge(usize),
    #[error("message of {0} bytes is too large to send")]
    MessageTooLarge(usize),
    #[error("the peer's identity key does not match its Noise key")]
    IdentityNotBound,
    /// Boxed: two keys would make every `Result` in this module large.
    #[error("the peer proved a different key than the one we meant to reach")]
    KeyMismatch(Box<KeyMismatch>),
    #[error("the peer speaks protocol {0}, older than this app supports")]
    UnsupportedVersion(u16),
    #[error("connection closed")]
    Closed,
}

impl From<snow::Error> for ChannelError {
    fn from(e: snow::Error) -> Self {
        Self::Noise(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyMismatch {
    pub expected: PublicId,
    pub actual: PublicId,
}

/// Who is on the other end, as proven by the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub key: PublicId,
    pub negotiated: Negotiated,
    /// Reserved for trust model B.
    pub org_cert: Option<Vec<u8>>,
    pub addr: SocketAddr,
}

pub struct Channel {
    reader: ChannelReader,
    writer: ChannelWriter,
    peer: PeerInfo,
}

impl std::fmt::Debug for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Channel")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

impl Channel {
    /// Dial `addr`. If `expected` is given, the handshake fails with
    /// [`ChannelError::KeyMismatch`] when the other end proves another key,
    /// and our own identity is never sent to it.
    pub fn connect(
        addr: SocketAddr,
        me: &Identity,
        expected: Option<PublicId>,
    ) -> Result<Self, ChannelError> {
        Self::connect_with(addr, me, &HandshakePayload::ours(me.public()), expected)
    }

    /// [`Channel::connect`] offering `ours` (tests use it to act as an
    /// older build).
    pub fn connect_with(
        addr: SocketAddr,
        me: &Identity,
        ours: &HandshakePayload,
        expected: Option<PublicId>,
    ) -> Result<Self, ChannelError> {
        let stream = TcpStream::connect_timeout(&addr, HANDSHAKE_TIMEOUT)?;
        Self::initiate(stream, me, ours, expected)
    }

    /// Run the initiator side on an already connected stream.
    pub fn initiate(
        mut stream: TcpStream,
        me: &Identity,
        ours: &HandshakePayload,
        expected: Option<PublicId>,
    ) -> Result<Self, ChannelError> {
        prepare(&stream)?;
        let secret = me.noise_static_secret();
        let mut hs = Builder::new(params())
            .prologue(PROLOGUE)?
            .local_private_key(secret.as_slice())?
            .build_initiator()?;
        let mut buf = vec![0u8; NOISE_MAX];

        let n = hs.write_message(&[], &mut buf)?;
        write_frame(&mut stream, &buf[..n])?;

        let msg2 = read_frame(&mut stream, NOISE_MAX)?;
        let n = hs.read_message(&msg2, &mut buf)?;
        let theirs = HandshakePayload::decode(&buf[..n])?;
        check_bound(&hs, &theirs)?;
        if let Some(expected) = expected
            && expected != theirs.identity
        {
            return Err(ChannelError::KeyMismatch(Box::new(KeyMismatch {
                expected,
                actual: theirs.identity,
            })));
        }
        let negotiated = Negotiated::between(ours, &theirs)
            .ok_or(ChannelError::UnsupportedVersion(theirs.protocol))?;

        let n = hs.write_message(&ours.encode(), &mut buf)?;
        write_frame(&mut stream, &buf[..n])?;
        Self::finish(stream, hs, theirs, negotiated)
    }

    /// Run the responder side on an accepted stream. The caller decides
    /// afterwards whether to keep the channel (hidden mode, blocked keys).
    pub fn accept(stream: TcpStream, me: &Identity) -> Result<Self, ChannelError> {
        Self::respond(stream, me, &HandshakePayload::ours(me.public()))
    }

    pub fn respond(
        mut stream: TcpStream,
        me: &Identity,
        ours: &HandshakePayload,
    ) -> Result<Self, ChannelError> {
        prepare(&stream)?;
        let secret = me.noise_static_secret();
        let mut hs = Builder::new(params())
            .prologue(PROLOGUE)?
            .local_private_key(secret.as_slice())?
            .build_responder()?;
        let mut buf = vec![0u8; NOISE_MAX];

        let msg1 = read_frame(&mut stream, NOISE_MAX)?;
        hs.read_message(&msg1, &mut buf)?;

        let n = hs.write_message(&ours.encode(), &mut buf)?;
        write_frame(&mut stream, &buf[..n])?;

        let msg3 = read_frame(&mut stream, NOISE_MAX)?;
        let n = hs.read_message(&msg3, &mut buf)?;
        let theirs = HandshakePayload::decode(&buf[..n])?;
        check_bound(&hs, &theirs)?;
        let negotiated = Negotiated::between(ours, &theirs)
            .ok_or(ChannelError::UnsupportedVersion(theirs.protocol))?;
        Self::finish(stream, hs, theirs, negotiated)
    }

    fn finish(
        stream: TcpStream,
        hs: HandshakeState,
        theirs: HandshakePayload,
        negotiated: Negotiated,
    ) -> Result<Self, ChannelError> {
        stream.set_read_timeout(None)?;
        let peer = PeerInfo {
            key: theirs.identity,
            negotiated,
            org_cert: theirs.org_cert,
            addr: stream.peer_addr()?,
        };
        let noise = Arc::new(Mutex::new(hs.into_transport_mode()?));
        Ok(Self {
            reader: ChannelReader {
                stream: stream.try_clone()?,
                noise: noise.clone(),
            },
            writer: ChannelWriter { stream, noise },
            peer,
        })
    }

    pub fn peer(&self) -> &PeerInfo {
        &self.peer
    }

    pub fn send(&mut self, message: &[u8]) -> Result<(), ChannelError> {
        self.writer.send(message)
    }

    pub fn recv(&mut self) -> Result<Vec<u8>, ChannelError> {
        self.reader.recv()
    }

    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.reader.set_read_timeout(t)
    }

    /// Separate halves, so one thread can block in `recv` while another sends.
    pub fn split(self) -> (ChannelReader, ChannelWriter, PeerInfo) {
        (self.reader, self.writer, self.peer)
    }
}

pub struct ChannelReader {
    stream: TcpStream,
    noise: Arc<Mutex<TransportState>>,
}

pub struct ChannelWriter {
    stream: TcpStream,
    noise: Arc<Mutex<TransportState>>,
}

fn lock(noise: &Mutex<TransportState>) -> MutexGuard<'_, TransportState> {
    noise.lock().unwrap_or_else(|p| p.into_inner())
}

impl ChannelWriter {
    pub fn send(&mut self, message: &[u8]) -> Result<(), ChannelError> {
        if message.len() > MAX_MESSAGE_BYTES {
            return Err(ChannelError::MessageTooLarge(message.len()));
        }
        let pieces: Vec<&[u8]> = if message.is_empty() {
            vec![&[]]
        } else {
            message.chunks(PLAIN_PIECE).collect()
        };
        let mut body = vec![0u8; message.len() + pieces.len() * TAG_LEN];
        let mut at = 0;
        {
            let mut noise = lock(&self.noise);
            for piece in pieces {
                at += noise.write_message(piece, &mut body[at..at + piece.len() + TAG_LEN])?;
            }
        }
        write_frame(&mut self.stream, &body[..at])?;
        Ok(())
    }

    /// Close both directions; the reader on either side sees `Closed`.
    pub fn close(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// Closes a channel from another thread, even while a `send` is blocked.
#[derive(Debug)]
pub struct ChannelCloser(TcpStream);

impl ChannelCloser {
    pub fn close(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl ChannelWriter {
    pub fn closer(&self) -> io::Result<ChannelCloser> {
        Ok(ChannelCloser(self.stream.try_clone()?))
    }
}

impl ChannelReader {
    /// Give up a `recv` after `t` (`None`: wait forever, the default).
    pub fn set_read_timeout(&self, t: Option<Duration>) -> io::Result<()> {
        self.stream.set_read_timeout(t)
    }

    pub fn recv(&mut self) -> Result<Vec<u8>, ChannelError> {
        let body = read_frame(&mut self.stream, MAX_FRAME)?;
        if body.is_empty() {
            return Err(ChannelError::Noise("empty frame".into()));
        }
        let mut out = vec![0u8; body.len()];
        let mut at = 0;
        let mut noise = lock(&self.noise);
        for piece in body.chunks(NOISE_MAX) {
            at += noise.read_message(piece, &mut out[at..])?;
        }
        out.truncate(at);
        Ok(out)
    }
}

fn params() -> snow::params::NoiseParams {
    NOISE_PARAMS.parse().expect("valid Noise pattern")
}

fn prepare(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))
}

/// The Ed25519 key in the payload must be the one the Noise static key was
/// derived from.
fn check_bound(hs: &HandshakeState, theirs: &HandshakePayload) -> Result<(), ChannelError> {
    match hs.get_remote_static() {
        Some(rs) if rs == theirs.identity.noise_static_public().as_slice() => Ok(()),
        _ => Err(ChannelError::IdentityNotBound),
    }
}

fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let len = u32::try_from(body.len()).expect("frame under 4 GiB");
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(body);
    w.write_all(&out)?;
    w.flush()
}

/// Read one frame, refusing lengths above `max` before allocating.
fn read_frame(r: &mut impl Read, max: usize) -> Result<Vec<u8>, ChannelError> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(ChannelError::Closed),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err(ChannelError::FrameTooLarge(len));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            ChannelError::Closed
        } else {
            e.into()
        }
    })?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn ident() -> Identity {
        Identity::generate().unwrap()
    }

    /// Run `server` on one accepted connection, `client` on the dialing side.
    fn pair<S, C, A, B>(server: S, client: C) -> (A, B)
    where
        S: FnOnce(TcpStream) -> A + Send + 'static,
        C: FnOnce(SocketAddr) -> B,
        A: Send + 'static,
    {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = thread::spawn(move || server(l.accept().unwrap().0));
        let b = client(addr);
        (t.join().unwrap(), b)
    }

    #[test]
    fn handshake_proves_both_identities_and_carries_messages() {
        let (alice, bob) = (ident(), ident());
        let (a_pub, b_pub) = (alice.public(), bob.public());
        let (server, client) = pair(
            move |s| {
                let mut ch = Channel::accept(s, &bob).unwrap();
                let got = ch.recv().unwrap();
                ch.send(b"pong").unwrap();
                (ch.peer().clone(), got)
            },
            |addr| {
                let mut ch = Channel::connect(addr, &alice, Some(b_pub)).unwrap();
                ch.send(b"ping").unwrap();
                (ch.peer().clone(), ch.recv().unwrap())
            },
        );
        assert_eq!(server.0.key, a_pub);
        assert_eq!(server.1, b"ping");
        assert_eq!(client.0.key, b_pub);
        assert_eq!(client.1, b"pong");
        assert!(client.0.negotiated.supports(Capabilities::SECRET_MESSAGES));
        assert_eq!(client.0.org_cert, None);
    }

    #[test]
    fn large_and_empty_messages_cross_intact() {
        let (alice, bob) = (ident(), ident());
        let big: Vec<u8> = (0..(PLAIN_PIECE * 3 + 17)).map(|i| i as u8).collect();
        let expect = big.clone();
        let (got, ()) = pair(
            move |s| {
                let mut ch = Channel::accept(s, &bob).unwrap();
                (ch.recv().unwrap(), ch.recv().unwrap(), ch.recv().unwrap())
            },
            |addr| {
                let mut ch = Channel::connect(addr, &alice, None).unwrap();
                ch.send(&big).unwrap();
                ch.send(b"").unwrap();
                ch.send(b"after").unwrap();
            },
        );
        assert_eq!(got.0, expect);
        assert!(got.1.is_empty());
        assert_eq!(got.2, b"after");
    }

    #[test]
    fn oversized_messages_are_refused_both_ways() {
        let (alice, bob) = (ident(), ident());
        let (server_err, ()) = pair(
            move |s| {
                let ch = Channel::accept(s, &bob).unwrap();
                let (mut r, _w, _) = ch.split();
                r.recv().unwrap_err()
            },
            |addr| {
                let ch = Channel::connect(addr, &alice, None).unwrap();
                let (_r, mut w, _) = ch.split();
                assert!(matches!(
                    w.send(&vec![0; MAX_MESSAGE_BYTES + 1]),
                    Err(ChannelError::MessageTooLarge(_))
                ));
                // A raw length header claiming 1 GiB: refused without allocating.
                w.stream.write_all(&(1u32 << 30).to_be_bytes()).unwrap();
            },
        );
        assert!(matches!(server_err, ChannelError::FrameTooLarge(n) if n == 1 << 30));
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let (alice, bob) = (ident(), ident());
        let (err, ()) = pair(
            move |s| {
                let mut ch = Channel::accept(s, &bob).unwrap();
                ch.recv().unwrap_err()
            },
            |addr| {
                let ch = Channel::connect(addr, &alice, None).unwrap();
                let (_r, w, _) = ch.split();
                let mut body = vec![0u8; 5 + TAG_LEN];
                lock(&w.noise).write_message(b"hello", &mut body).unwrap();
                body[2] ^= 1;
                let mut s = w.stream.try_clone().unwrap();
                write_frame(&mut s, &body).unwrap();
            },
        );
        assert!(matches!(err, ChannelError::Noise(_)), "{err:?}");
    }

    #[test]
    fn wrong_responder_key_aborts_before_we_reveal_ourselves() {
        let (alice, mallory, bob) = (ident(), ident(), ident());
        let m_pub = mallory.public();
        let (server, client) = pair(
            move |s| Channel::accept(s, &mallory).map(|_| ()),
            |addr| Channel::connect(addr, &alice, Some(bob.public())),
        );
        match client {
            Err(ChannelError::KeyMismatch(m)) => assert_eq!(m.actual, m_pub),
            other => panic!("expected KeyMismatch, got {other:?}"),
        }
        // Mallory never got message 3, so never learned Alice's identity.
        assert!(server.is_err());
    }

    #[test]
    fn claiming_someone_elses_identity_fails() {
        let (alice, mallory, bob) = (ident(), ident(), ident());
        let b_pub = bob.public();
        // Mallory uses her own Noise key but puts Bob's identity in the payload.
        let (_, client) = pair(
            move |s| {
                let fake = HandshakePayload::ours(b_pub);
                let _ = Channel::respond(s, &mallory, &fake);
            },
            |addr| Channel::connect(addr, &alice, Some(b_pub)),
        );
        assert!(
            matches!(client, Err(ChannelError::IdentityNotBound)),
            "{client:?}"
        );
    }

    #[test]
    fn older_peer_negotiates_down() {
        let (alice, old) = (ident(), ident());
        let old_pub = old.public();
        let (server, client) = pair(
            move |s| {
                let payload = HandshakePayload {
                    identity: old_pub,
                    protocol: 1,
                    capabilities: Capabilities::FILE_TRANSFER,
                    org_cert: None,
                };
                let mut ch = Channel::respond(s, &old, &payload).unwrap();
                ch.recv().unwrap()
            },
            |addr| {
                let mut ch = Channel::connect(addr, &alice, None).unwrap();
                ch.send(b"plain chat still works").unwrap();
                ch.peer().negotiated
            },
        );
        assert_eq!(server, b"plain chat still works");
        assert!(!client.supports(Capabilities::SECRET_MESSAGES));
        assert!(client.supports(Capabilities::FILE_TRANSFER));
    }

    #[test]
    fn hanging_up_mid_handshake_is_an_error() {
        let (r, ()) = pair(
            move |s| Channel::accept(s, &ident()).map(|_| ()),
            |addr| drop(TcpStream::connect(addr).unwrap()),
        );
        assert!(matches!(r, Err(ChannelError::Closed)));
    }

    #[test]
    fn split_halves_work_from_two_threads() {
        let (alice, bob) = (ident(), ident());
        pair(
            move |s| {
                let (mut r, mut w, _) = Channel::accept(s, &bob).unwrap().split();
                for _ in 0..50 {
                    let m = r.recv().unwrap();
                    w.send(&m).unwrap();
                }
            },
            |addr| {
                let (mut r, mut w, _) = Channel::connect(addr, &alice, None).unwrap().split();
                let reader =
                    thread::spawn(move || (0..50).map(|_| r.recv().unwrap()).collect::<Vec<_>>());
                for i in 0..50u8 {
                    w.send(&[i; 100]).unwrap();
                }
                let got = reader.join().unwrap();
                assert!(got.iter().enumerate().all(|(i, m)| m == &[i as u8; 100]));
            },
        );
    }
}
