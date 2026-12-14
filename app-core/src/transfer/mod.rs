//! File and folder transfer: names that cannot escape the destination,
//! the manifest, and writing what arrives. Orchestration (consent, the data
//! connection, resume) lives in `messaging`.
//!
//! The data travels on its own Noise channel, opened by the sender after the
//! receiver accepted, so a large file never holds up chat messages. The
//! handshake payload names the transfer (see `channel::payload`).

pub mod incoming;
pub mod manifest;
pub mod path;

pub use incoming::{CHUNK_SIZE, Incoming, IncomingError};
pub use manifest::{ManifestEntry, ManifestError, total_size};

use serde::{Deserialize, Serialize};

/// Most offers from one person waiting for an answer.
pub const MAX_PENDING_PER_PEER: usize = 5;

/// Identifies one transfer (a ULID, like message ids).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransferId(pub [u8; 16]);

impl TransferId {
    pub fn random() -> Self {
        Self(crate::messaging::new_message_id(crate::db::now_ms()).0)
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// Why an offer was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejectReason {
    /// The receiver pressed "ปฏิเสธ".
    Declined,
    /// Too many offers from this sender are already waiting.
    Busy,
    /// A file name would land outside the destination folder.
    BadName,
    /// A reason from a newer build.
    Other,
}

impl RejectReason {
    pub fn code(self) -> u8 {
        match self {
            Self::Declined => 0,
            Self::Busy => 1,
            Self::BadName => 2,
            Self::Other => 255,
        }
    }

    pub fn from_code(c: u8) -> Self {
        match c {
            0 => Self::Declined,
            1 => Self::Busy,
            2 => Self::BadName,
            _ => Self::Other,
        }
    }
}

/// Why a transfer stopped without completing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailReason {
    /// A received file did not match the BLAKE3 in the offer.
    HashMismatch,
    /// Could not read the source or write the destination.
    Disk,
    /// The other side broke the protocol.
    Protocol,
    /// The connection did not come back within the resume window.
    TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    /// Offered; waiting for the receiver to accept or decline.
    Offered,
    /// Accepted; data is moving, or will once the connection is back.
    Active,
    Paused,
    Done,
    Rejected(RejectReason),
    Failed(FailReason),
    Cancelled,
}

impl TransferStatus {
    /// Whether nothing more will happen to the transfer.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Rejected(_) | Self::Failed(_) | Self::Cancelled
        )
    }

    /// Stored in the `transfers.status` column.
    pub fn code(self) -> u8 {
        match self {
            Self::Offered => 0,
            Self::Active => 1,
            Self::Paused => 2,
            Self::Done => 3,
            Self::Rejected(_) => 4,
            Self::Failed(_) => 5,
            Self::Cancelled => 6,
        }
    }
}

/// Messages on a transfer's data channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum DataMsg {
    /// Sender -> receiver, first message: which transfer this connection is for.
    Open { id: [u8; 16] },
    /// Receiver -> sender: start (or continue) from here.
    Resume { entry: u32, offset: u64 },
    Chunk {
        entry: u32,
        offset: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    /// Sender -> receiver: that file is complete; check and place it.
    EntryDone { entry: u32 },
    /// Receiver -> sender: everything checked and placed, or why not.
    Finished { ok: bool, reason: Option<String> },
}

impl DataMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        ciborium::into_writer(self, &mut out).expect("encoding to memory");
        out
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        let m: Self = ciborium::from_reader(b).ok()?;
        match &m {
            Self::Chunk { data, .. } if data.len() > CHUNK_SIZE => None,
            _ => Some(m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_chunk_fits_in_one_channel_message() {
        let m = DataMsg::Chunk {
            entry: 1,
            offset: 2,
            data: vec![0xab; CHUNK_SIZE],
        };
        let b = m.encode();
        assert!(b.len() < CHUNK_SIZE + 64);
        assert!(b.len() <= crate::channel::MAX_MESSAGE_BYTES);
        assert_eq!(DataMsg::decode(&b), Some(m));
    }

    #[test]
    fn oversized_chunks_are_refused() {
        let m = DataMsg::Chunk {
            entry: 0,
            offset: 0,
            data: vec![0; CHUNK_SIZE + 1],
        };
        assert_eq!(DataMsg::decode(&m.encode()), None);
    }
}
