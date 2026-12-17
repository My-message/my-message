//! Message ids (ULID) and what travels inside the encrypted channel.
//!
//! Each channel message is one CBOR map with a `type` field. Types this build
//! does not know decode as [`Wire::Unknown`] and are ignored, so newer peers
//! can add types without breaking older ones.

use crate::db::MessageId;
use crate::transfer::ManifestEntry;
use crate::transfer::manifest::MAX_ENTRIES;
use crate::transfer::path::MAX_PATH_BYTES;
use serde::{Deserialize, Serialize};

/// Longest chat message, in UTF-8 bytes.
pub const MAX_BODY_BYTES: usize = 32 * 1024;
/// Most ids in one read receipt.
pub const MAX_READ_IDS: usize = 1000;
/// Longest quoted text a reply carries, in characters (`…` added when cut).
pub const MAX_QUOTE_CHARS: usize = 200;
/// Longest quoted text accepted, in bytes: 200 characters of up to 4 bytes.
pub const MAX_QUOTE_BYTES: usize = 800;

/// The reactions this build offers and shows, in picker order. Others that
/// arrive (from a newer build) are ignored.
pub const REACTION_EMOJI: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];
/// Longest reaction accepted, in bytes.
pub const MAX_REACTION_BYTES: usize = 32;

/// What a reply answers, as the sender sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub id: [u8; 16],
    /// The quoted message was written by the sender of the reply.
    pub mine: bool,
    /// The start of the quoted message, shown when the receiver no longer
    /// has it.
    pub text: String,
}

