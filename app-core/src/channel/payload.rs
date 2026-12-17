//! What each side says inside the Noise handshake: who it is, which
//! protocol version it speaks, and what it can do.
//!
//! Encoded as TLV (`tag: u8`, `len: u16 BE`, `value`). A reader skips tags it
//! does not know, so a newer build can add fields without breaking older
//! ones. Tag 4 (`org_cert`) is reserved for the organisation certificate of
//! trust model B; it is parsed and carried but not used yet.

use crate::PROTOCOL_VERSION;
use crate::identity::{KEY_LEN, PublicId};

/// Oldest protocol version this build still talks to.
pub const MIN_PROTOCOL_VERSION: u16 = 1;
/// Largest encoded payload accepted.
pub const MAX_PAYLOAD_BYTES: usize = 4096;

const TAG_IDENTITY: u8 = 1;
const TAG_PROTOCOL: u8 = 2;
const TAG_CAPABILITIES: u8 = 3;
const TAG_ORG_CERT: u8 = 4;

/// Feature bits. Only features both sides set are used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Capabilities(pub u32);

impl Capabilities {
    pub const SECRET_MESSAGES: Self = Self(1 << 0);
    pub const FILE_TRANSFER: Self = Self(1 << 1);
    pub const AVATARS: Self = Self(1 << 2);
    /// Emoji reactions to messages (`Wire::React`).
    pub const REACTIONS: Self = Self(1 << 3);
    /// "Typing…" (`Wire::Typing`).
    pub const TYPING: Self = Self(1 << 4);
    /// Editing and unsending sent messages (`Wire::Edit`, `Wire::Unsend`).
    pub const EDITS: Self = Self(1 << 5);
    /// Everything this build supports.
    pub const ALL: Self = Self(
        Self::SECRET_MESSAGES.0
            | Self::FILE_TRANSFER.0
            | Self::AVATARS.0
            | Self::REACTIONS.0
            | Self::TYPING.0
            | Self::EDITS.0,
    );

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PayloadError {
    #[error("handshake payload too large")]
    TooLarge,
    #[error("handshake payload truncated")]
    Truncated,
    #[error("handshake payload field {0} repeated")]
    Duplicate(u8),
    #[error("handshake payload missing {0}")]
    Missing(&'static str),
    #[error("handshake payload field {0} is malformed")]
    Malformed(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandshakePayload {
    /// The sender's Ed25519 identity. Checked against the Noise static key.
    pub identity: PublicId,
    pub protocol: u16,
    pub capabilities: Capabilities,
    /// Reserved for trust model B. Always `None` in this change.
    pub org_cert: Option<Vec<u8>>,
}

impl HandshakePayload {
    /// This build's payload for `identity`.
    pub fn ours(identity: PublicId) -> Self {
        Self {
            identity,
            protocol: PROTOCOL_VERSION,
            capabilities: Capabilities::ALL,
            org_cert: None,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        put(&mut out, TAG_IDENTITY, self.identity.as_bytes());
        put(&mut out, TAG_PROTOCOL, &self.protocol.to_be_bytes());
        put(
            &mut out,
            TAG_CAPABILITIES,
            &self.capabilities.0.to_be_bytes(),
        );
        if let Some(cert) = &self.org_cert {
            put(&mut out, TAG_ORG_CERT, cert);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, PayloadError> {
        if bytes.len() > MAX_PAYLOAD_BYTES {
            return Err(PayloadError::TooLarge);
        }
        let mut identity = None;
        let mut protocol = None;
        let mut capabilities = None;
        let mut org_cert = None;
        let mut seen = [false; 256];
        let mut rest = bytes;
        while !rest.is_empty() {
            if rest.len() < 3 {
                return Err(PayloadError::Truncated);
            }
            let tag = rest[0];
            let len = usize::from(u16::from_be_bytes([rest[1], rest[2]]));
            let value = rest.get(3..3 + len).ok_or(PayloadError::Truncated)?;
            rest = &rest[3 + len..];
            if std::mem::replace(&mut seen[usize::from(tag)], true) {
                return Err(PayloadError::Duplicate(tag));
            }
            match tag {
                TAG_IDENTITY => {
                    let key: &[u8; KEY_LEN] = value
                        .try_into()
                        .map_err(|_| PayloadError::Malformed("identity"))?;
                    identity = Some(
                        PublicId::from_bytes(key)
                            .map_err(|_| PayloadError::Malformed("identity"))?,
                    );
                }
                TAG_PROTOCOL => {
                    let v: [u8; 2] = value
                        .try_into()
                        .map_err(|_| PayloadError::Malformed("protocol"))?;
                    protocol = Some(u16::from_be_bytes(v));
                }
                TAG_CAPABILITIES => {
                    let v: [u8; 4] = value
                        .try_into()
                        .map_err(|_| PayloadError::Malformed("capabilities"))?;
                    capabilities = Some(Capabilities(u32::from_be_bytes(v)));
                }
                TAG_ORG_CERT => org_cert = Some(value.to_vec()),
                // Unknown: a field from a newer build. Skip it.
                _ => {}
            }
        }
        Ok(Self {
            identity: identity.ok_or(PayloadError::Missing("identity"))?,
            protocol: protocol.ok_or(PayloadError::Missing("protocol"))?,
            // An old build may not send capabilities: assume none.
            capabilities: capabilities.unwrap_or_default(),
            org_cert,
        })
    }
}

fn put(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    let len = u16::try_from(value.len()).expect("TLV value under 64 KiB");
    out.push(tag);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(value);
}

/// What both sides agreed on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Negotiated {
    /// The lower of the two versions.
    pub protocol: u16,
    /// Features both sides support.
    pub capabilities: Capabilities,
}

impl Negotiated {
    /// `None` when the peer is older than [`MIN_PROTOCOL_VERSION`].
    pub fn between(ours: &HandshakePayload, theirs: &HandshakePayload) -> Option<Self> {
        if theirs.protocol < MIN_PROTOCOL_VERSION {
            return None;
        }
        Some(Self {
            protocol: ours.protocol.min(theirs.protocol),
            capabilities: ours.capabilities.intersect(theirs.capabilities),
        })
    }

    pub fn supports(&self, c: Capabilities) -> bool {
        self.capabilities.contains(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;

    fn id() -> PublicId {
        Identity::generate().unwrap().public()
    }

    #[test]
    fn round_trip() {
        let mut p = HandshakePayload::ours(id());
        assert_eq!(HandshakePayload::decode(&p.encode()).unwrap(), p);
        p.org_cert = Some(vec![1, 2, 3]);
        assert_eq!(HandshakePayload::decode(&p.encode()).unwrap(), p);
    }

    #[test]
    fn unknown_fields_from_a_newer_build_are_skipped() {
        let p = HandshakePayload::ours(id());
        let mut bytes = p.encode();
        // A field this build has never heard of, in the middle and at the end.
        let mut newer = Vec::new();
        put(&mut newer, 200, b"future feature data");
        newer.extend_from_slice(&bytes);
        put(&mut newer, 77, &[0xff; 300]);
        bytes = newer;
        assert_eq!(HandshakePayload::decode(&bytes).unwrap(), p);
    }

    #[test]
    fn older_peer_without_secret_messages_still_chats() {
        let ours = HandshakePayload::ours(id());
        let old = HandshakePayload {
            identity: id(),
            protocol: 1,
            capabilities: Capabilities::FILE_TRANSFER,
            org_cert: None,
        };
        let n = Negotiated::between(&ours, &old).unwrap();
        assert_eq!(n.protocol, 1);
        assert!(!n.supports(Capabilities::SECRET_MESSAGES));
        assert!(n.supports(Capabilities::FILE_TRANSFER));
        // The same answer from the other side.
        assert_eq!(
            Negotiated::between(&old, &ours).unwrap().capabilities,
            n.capabilities
        );
    }

    #[test]
    fn a_peer_with_no_capabilities_field_gets_none() {
        let mut bytes = Vec::new();
        put(&mut bytes, TAG_IDENTITY, id().as_bytes());
        put(&mut bytes, TAG_PROTOCOL, &1u16.to_be_bytes());
        let p = HandshakePayload::decode(&bytes).unwrap();
        assert_eq!(p.capabilities, Capabilities(0));
    }

    #[test]
    fn version_zero_is_refused() {
        let mut old = HandshakePayload::ours(id());
        old.protocol = 0;
        assert!(Negotiated::between(&HandshakePayload::ours(id()), &old).is_none());
    }

    #[test]
    fn malformed_payloads_are_errors() {
        let good = HandshakePayload::ours(id()).encode();
        assert_eq!(
            HandshakePayload::decode(&good[..good.len() - 1]),
            Err(PayloadError::Truncated)
        );
        let mut dup = good.clone();
        put(&mut dup, TAG_PROTOCOL, &2u16.to_be_bytes());
        assert_eq!(
            HandshakePayload::decode(&dup),
            Err(PayloadError::Duplicate(TAG_PROTOCOL))
        );
        let mut no_id = Vec::new();
        put(&mut no_id, TAG_PROTOCOL, &1u16.to_be_bytes());
        assert_eq!(
            HandshakePayload::decode(&no_id),
            Err(PayloadError::Missing("identity"))
        );
        let mut short_key = Vec::new();
        put(&mut short_key, TAG_IDENTITY, &[1; 31]);
        assert_eq!(
            HandshakePayload::decode(&short_key),
            Err(PayloadError::Malformed("identity"))
        );
        assert_eq!(
            HandshakePayload::decode(&vec![0; MAX_PAYLOAD_BYTES + 1]),
            Err(PayloadError::TooLarge)
        );
    }
}
