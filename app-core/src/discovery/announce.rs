//! What a machine tells the LAN about itself, and the UDP hello packet.
//!
//! The mDNS TXT record and the hello packet carry the same five fields and
//! nothing else: public key (`pk`), display name (`nm`), avatar hash (`av`),
//! profile version (`pv`) and protocol version (`v`). The name here is only a
//! hint for the radar; the signed profile fetched after the handshake is what
//! the app trusts.
//!
//! The one extra bit is "away", and only in heartbeat hellos, which go to
//! peers already seen, never to a probed subnet or the mDNS group.

use crate::PROTOCOL_VERSION;
use crate::identity::{KEY_LEN, PublicId};

/// Longest display name kept from an announcement, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 64;
/// Avatar hash length in the announcement: 16 lowercase hex characters.
pub const AVATAR_HASH_LEN: usize = 16;
/// Largest hello packet sent or accepted.
pub const MAX_HELLO_BYTES: usize = 512;

const HELLO_MAGIC: &[u8; 4] = b"MMHI";
const HELLO_FORMAT: u8 = 1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AnnounceError {
    #[error("missing field `{0}`")]
    Missing(&'static str),
    #[error("invalid field `{0}`")]
    Invalid(&'static str),
    #[error("not a my-message hello packet")]
    NotOurs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announcement {
    pub key: PublicId,
    pub name: String,
    /// First 16 hex characters of the avatar's hash, if there is an avatar.
    pub avatar: Option<String>,
    pub profile_version: u32,
    pub protocol: u16,
}

impl Announcement {
    /// Announcement for this build's protocol version. The name is cleaned
    /// (control characters removed, trimmed, cut to [`MAX_NAME_BYTES`]).
    pub fn new(key: PublicId, name: &str, avatar: Option<String>, profile_version: u32) -> Self {
        Self {
            key,
            name: clean_name(name),
            avatar,
            profile_version,
            protocol: PROTOCOL_VERSION,
        }
    }

    /// mDNS instance name: the first 128 bits of the key in hex. Never the
    /// display name, so renaming does not look like a new service.
    pub fn instance_name(&self) -> String {
        instance_name(&self.key)
    }

    /// TXT record entries, in a fixed order.
    pub fn txt(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![
            ("v", self.protocol.to_string()),
            ("pk", hex(self.key.as_bytes())),
            ("nm", self.name.clone()),
            ("pv", self.profile_version.to_string()),
        ];
        if let Some(av) = &self.avatar {
            out.push(("av", av.clone()));
        }
        out
    }

    /// Parse TXT entries looked up through `get`.
    pub fn from_txt<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Result<Self, AnnounceError> {
        let protocol = get("v")
            .ok_or(AnnounceError::Missing("v"))?
            .parse()
            .map_err(|_| AnnounceError::Invalid("v"))?;
        let pk = get("pk").ok_or(AnnounceError::Missing("pk"))?;
        let key = unhex_key(pk)
            .and_then(|b| PublicId::from_bytes(&b).ok())
            .ok_or(AnnounceError::Invalid("pk"))?;
        let name = clean_name(get("nm").ok_or(AnnounceError::Missing("nm"))?);
        let profile_version = get("pv")
            .ok_or(AnnounceError::Missing("pv"))?
            .parse()
            .map_err(|_| AnnounceError::Invalid("pv"))?;
        let avatar = match get("av") {
            None | Some("") => None,
            Some(av) if is_avatar_hash(av) => Some(av.to_owned()),
            Some(_) => return Err(AnnounceError::Invalid("av")),
        };
        Ok(Self {
            key,
            name,
            avatar,
            profile_version,
            protocol,
        })
    }
}

pub fn instance_name(key: &PublicId) -> String {
    hex(&key.as_bytes()[..16])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelloKind {
    /// Sent to an address in a user-added subnet; asks for a [`HelloKind::Reply`].
    Probe,
    /// Answer to a probe.
    Reply,
    /// Periodic "still here" sent to peers already seen. Never answered.
    Beat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hello {
    pub kind: HelloKind,
    /// Only meaningful in a [`HelloKind::Beat`].
    pub away: bool,
    pub announcement: Announcement,
}

impl Hello {
    /// `MMHI` | format | kind | flags | `key=value\n`...
    pub fn encode(&self) -> Vec<u8> {
        let kind = match self.kind {
            HelloKind::Probe => 0,
            HelloKind::Reply => 1,
            HelloKind::Beat => 2,
        };
        let flags = u8::from(self.away && self.kind == HelloKind::Beat);
        let mut out = Vec::with_capacity(160);
        out.extend_from_slice(HELLO_MAGIC);
        out.extend_from_slice(&[HELLO_FORMAT, kind, flags]);
        for (k, v) in self.announcement.txt() {
            out.extend_from_slice(k.as_bytes());
            out.push(b'=');
            out.extend_from_slice(v.as_bytes());
            out.push(b'\n');
        }
        debug_assert!(out.len() <= MAX_HELLO_BYTES);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, AnnounceError> {
        if bytes.len() > MAX_HELLO_BYTES || bytes.len() < 7 || &bytes[..4] != HELLO_MAGIC {
            return Err(AnnounceError::NotOurs);
        }
        if bytes[4] != HELLO_FORMAT {
            return Err(AnnounceError::NotOurs);
        }
        let kind = match bytes[5] {
            0 => HelloKind::Probe,
            1 => HelloKind::Reply,
            2 => HelloKind::Beat,
            _ => return Err(AnnounceError::NotOurs),
        };
        let away = kind == HelloKind::Beat && bytes[6] & 1 == 1;
        let body = std::str::from_utf8(&bytes[7..]).map_err(|_| AnnounceError::NotOurs)?;
        let fields: Vec<(&str, &str)> = body
            .split('\n')
            .filter(|l| !l.is_empty())
            .filter_map(|l| l.split_once('='))
            .collect();
        let announcement =
            Announcement::from_txt(|k| fields.iter().find(|(key, _)| *key == k).map(|(_, v)| *v))?;
        Ok(Self {
            kind,
            away,
            announcement,
        })
    }
}

/// Drop control characters, trim, and cut to [`MAX_NAME_BYTES`] on a
/// character boundary.
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).collect();
    let mut out = String::new();
    for c in cleaned.trim().chars() {
        if out.len() + c.len_utf8() > MAX_NAME_BYTES {
            break;
        }
        out.push(c);
    }
    out.trim_end().to_owned()
}

fn is_avatar_hash(s: &str) -> bool {
    s.len() == AVATAR_HASH_LEN
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex_key(s: &str) -> Option<[u8; KEY_LEN]> {
    if s.len() != 2 * KEY_LEN || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; KEY_LEN];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use std::collections::HashMap;

    fn ann(name: &str) -> Announcement {
        Announcement::new(
            Identity::generate().unwrap().public(),
            name,
            Some("0123456789abcdef".into()),
            3,
        )
    }

    #[test]
    fn txt_round_trip() {
        let a = ann("Somchai");
        let map: HashMap<_, _> = a.txt().into_iter().collect();
        let back = Announcement::from_txt(|k| map.get(k).map(String::as_str)).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn txt_carries_only_the_five_allowed_fields() {
        let keys: Vec<_> = ann("x").txt().into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["v", "pk", "nm", "pv", "av"]);
    }

    #[test]
    fn hello_round_trip_and_away_only_in_beats() {
        let a = ann("วิทยา");
        for kind in [HelloKind::Probe, HelloKind::Reply, HelloKind::Beat] {
            let h = Hello {
                kind,
                away: true,
                announcement: a.clone(),
            };
            let back = Hello::decode(&h.encode()).unwrap();
            assert_eq!(back.kind, kind);
            assert_eq!(back.announcement, a);
            assert_eq!(back.away, kind == HelloKind::Beat);
        }
    }

    #[test]
    fn longest_hello_fits_the_limit() {
        let a = ann(&"ก".repeat(200));
        assert!(a.name.len() <= MAX_NAME_BYTES);
        let h = Hello {
            kind: HelloKind::Beat,
            away: true,
            announcement: a,
        };
        assert!(h.encode().len() <= MAX_HELLO_BYTES);
    }

    #[test]
    fn junk_is_rejected() {
        assert_eq!(Hello::decode(b"hello"), Err(AnnounceError::NotOurs));
        assert_eq!(
            Hello::decode(&[b'M', b'M', b'H', b'I', 9, 0, 0]),
            Err(AnnounceError::NotOurs)
        );
        assert_eq!(
            Hello::decode(&vec![0u8; MAX_HELLO_BYTES + 1]),
            Err(AnnounceError::NotOurs)
        );
        let mut bad = Hello {
            kind: HelloKind::Probe,
            away: false,
            announcement: ann("a"),
        }
        .encode();
        bad.extend_from_slice(b"pk=zz\n");
        // A second `pk` is ignored (first wins), so still valid...
        assert!(Hello::decode(&bad).is_ok());
        // ...but a bad first one is not.
        let txt = "v=1\npk=zz\nnm=a\npv=1\n";
        let mut pkt = b"MMHI\x01\x00\x00".to_vec();
        pkt.extend_from_slice(txt.as_bytes());
        assert_eq!(Hello::decode(&pkt), Err(AnnounceError::Invalid("pk")));
    }

    #[test]
    fn bad_avatar_hash_is_rejected() {
        let a = ann("a");
        let mut map: HashMap<_, _> = a.txt().into_iter().collect();
        map.insert("av", "../../etc/passwd".into());
        let err = Announcement::from_txt(|k| map.get(k).map(String::as_str)).unwrap_err();
        assert_eq!(err, AnnounceError::Invalid("av"));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  a\u{7}b\nc  "), "abc");
        assert_eq!(clean_name(&"x".repeat(100)).len(), MAX_NAME_BYTES);
    }

    #[test]
    fn instance_name_is_a_key_prefix() {
        let a = ann("a");
        assert_eq!(a.instance_name().len(), 32);
        assert!(hex(a.key.as_bytes()).starts_with(&a.instance_name()));
    }
}