/// A new ULID: 48-bit millisecond time, then 80 random bits. Sorts by time.
pub fn new_message_id(now_ms: i64) -> MessageId {
    let mut id = [0u8; 16];
    let t = (now_ms.max(0) as u64).to_be_bytes();
    id[..6].copy_from_slice(&t[2..]);
    getrandom::fill(&mut id[6..]).expect("OS random number generator");
    MessageId(id)
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl MessageId {
    /// The 26-character ULID text form, for the UI.
    pub fn to_ulid_string(&self) -> String {
        let v = u128::from_be_bytes(self.0);
        (0..26)
            .rev()
            .map(|i| CROCKFORD[((v >> (i * 5)) & 31) as usize] as char)
            .collect()
    }

    pub fn from_ulid_string(s: &str) -> Option<Self> {
        if s.len() != 26 {
            return None;
        }
        let mut v: u128 = 0;
        for c in s.bytes() {
            let d = CROCKFORD
                .iter()
                .position(|x| *x == c.to_ascii_uppercase())?;
            v = v.checked_mul(32)? | d as u128;
        }
        Some(Self(v.to_be_bytes()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Wire {
    Msg {
        id: [u8; 16],
        created_at: i64,
        body: String,
        /// Sent by the away auto-reply. Never answered automatically, so two
        /// people away cannot reply to each other forever. Left out when
        /// false: ordinary messages encode exactly as before, and builds
        /// without the field read an auto-reply as an ordinary message.
        #[serde(default, skip_serializing_if = "is_false")]
        auto: bool,
        /// The message this one answers. Left out when it answers nothing,
        /// for the same reason as `auto`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply: Option<Quote>,
    },
    AckDelivered {
        id: [u8; 16],
    },
    AckRead {
        ids: Vec<[u8; 16]>,
    },
    /// Burn-after-read: never written to the database on either side.
    Secret {
        id: [u8; 16],
        created_at: i64,
        body: String,
    },
    SecretOpened {
        id: [u8; 16],
    },
    /// "Send me your signed profile."
    ProfileGet,
    Profile {
        name: String,
        department: String,
        avatar: Option<[u8; 32]>,
        version: u32,
        #[serde(with = "serde_bytes")]
        signature: Vec<u8>,
    },
    /// "Send me the avatar with this hash."
    AvatarGet {
        hash: [u8; 32],
    },
    Avatar {
        hash: [u8; 32],
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    /// "I would like to send you these files." Nothing is written on the
    /// receiver's disk until it accepts.
    FileOffer {
        id: [u8; 16],
        entries: Vec<ManifestEntry>,
    },
    FileAccept {
        id: [u8; 16],
    },
    /// `reason` is a [`crate::transfer::RejectReason`] code.
    FileReject {
        id: [u8; 16],
        reason: u8,
    },
    FilePause {
        id: [u8; 16],
    },
    FileResume {
        id: [u8; 16],
    },
    FileCancel {
        id: [u8; 16],
    },
    /// The sender's reaction to message `id` (theirs or ours), replacing any
    /// earlier one; empty when they took it back. Only the latest state is
    /// sent.
    React {
        id: [u8; 16],
        emoji: String,
    },
    /// The sender changed the text of their message `id` at `at` (ms, by
    /// their clock). Only the latest edit is sent.
    Edit {
        id: [u8; 16],
        body: String,
        at: i64,
    },
    /// The sender took back their message `id` at `at`. Final.
    Unsend {
        id: [u8; 16],
        at: i64,
    },
    /// The sender is typing to us (repeated while they type) or stopped.
    /// Live only: never stored or queued.
    Typing {
        typing: bool,
    },
    /// A type from a newer build.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WireError {
    #[error("malformed message: {0}")]
    Malformed(String),
    #[error("message body too long")]
    TooLong,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Wire {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        ciborium::into_writer(self, &mut out).expect("encoding to memory");
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let w: Wire =
            ciborium::from_reader(bytes).map_err(|e| WireError::Malformed(e.to_string()))?;
        match &w {
            Wire::Msg { body, .. } | Wire::Secret { body, .. } | Wire::Edit { body, .. }
                if body.len() > MAX_BODY_BYTES =>
            {
                Err(WireError::TooLong)
            }
            Wire::Edit { body, .. } if body.trim().is_empty() => {
                Err(WireError::Malformed("empty edit".into()))
            }
            Wire::Msg { reply: Some(q), .. } if q.text.len() > MAX_QUOTE_BYTES => {
                Err(WireError::TooLong)
            }
            Wire::AckRead { ids } if ids.len() > MAX_READ_IDS => Err(WireError::TooLong),
            Wire::React { emoji, .. } if emoji.len() > MAX_REACTION_BYTES => {
                Err(WireError::TooLong)
            }
            Wire::FileOffer { entries, .. }
                if entries.len() > MAX_ENTRIES
                    || entries.iter().any(|e| e.path.len() > MAX_PATH_BYTES) =>
            {
                Err(WireError::TooLong)
            }
            Wire::Avatar { data, .. } if data.len() > crate::profile::avatar::MAX_AVATAR_BYTES => {
                Err(WireError::TooLong)
            }
            Wire::Profile {
                name,
                department,
                signature,
                ..
            } if name.len() > 256 || department.len() > 256 || signature.len() != 64 => {
                Err(WireError::Malformed("profile".into()))
            }
            _ => Ok(w),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulids_sort_by_time_and_are_unique() {
        let a = new_message_id(1_000);
        let b = new_message_id(2_000);
        assert!(a.0 < b.0);
        assert_ne!(new_message_id(5).0, new_message_id(5).0);
        let s = a.to_ulid_string();
        assert_eq!(s.len(), 26);
        assert_eq!(MessageId::from_ulid_string(&s), Some(a));
        assert_eq!(MessageId::from_ulid_string(&s.to_lowercase()), Some(a));
        assert_eq!(MessageId::from_ulid_string("not a ulid"), None);
    }

    #[test]
    fn every_type_round_trips_with_a_type_field() {
        let all = [
            Wire::Msg {
                id: [1; 16],
                created_at: 7,
                body: "สวัสดี".into(),
                auto: false,
                reply: None,
            },
            Wire::Msg {
                id: [1; 16],
                created_at: 7,
                body: "ไม่อยู่".into(),
                auto: true,
                reply: None,
            },
            Wire::AckDelivered { id: [2; 16] },
            Wire::AckRead {
                ids: vec![[3; 16], [4; 16]],
            },
            Wire::Secret {
                id: [5; 16],
                created_at: 9,
                body: "ลับ".into(),
            },
            Wire::SecretOpened { id: [6; 16] },
            Wire::ProfileGet,
            Wire::Profile {
                name: "ธนา".into(),
                department: "IT".into(),
                avatar: Some([7; 32]),
                version: 3,
                signature: vec![8; 64],
            },
            Wire::FileOffer {
                id: [1; 16],
                entries: vec![ManifestEntry {
                    path: "a/b.txt".into(),
                    size: 5,
                    hash: [2; 32],
                }],
            },
            Wire::FileAccept { id: [1; 16] },
            Wire::FileReject {
                id: [1; 16],
                reason: 1,
            },
            Wire::FilePause { id: [1; 16] },
            Wire::FileResume { id: [1; 16] },
            Wire::FileCancel { id: [1; 16] },
            Wire::AvatarGet { hash: [9; 32] },
            Wire::Avatar {
                hash: [9; 32],
                data: vec![1, 2, 3],
            },
            Wire::React {
                id: [1; 16],
                emoji: "👍".into(),
            },
            Wire::React {
                id: [1; 16],
                emoji: String::new(),
            },
            Wire::Typing { typing: true },
            Wire::Typing { typing: false },
            Wire::Edit {
                id: [1; 16],
                body: "ประชุม 15.00".into(),
                at: 9,
            },
            Wire::Unsend {
                id: [1; 16],
                at: 10,
            },
        ];
        for w in all {
            let bytes = w.encode();
            assert!(bytes.windows(4).any(|x| x == b"type"));
            assert_eq!(Wire::decode(&bytes).unwrap(), w);
        }
    }

    #[test]
    fn avatar_data_travels_as_a_byte_string() {
        let w = Wire::Avatar {
            hash: [0; 32],
            data: vec![0xaa; 1000],
        };
        // A CBOR byte string: ~1 KB, not ~2 KB of integers.
        assert!(w.encode().len() < 1200);
    }

    #[test]
    fn unknown_types_from_newer_builds_are_ignored() {
        #[derive(Serialize)]
        struct Future {
            r#type: &'static str,
            something: u32,
        }
        let mut bytes = Vec::new();
        ciborium::into_writer(
            &Future {
                r#type: "file_offer_v9",
                something: 1,
            },
            &mut bytes,
        )
        .unwrap();
        assert_eq!(Wire::decode(&bytes).unwrap(), Wire::Unknown);
    }

    /// A message as builds before auto-replies wrote it.
    #[derive(Serialize)]
    struct OldMsg {
        r#type: &'static str,
        id: [u8; 16],
        created_at: i64,
        body: &'static str,
    }

    #[test]
    fn messages_from_older_builds_are_not_auto_replies() {
        let mut bytes = Vec::new();
        let old = OldMsg {
            r#type: "msg",
            id: [7; 16],
            created_at: 5,
            body: "สวัสดี",
        };
        ciborium::into_writer(&old, &mut bytes).unwrap();
        assert_eq!(
            Wire::decode(&bytes).unwrap(),
            Wire::Msg {
                id: [7; 16],
                created_at: 5,
                body: "สวัสดี".into(),
                auto: false,
                reply: None,
            }
        );
        // And an ordinary message is the same bytes it always was, so older
        // builds read it as before.
        let now = Wire::Msg {
            id: [7; 16],
            created_at: 5,
            body: "สวัสดี".into(),
            auto: false,
            reply: None,
        };
        assert_eq!(now.encode(), bytes);
    }

    #[test]
    fn replies_round_trip_and_long_quotes_are_rejected() {
        let reply = |text: String| Wire::Msg {
            id: [8; 16],
            created_at: 6,
            body: "ส่งแล้วครับ".into(),
            auto: false,
            reply: Some(Quote {
                id: [7; 16],
                mine: false,
                text,
            }),
        };
        let ok = reply("ก".repeat(MAX_QUOTE_CHARS));
        assert_eq!(Wire::decode(&ok.encode()).unwrap(), ok);
        assert!(matches!(
            Wire::decode(&reply("x".repeat(MAX_QUOTE_BYTES + 1)).encode()),
            Err(WireError::TooLong)
        ));
    }

    #[test]
    fn reactions_are_a_capability_and_long_ones_are_rejected() {
        use crate::channel::Capabilities;
        assert!(Capabilities::ALL.contains(Capabilities::REACTIONS));
        assert!(Capabilities::ALL.contains(Capabilities::TYPING));
        assert!(Capabilities::ALL.contains(Capabilities::EDITS));
        assert!(REACTION_EMOJI.iter().all(|e| e.len() <= MAX_REACTION_BYTES));
        let long = Wire::React {
            id: [1; 16],
            emoji: "x".repeat(MAX_REACTION_BYTES + 1),
        };
        assert_eq!(Wire::decode(&long.encode()), Err(WireError::TooLong));
    }

    #[test]
    fn empty_or_long_edits_are_rejected() {
        let edit = |body: String| Wire::Edit {
            id: [1; 16],
            body,
            at: 1,
        };
        assert!(matches!(
            Wire::decode(&edit(" \n".into()).encode()),
            Err(WireError::Malformed(_))
        ));
        assert_eq!(
            Wire::decode(&edit("x".repeat(MAX_BODY_BYTES + 1)).encode()),
            Err(WireError::TooLong)
        );
    }

    #[test]
    fn junk_and_oversized_bodies_are_rejected() {
        assert!(matches!(
            Wire::decode(b"\xff\x00"),
            Err(WireError::Malformed(_))
        ));
        let big = Wire::Msg {
            id: [0; 16],
            created_at: 0,
            body: "x".repeat(MAX_BODY_BYTES + 1),
            auto: false,
            reply: None,
        };
        assert_eq!(Wire::decode(&big.encode()), Err(WireError::TooLong));
    }
}
