//! The local database: chat history, known people and their trust state,
//! file transfers and settings, in one SQLCipher file.
//!
//! * The database key is 32 random bytes kept in the OS keychain (through the
//!   same [`KeyStore`] as the identity key, under another account), never in
//!   a file next to the database.
//! * The key is given to SQLCipher as a raw key (`x'..'`), so there is no
//!   password KDF on every open: the key is already random.
//! * `secure_delete` is on, so deleted rows (expired history, burned secret
//!   messages) are overwritten instead of left in free pages.
//! * Secret burn-after-read messages never reach this module: there is no
//!   message kind for them here.

use crate::identity::{KEY_LEN, KeyStore, KeychainStore, PublicId, StoreError};
use crate::trust::{Contact, ContactId, KeyChange, TrustState};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

/// Keychain account that holds the database key.
pub const DB_KEY_ACCOUNT: &str = "database-key";

/// The OS keychain entry that holds the database key.
pub fn keychain_store() -> KeychainStore {
    KeychainStore::new("my-message", DB_KEY_ACCOUNT)
}

/// Schema version written to `PRAGMA user_version`.
const SCHEMA_VERSION: i64 = 6;

const MS_PER_DAY: i64 = 86_400_000;

/// How long an outgoing message or file offer may wait for its recipient
/// before it is marked failed.
pub const QUEUE_EXPIRY_MS: i64 = 7 * MS_PER_DAY;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    KeyStore(#[from] StoreError),
    #[error("the database exists but its key is missing from the keychain")]
    KeyMissing,
    #[error("wrong database key, or the file is not a my-message database")]
    WrongKey,
    #[error("database schema {found} is newer than this app ({supported})")]
    TooNew { found: i64, supported: i64 },
    #[error("corrupt row in {0}")]
    Corrupt(&'static str),
    #[error("random number generator failed: {0}")]
    Random(String),
    #[error("retention must be at least one day")]
    BadRetention,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Milliseconds since the Unix epoch, the time unit used in every table.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 16-byte message id (a ULID on the wire).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MessageId(pub [u8; 16]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Outgoing,
    Incoming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageStatus {
    /// Outgoing, not yet acknowledged.
    Sent,
    Delivered,
    Read,
    /// Outgoing, could not be delivered and is no longer retried (waited
    /// too long, or from a version without the queue).
    Failed,
    /// Outgoing, waiting in the queue for the recipient to be reachable.
    Queued,
}

impl MessageStatus {
    fn code(self) -> i64 {
        match self {
            Self::Sent => 0,
            Self::Delivered => 1,
            Self::Read => 2,
            Self::Failed => 3,
            Self::Queued => 4,
        }
    }

    fn from_code(c: i64) -> Option<Self> {
        Some(match c {
            0 => Self::Sent,
            1 => Self::Delivered,
            2 => Self::Read,
            3 => Self::Failed,
            4 => Self::Queued,
            _ => return None,
        })
    }
}

/// One row of the transfer history. A folder or several files is one row:
/// `name` is what the UI shows, `size` the total, `manifest_hash` the BLAKE3
/// of the encoded file list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferRecord {
    pub id: [u8; 16],
    pub contact: ContactId,
    pub outgoing: bool,
    pub name: String,
    pub size: u64,
    pub manifest_hash: [u8; 32],
    pub done_bytes: u64,
    /// [`crate::transfer::TransferStatus::code`].
    pub status: u8,
    pub local_path: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredMessage {
    pub id: MessageId,
    pub contact: ContactId,
    pub direction: Direction,
    pub body: String,
    pub created_at: i64,
    pub status: MessageStatus,
    /// Sent by the away auto-reply (ours or theirs).
    pub auto: bool,
    /// The message this one answers.
    pub reply: Option<StoredQuote>,
    /// Edited or unsent (by its writer), and whether that still has to
    /// reach the contact.
    pub edit: EditInfo,
}

/// How a message was changed after it was sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EditInfo {
    /// When it was last edited or unsent (ms, by its writer's clock).
    pub edited_at: Option<i64>,
    /// Taken back: the body is empty and only "unsent" shows.
    pub unsent: bool,
    /// Ours only: whether the change reached the contact.
    pub change: Change,
}

/// Where our edit or unsend stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Change {
    /// Nothing waiting (or not ours).
    #[default]
    None,
    /// Waiting to be sent.
    Pending,
    /// The contact's app is too old for it: they still see the original.
    Refused,
}

impl Change {
    fn code(self) -> i64 {
        match self {
            Change::None => 0,
            Change::Pending => 1,
            Change::Refused => 2,
        }
    }

    fn from_code(c: i64) -> Option<Self> {
        Some(match c {
            0 => Change::None,
            1 => Change::Pending,
            2 => Change::Refused,
            _ => return None,
        })
    }
}

/// What a reply answers, as this device sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredQuote {
    pub id: MessageId,
    /// The quoted message is ours (we wrote it).
    pub mine: bool,
    /// The start of the quoted message, as the reply carried it.
    pub text: String,
}

/// The reactions shown under one message: ours and the contact's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reactions {
    pub mine: Option<String>,
    pub theirs: Option<String>,
}

/// State of a file offer waiting for an offline recipient.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutboxStatus {
    Waiting,
    /// A source file was moved, deleted or changed before it could be offered.
    SourceGone,
    /// Waited longer than [`QUEUE_EXPIRY_MS`].
    Expired,
}

impl OutboxStatus {
    fn code(self) -> i64 {
        match self {
            Self::Waiting => 0,
            Self::SourceGone => 1,
            Self::Expired => 2,
        }
    }

    fn from_code(c: i64) -> Option<Self> {
        Some(match c {
            0 => Self::Waiting,
            1 => Self::SourceGone,
            2 => Self::Expired,
            _ => return None,
        })
    }
}

/// One file the user chose, as it was when queued, so a change before
/// sending can be noticed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutboxSource {
    pub path: String,
    pub size: u64,
    pub mtime_ms: i64,
}

/// A file offer waiting for its recipient: what the user picked (files and
/// folders, as picked) and every file inside them, with size and time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxFile {
    pub id: [u8; 16],
    pub contact: ContactId,
    pub picked: Vec<String>,
    pub files: Vec<OutboxSource>,
    pub created_at: i64,
    pub status: OutboxStatus,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct OutboxSources {
    picked: Vec<String>,
    files: Vec<OutboxSource>,
}

pub struct Database {
    conn: Connection,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database").finish_non_exhaustive()
    }
}

impl Database {
    /// Open the database at `path`, taking its key from `keys` (creating both
    /// on first launch).
    ///
    /// If the file exists but the keychain has no key, this fails with
    /// [`DbError::KeyMissing`] rather than starting over, so a broken keychain
    /// never silently throws the history away.
    pub fn open(path: &Path, keys: &dyn KeyStore) -> Result<Self, DbError> {
        let key = match keys.load()? {
            Some(k) => k,
            None if path.exists() => return Err(DbError::KeyMissing),
            None => {
                let mut k = Zeroizing::new([0u8; KEY_LEN]);
                getrandom::fill(k.as_mut()).map_err(|e| DbError::Random(e.to_string()))?;
                keys.save(&k)?;
                k
            }
        };
        Self::open_with_key(path, &key)
    }

    /// Open with an explicit key. Tests and [`Database::open`] use this.
    pub fn open_with_key(path: &Path, key: &[u8; KEY_LEN]) -> Result<Self, DbError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        let mut hex = Zeroizing::new(String::with_capacity(2 * KEY_LEN));
        for b in key {
            hex.push_str(&format!("{b:02x}"));
        }
        // Raw key: hex digits only, so formatting it into the statement is safe.
        let stmt = Zeroizing::new(format!("PRAGMA key = \"x'{}'\";", hex.as_str()));
        conn.execute_batch(&stmt)?;

        // The first real read tells a wrong key apart from a good one.
        match conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        }) {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::NotADatabase =>
            {
                return Err(DbError::WrongKey);
            }
            Err(e) => return Err(e.into()),
        }

        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA secure_delete = ON;
             PRAGMA journal_mode = WAL;
             PRAGMA cache_size = -32000;",
        )?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), DbError> {
        let found: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found > SCHEMA_VERSION {
            return Err(DbError::TooNew {
                found,
                supported: SCHEMA_VERSION,
            });
        }
        if found < 1 {
            self.conn.execute_batch(SCHEMA_V1)?;
        }
        if found < 2 {
            self.conn.execute_batch(SCHEMA_V2)?;
        }
        if found < 3 {
            self.conn.execute_batch(SCHEMA_V3)?;
        }
        if found < 4 {
            self.conn.execute_batch(SCHEMA_V4)?;
        }
        if found < 5 {
            self.conn.execute_batch(SCHEMA_V5)?;
        }
        if found < 6 {
            self.conn.execute_batch(SCHEMA_V6)?;
        }
        Ok(())
    }

    /// Schema version currently in the file.
    pub fn schema_version(&self) -> Result<i64, DbError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    // ----- peers ---------------------------------------------------------

    /// Insert or update a contact (keyed by its id).
    pub fn save_contact(&self, c: &Contact) -> Result<(), DbError> {
        let (trust, pending, previous) = encode_trust(&c.state);
        self.conn.execute(
            "INSERT INTO peers (id, pk, name, trust, pending_pk, prev_trust, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
               pk = excluded.pk, name = excluded.name, trust = excluded.trust,
               pending_pk = excluded.pending_pk, prev_trust = excluded.prev_trust,
               updated_at = excluded.updated_at",
            params![
                c.id.0 as i64,
                c.key.as_bytes().as_slice(),
                c.name,
                trust,
                pending.as_ref().map(|k| k.as_bytes().as_slice()),
                previous,
                now_ms()
            ],
        )?;
        Ok(())
    }

    /// Every contact, in id order.
    pub fn load_contacts(&self) -> Result<Vec<Contact>, DbError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, pk, name, trust, pending_pk, prev_trust FROM peers ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<Vec<u8>>>(4)?,
                r.get::<_, Option<i64>>(5)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, pk, name, trust, pending, previous) = row?;
            let key = decode_key(&pk)?;
            let state = decode_trust(key, trust, pending.as_deref(), previous)?;
            out.push(Contact {
                id: ContactId(id as u64),
                name,
                key,
                state,
            });
        }
        Ok(out)
    }

    // ----- messages ------------------------------------------------------

    /// Store a message. Returns `false` if a message with this id is already
    /// stored (a duplicate delivery), which is then left unchanged.
    pub fn insert_message(&self, m: &StoredMessage) -> Result<bool, DbError> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO messages
             (id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                m.id.0.as_slice(),
                m.contact.0 as i64,
                m.direction == Direction::Outgoing,
                m.body,
                m.created_at,
                m.status.code(),
                m.auto,
                m.reply.as_ref().map(|q| q.id.0.to_vec()),
                m.reply.as_ref().map(|q| q.mine),
                m.reply.as_ref().map(|q| q.text.as_str())
            ],
        )?;
        if n == 1 && m.reply.is_some() {
            // A reply to a message already unsent here does not show it.
            self.conn.execute(
                "UPDATE messages SET reply_text = ''
                 WHERE id = ?1 AND reply_id IN (SELECT id FROM messages WHERE unsent = 1)",
                params![m.id.0.as_slice()],
            )?;
        }
        Ok(n == 1)
    }

    pub fn set_message_status(&self, id: MessageId, status: MessageStatus) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE messages SET status = ?2 WHERE id = ?1",
            params![id.0.as_slice(), status.code()],
        )?;
        Ok(())
    }

    /// Change an outgoing message's status only if it is still `from`.
    /// Returns whether it changed, so a racing cancel or ack wins.
    pub fn move_status(
        &self,
        id: MessageId,
        from: MessageStatus,
        to: MessageStatus,
    ) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE messages SET status = ?3 WHERE id = ?1 AND outgoing = 1 AND status = ?2",
            params![id.0.as_slice(), from.code(), to.code()],
        )? == 1)
    }

    /// Apply a receipt from `contact` to one of our outgoing messages. Only
    /// moves forward (sent -> delivered -> read). A failed or queued message
    /// that the peer did get moves too: the ack can arrive after a dropped
    /// connection put the message back in the queue. Returns whether the
    /// status changed.
    pub fn apply_receipt(
        &self,
        id: MessageId,
        contact: ContactId,
        status: MessageStatus,
    ) -> Result<bool, DbError> {
        let n = self.conn.execute(
            "UPDATE messages SET status = ?3
             WHERE id = ?1 AND peer_id = ?2 AND outgoing = 1
               AND (status < ?3 OR status IN (?4, ?5))",
            params![
                id.0.as_slice(),
                contact.0 as i64,
                status.code(),
                MessageStatus::Failed.code(),
                MessageStatus::Queued.code()
            ],
        )?;
        Ok(n == 1)
    }

    // ----- edits and unsends ------------------------------------------

    /// Change the text of one of our messages that has not left yet
    /// (queued or failed). False if it is not such a message (any more).
    pub fn edit_unsent_body(&self, id: MessageId, body: &str) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE messages SET body = ?2
             WHERE id = ?1 AND outgoing = 1 AND unsent = 0 AND status IN (?3, ?4)",
            params![
                id.0.as_slice(),
                body,
                MessageStatus::Queued.code(),
                MessageStatus::Failed.code()
            ],
        )? == 1)
    }

    /// We edited our sent message `id` at `at`: keep the new text, to be
    /// sent. False if it is not ours or was unsent.
    pub fn set_my_edit(&self, id: MessageId, body: &str, at: i64) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE messages SET body = ?2, edited_at = ?3, change_state = 1
             WHERE id = ?1 AND outgoing = 1 AND unsent = 0",
            params![id.0.as_slice(), body, at],
        )? == 1)
    }

    /// We unsent our message `id` at `at`, to be sent. False if it is not
    /// ours or was unsent already.
    pub fn set_my_unsend(&self, id: MessageId, at: i64) -> Result<bool, DbError> {
        self.unsend(id, at, true, Change::Pending)
    }

    /// The contact edited message `id` at `at`. Applied only to their own
    /// message, not unsent, and newer than the last change; false if not.
    pub fn apply_their_edit(
        &self,
        contact: ContactId,
        id: MessageId,
        body: &str,
        at: i64,
    ) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE messages SET body = ?3, edited_at = ?4
             WHERE id = ?1 AND peer_id = ?2 AND outgoing = 0 AND unsent = 0
               AND (edited_at IS NULL OR edited_at < ?4)",
            params![id.0.as_slice(), contact.0 as i64, body, at],
        )? == 1)
    }

    /// The contact unsent their message `id` at `at` (not older than its
    /// last edit). False if not applied.
    pub fn apply_their_unsend(
        &self,
        contact: ContactId,
        id: MessageId,
        at: i64,
    ) -> Result<bool, DbError> {
        let theirs: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM messages
                 WHERE id = ?1 AND peer_id = ?2 AND outgoing = 0 AND unsent = 0
                   AND (edited_at IS NULL OR edited_at <= ?3)",
                params![id.0.as_slice(), contact.0 as i64, at],
                |r| r.get(0),
            )
            .optional()?;
        if theirs.is_none() {
            return Ok(false);
        }
        self.unsend(id, at, false, Change::None)
    }

    /// Empty message `id` (ours or theirs), drop its reactions and every
    /// quote of it.
    fn unsend(&self, id: MessageId, at: i64, ours: bool, change: Change) -> Result<bool, DbError> {
        let tx = self.conn.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE messages SET body = '', reply_id = NULL, reply_mine = NULL, reply_text = NULL,
                    unsent = 1, edited_at = ?2, change_state = ?4
             WHERE id = ?1 AND outgoing = ?3 AND unsent = 0",
            params![id.0.as_slice(), at, ours, change.code()],
        )?;
        if n == 1 {
            tx.execute(
                "DELETE FROM reactions WHERE message_id = ?1",
                params![id.0.as_slice()],
            )?;
            tx.execute(
                "UPDATE messages SET reply_text = '' WHERE reply_id = ?1",
                params![id.0.as_slice()],
            )?;
        }
        tx.commit()?;
        Ok(n == 1)
    }

    /// Our edits and unsends waiting for `contact`, oldest message first.
    pub fn pending_changes(&self, contact: ContactId) -> Result<Vec<StoredMessage>, DbError> {
        Ok(self
            .conversation(contact)?
            .into_iter()
            .filter(|m| m.edit.change == Change::Pending)
            .collect())
    }

    /// How many of our changes wait to be sent to `contact`.
    pub fn pending_change_count(&self, contact: ContactId) -> Result<u32, DbError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM messages WHERE peer_id = ?1 AND outgoing = 1 AND change_state = 1",
            [contact.0 as i64],
            |r| r.get(0),
        )?)
    }

    /// Our change to `id` made at `at` reached the contact. Still pending
    /// if it was changed again meanwhile.
    pub fn change_sent(&self, id: MessageId, at: Option<i64>) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE messages SET change_state = 0
             WHERE id = ?1 AND change_state = 1 AND edited_at IS ?2",
            params![id.0.as_slice(), at],
        )?;
        Ok(())
    }

    /// The contact's app cannot take our change to `id`.
    pub fn change_refused(&self, id: MessageId) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE messages SET change_state = 2 WHERE id = ?1 AND change_state = 1",
            params![id.0.as_slice()],
        )?;
        Ok(())
    }

    /// Tests: pretend message `id` was written at `at`.
    #[cfg(test)]
    pub fn set_created_at(&self, id: MessageId, at: i64) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE messages SET created_at = ?2 WHERE id = ?1",
            params![id.0.as_slice(), at],
        )?;
        Ok(())
    }

    // ----- outgoing queue ----------------------------------------------

    /// How many messages wait in the queue for `contact`.
    pub fn queued_count(&self, contact: ContactId) -> Result<u32, DbError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM messages WHERE peer_id = ?1 AND outgoing = 1 AND status = ?2",
            params![contact.0 as i64, MessageStatus::Queued.code()],
            |r| r.get::<_, u32>(0),
        )?)
    }

    /// Contacts that have queued messages, waiting file offers or
    /// reactions not yet sent.
    pub fn contacts_with_queue(&self) -> Result<Vec<ContactId>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT peer_id FROM messages WHERE outgoing = 1 AND status = ?1
             UNION
             SELECT peer_id FROM outbox_files WHERE status = ?2
             UNION
             SELECT m.peer_id FROM reactions r JOIN messages m ON m.id = r.message_id
             WHERE r.mine = 1 AND r.pending = 1
             UNION
             SELECT peer_id FROM messages WHERE outgoing = 1 AND change_state = 1
             ORDER BY 1",
        )?;
        let rows = stmt.query_map(
            params![MessageStatus::Queued.code(), OutboxStatus::Waiting.code()],
            |r| r.get::<_, i64>(0),
        )?;
        rows.map(|r| Ok(ContactId(r? as u64))).collect()
    }

    /// The queued messages for `contact`, in the order they were written.
    pub fn queued_messages(&self, contact: ContactId) -> Result<Vec<StoredMessage>, DbError> {
        Ok(self
            .conversation(contact)?
            .into_iter()
            .filter(|m| m.direction == Direction::Outgoing && m.status == MessageStatus::Queued)
            .collect())
    }

    /// Turn queued messages written before `cutoff` (ms) into failed ones.
    /// Returns them, with their new status.
    pub fn expire_queued(&self, cutoff: i64) -> Result<Vec<StoredMessage>, DbError> {
        let ids = {
            let mut stmt = self.conn.prepare(
                "SELECT peer_id FROM messages
                 WHERE outgoing = 1 AND status = ?1 AND created_at < ?2
                 GROUP BY peer_id",
            )?;
            stmt.query_map(params![MessageStatus::Queued.code(), cutoff], |r| {
                r.get::<_, i64>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut out = Vec::new();
        for peer in ids {
            for mut m in self.queued_messages(ContactId(peer as u64))? {
                if m.created_at < cutoff {
                    m.status = MessageStatus::Failed;
                    out.push(m);
                }
            }
        }
        self.conn.execute(
            "UPDATE messages SET status = ?3
             WHERE outgoing = 1 AND status = ?1 AND created_at < ?2",
            params![
                MessageStatus::Queued.code(),
                cutoff,
                MessageStatus::Failed.code()
            ],
        )?;
        Ok(out)
    }

    /// Delete one of our messages, but only while it is still queued.
    /// Returns the contact it was for, or `None` if it was not queued (gone,
    /// already being sent, or not ours).
    pub fn delete_queued(&self, id: MessageId) -> Result<Option<ContactId>, DbError> {
        let peer: Option<i64> = self
            .conn
            .query_row(
                "DELETE FROM messages WHERE id = ?1 AND outgoing = 1 AND status = ?2
                 RETURNING peer_id",
                params![id.0.as_slice(), MessageStatus::Queued.code()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(peer.map(|p| ContactId(p as u64)))
    }

    /// Put a failed message back in the queue, written `now`, so it moves to
    /// the end of the chat and gets a fresh week. Returns the updated message,
    /// or `None` if it was not a failed message of ours.
    pub fn requeue_failed(
        &self,
        id: MessageId,
        now: i64,
    ) -> Result<Option<StoredMessage>, DbError> {
        let peer: Option<i64> = self
            .conn
            .query_row(
                "UPDATE messages SET status = ?3, created_at = ?4
                 WHERE id = ?1 AND outgoing = 1 AND status = ?2
                 RETURNING peer_id",
                params![
                    id.0.as_slice(),
                    MessageStatus::Failed.code(),
                    MessageStatus::Queued.code(),
                    now
                ],
                |r| r.get(0),
            )
            .optional()?;
        let Some(peer) = peer else { return Ok(None) };
        Ok(self
            .conversation(ContactId(peer as u64))?
            .into_iter()
            .find(|m| m.id == id))
    }

    /// Remember a file offer for an offline recipient.
    pub fn insert_outbox_file(&self, f: &OutboxFile) -> Result<(), DbError> {
        let sources = serde_json::to_string(&OutboxSources {
            picked: f.picked.clone(),
            files: f.files.clone(),
        })
        .map_err(|_| DbError::Corrupt("outbox_files"))?;
        self.conn.execute(
            "INSERT INTO outbox_files (id, peer_id, sources, created_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                f.id.as_slice(),
                f.contact.0 as i64,
                sources,
                f.created_at,
                f.status.code()
            ],
        )?;
        Ok(())
    }

    /// Every file offer still in the outbox (waiting or failed), oldest first.
    pub fn outbox_files(&self) -> Result<Vec<OutboxFile>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, peer_id, sources, created_at, status FROM outbox_files
             ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, peer, sources, created_at, status) = row?;
            let bad = || DbError::Corrupt("outbox_files");
            let s: OutboxSources = serde_json::from_str(&sources).map_err(|_| bad())?;
            out.push(OutboxFile {
                id: id.try_into().map_err(|_| bad())?,
                contact: ContactId(peer as u64),
                picked: s.picked,
                files: s.files,
                created_at,
                status: OutboxStatus::from_code(status).ok_or_else(bad)?,
            });
        }
        Ok(out)
    }

    /// How many file offers wait for `contact`.
    pub fn waiting_files_count(&self, contact: ContactId) -> Result<u32, DbError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM outbox_files WHERE peer_id = ?1 AND status = ?2",
            params![contact.0 as i64, OutboxStatus::Waiting.code()],
            |r| r.get::<_, u32>(0),
        )?)
    }

    /// Change a file offer's status; returns whether it existed.
    pub fn set_outbox_status(&self, id: [u8; 16], status: OutboxStatus) -> Result<bool, DbError> {
        Ok(self.conn.execute(
            "UPDATE outbox_files SET status = ?2 WHERE id = ?1",
            params![id.as_slice(), status.code()],
        )? == 1)
    }

    /// Forget a file offer (sent, or cancelled by the user); returns whether
    /// it existed.
    pub fn delete_outbox_file(&self, id: [u8; 16]) -> Result<bool, DbError> {
        Ok(self
            .conn
            .execute("DELETE FROM outbox_files WHERE id = ?1", [id.as_slice()])?
            == 1)
    }

    /// Mark waiting file offers created before `cutoff` (ms) as expired;
    /// returns how many.
    pub fn expire_outbox_files(&self, cutoff: i64) -> Result<usize, DbError> {
        Ok(self.conn.execute(
            "UPDATE outbox_files SET status = ?3 WHERE status = ?1 AND created_at < ?2",
            params![
                OutboxStatus::Waiting.code(),
                cutoff,
                OutboxStatus::Expired.code()
            ],
        )?)
    }

    /// Mark every unread incoming message from `contact` as read and return
    /// their ids (for the read receipt).
    pub fn mark_incoming_read(&self, contact: ContactId) -> Result<Vec<MessageId>, DbError> {
        let ids = {
            let mut stmt = self.conn.prepare(
                "SELECT id FROM messages
                 WHERE peer_id = ?1 AND outgoing = 0 AND status = ?2
                 ORDER BY created_at, id",
            )?;
            stmt.query_map(
                params![contact.0 as i64, MessageStatus::Delivered.code()],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .map(|r| {
                r.map_err(DbError::from).and_then(|b| {
                    b.try_into()
                        .map(MessageId)
                        .map_err(|_| DbError::Corrupt("messages"))
                })
            })
            .collect::<Result<Vec<_>, _>>()?
        };
        self.conn.execute(
            "UPDATE messages SET status = ?3
             WHERE peer_id = ?1 AND outgoing = 0 AND status = ?2",
            params![
                contact.0 as i64,
                MessageStatus::Delivered.code(),
                MessageStatus::Read.code()
            ],
        )?;
        Ok(ids)
    }

    /// Test helper: does any text or blob column of any table contain
    /// `needle`? Used to prove secret messages never reach the database.
    #[cfg(test)]
    pub(crate) fn contains_anywhere(&self, needle: &str) -> bool {
        let tables: Vec<String> = self
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        tables.iter().any(|t| {
            let mut stmt = self
                .conn
                .prepare(&format!("SELECT * FROM \"{t}\""))
                .unwrap();
            let cols = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    let hit = match row.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                            b.windows(needle.len()).any(|w| w == needle.as_bytes())
                        }
                        _ => false,
                    };
                    if hit {
                        return true;
                    }
                }
            }
            false
        })
    }

    /// One message, whichever conversation it is in, if it is stored.
    pub fn message(&self, id: MessageId) -> Result<Option<StoredMessage>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text,
                    edited_at, unsent, change_state FROM messages
             WHERE id = ?1",
        )?;
        let mut rows = stmt.query_map(params![id.0.as_slice()], message_row)?;
        rows.next().map(|r| stored_message(r?)).transpose()
    }

    // ----- reactions ---------------------------------------------------

    /// Set our reaction to `id` (`None` takes it back), to be sent: the row
    /// stays pending until [`Database::reaction_sent`]. A taken-back
    /// reaction is kept as NULL until the contact has been told.
    pub fn set_my_reaction(&self, id: MessageId, emoji: Option<&str>) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO reactions (message_id, mine, emoji, pending) VALUES (?1, 1, ?2, 1)
             ON CONFLICT (message_id, mine) DO UPDATE SET emoji = excluded.emoji, pending = 1",
            params![id.0.as_slice(), emoji],
        )?;
        Ok(())
    }

    /// The contact's reaction to `id` arrived (`None`: they took it back).
    pub fn set_their_reaction(&self, id: MessageId, emoji: Option<&str>) -> Result<(), DbError> {
        match emoji {
            Some(e) => self.conn.execute(
                "INSERT INTO reactions (message_id, mine, emoji) VALUES (?1, 0, ?2)
                 ON CONFLICT (message_id, mine) DO UPDATE SET emoji = excluded.emoji",
                params![id.0.as_slice(), e],
            )?,
            None => self.conn.execute(
                "DELETE FROM reactions WHERE message_id = ?1 AND mine = 0",
                params![id.0.as_slice()],
            )?,
        };
        Ok(())
    }

    /// The reactions shown in the conversation with `contact`, by message.
    pub fn reactions(
        &self,
        contact: ContactId,
    ) -> Result<std::collections::HashMap<MessageId, Reactions>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT r.message_id, r.mine, r.emoji FROM reactions r
             JOIN messages m ON m.id = r.message_id
             WHERE m.peer_id = ?1 AND r.emoji IS NOT NULL",
        )?;
        let rows = stmt.query_map([contact.0 as i64], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = std::collections::HashMap::<MessageId, Reactions>::new();
        for row in rows {
            let (id, mine, emoji) = row?;
            let id = MessageId(id.try_into().map_err(|_| DbError::Corrupt("reactions"))?);
            let e = out.entry(id).or_default();
            if mine {
                e.mine = Some(emoji);
            } else {
                e.theirs = Some(emoji);
            }
        }
        Ok(out)
    }

    /// Our reactions not yet sent to `contact`: message and latest state.
    pub fn pending_reactions(
        &self,
        contact: ContactId,
    ) -> Result<Vec<(MessageId, Option<String>)>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT r.message_id, r.emoji FROM reactions r
             JOIN messages m ON m.id = r.message_id
             WHERE m.peer_id = ?1 AND r.mine = 1 AND r.pending = 1
             ORDER BY m.created_at, m.id",
        )?;
        let rows = stmt.query_map([contact.0 as i64], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?))
        })?;
        rows.map(|row| {
            let (id, emoji) = row?;
            Ok((
                MessageId(id.try_into().map_err(|_| DbError::Corrupt("reactions"))?),
                emoji,
            ))
        })
        .collect()
    }

    /// How many of our reactions wait to be sent to `contact`.
    pub fn pending_reaction_count(&self, contact: ContactId) -> Result<u32, DbError> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM reactions r JOIN messages m ON m.id = r.message_id
             WHERE m.peer_id = ?1 AND r.mine = 1 AND r.pending = 1",
            [contact.0 as i64],
            |r| r.get(0),
        )?)
    }

    /// Our reaction to `id` went out as `emoji`. Still pending if it was
    /// changed meanwhile (the newer one goes out next); forgotten if it was
    /// a taken-back reaction.
    pub fn reaction_sent(&self, id: MessageId, emoji: Option<&str>) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE reactions SET pending = 0 WHERE message_id = ?1 AND mine = 1 AND emoji IS ?2",
            params![id.0.as_slice(), emoji],
        )?;
        self.conn.execute(
            "DELETE FROM reactions
             WHERE message_id = ?1 AND mine = 1 AND emoji IS NULL AND pending = 0",
            params![id.0.as_slice()],
        )?;
        Ok(())
    }

    /// Forget our reaction to `id` (the contact cannot receive it).
    pub fn drop_my_reaction(&self, id: MessageId) -> Result<(), DbError> {
        self.conn.execute(
            "DELETE FROM reactions WHERE message_id = ?1 AND mine = 1",
            params![id.0.as_slice()],
        )?;
        Ok(())
    }

    /// One message of the conversation with `contact`, if it is stored.
    pub fn message_in(
        &self,
        contact: ContactId,
        id: MessageId,
    ) -> Result<Option<StoredMessage>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text,
                    edited_at, unsent, change_state FROM messages
             WHERE id = ?1 AND peer_id = ?2",
        )?;
        let mut rows = stmt.query_map(params![id.0.as_slice(), contact.0 as i64], message_row)?;
        rows.next().map(|r| stored_message(r?)).transpose()
    }

    /// The conversation with one contact, oldest first. Messages with the
    /// same timestamp keep their id order (ULIDs sort by time too).
    pub fn conversation(&self, contact: ContactId) -> Result<Vec<StoredMessage>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text,
                    edited_at, unsent, change_state FROM messages
             WHERE peer_id = ?1 ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([contact.0 as i64], message_row)?;
        rows.map(|r| stored_message(r?)).collect()
    }

    /// Messages whose body contains `needle`, newest first, at most `limit`.
    /// ASCII letters match either case; everything else, Thai included,
    /// must match exactly, anywhere in the body (Thai has no spaces between
    /// words, so word-based full-text search would miss most of it).
    /// `instr` takes the needle literally: `%` and `_` are not wildcards.
    pub fn search_messages(
        &self,
        needle: &str,
        contact: Option<ContactId>,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, DbError> {
        if needle.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        // Lowering every body costs about twice the scan, so only do it when
        // the needle has a letter that has a case.
        let sql = if needle.bytes().any(|b| b.is_ascii_alphabetic()) {
            "SELECT id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text,
                    edited_at, unsent, change_state FROM messages
             WHERE instr(lower(body), lower(?1)) > 0 AND (?2 IS NULL OR peer_id = ?2) AND unsent = 0
             ORDER BY created_at DESC, id DESC LIMIT ?3"
        } else {
            "SELECT id, peer_id, outgoing, body, created_at, status, auto, reply_id, reply_mine, reply_text,
                    edited_at, unsent, change_state FROM messages
             WHERE instr(body, ?1) > 0 AND (?2 IS NULL OR peer_id = ?2) AND unsent = 0
             ORDER BY created_at DESC, id DESC LIMIT ?3"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(
            params![
                needle,
                contact.map(|c| c.0 as i64),
                i64::try_from(limit).unwrap_or(i64::MAX)
            ],
            message_row,
        )?;
        rows.map(|r| stored_message(r?)).collect()
    }

    // ----- retention -----------------------------------------------------

    /// Days of history to keep, or `None` when automatic deletion is off
    /// (the default).
    /// Per contact: incoming messages not yet read, and the time of the
    /// newest message either way.
    pub fn chat_summaries(&self) -> Result<Vec<(ContactId, u32, i64)>, DbError> {
        let mut st = self.conn.prepare(
            "SELECT peer_id,
                    SUM(CASE WHEN outgoing = 0 AND status < 2 AND unsent = 0 THEN 1 ELSE 0 END),
                    MAX(created_at)
             FROM messages GROUP BY peer_id",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                ContactId(r.get::<_, i64>(0)? as u64),
                r.get::<_, i64>(1)? as u32,
                r.get::<_, i64>(2)?,
            ))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A value from the settings table.
    pub fn setting(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(self
            .conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn remove_setting(&self, key: &str) -> Result<(), DbError> {
        self.conn
            .execute("DELETE FROM settings WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Insert or update one row of the transfer history.
    pub fn save_transfer(&self, t: &TransferRecord) -> Result<(), DbError> {
        self.conn.execute(
            "INSERT INTO transfers (id, peer_id, outgoing, file_name, size, blake3,
                                    done_bytes, status, local_path, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (id) DO UPDATE SET
                done_bytes = excluded.done_bytes, status = excluded.status,
                local_path = excluded.local_path, updated_at = excluded.updated_at",
            params![
                t.id.as_slice(),
                t.contact.0 as i64,
                t.outgoing,
                t.name,
                t.size as i64,
                t.manifest_hash.as_slice(),
                t.done_bytes as i64,
                t.status,
                t.local_path,
                t.created_at,
                t.updated_at
            ],
        )?;
        Ok(())
    }

    /// The transfer history, newest first.
    pub fn transfers(&self) -> Result<Vec<TransferRecord>, DbError> {
        let mut st = self.conn.prepare(
            "SELECT id, peer_id, outgoing, file_name, size, blake3, done_bytes, status,
                    local_path, created_at, updated_at
             FROM transfers ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(TransferRecord {
                id: r.get(0)?,
                contact: ContactId(r.get::<_, i64>(1)? as u64),
                outgoing: r.get(2)?,
                name: r.get(3)?,
                size: r.get::<_, i64>(4)? as u64,
                manifest_hash: r.get(5)?,
                done_bytes: r.get::<_, i64>(6)? as u64,
                status: r.get(7)?,
                local_path: r.get(8)?,
                created_at: r.get(9)?,
                updated_at: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn retention_days(&self) -> Result<Option<u32>, DbError> {
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'retention_days'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match v {
            None => Ok(None),
            Some(s) => s
                .parse()
                .map(Some)
                .map_err(|_| DbError::Corrupt("settings")),
        }
    }

    pub fn set_retention_days(&self, days: Option<u32>) -> Result<(), DbError> {
        match days {
            Some(0) => Err(DbError::BadRetention),
            Some(d) => {
                self.conn.execute(
                    "INSERT INTO settings (key, value) VALUES ('retention_days', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [d.to_string()],
                )?;
                Ok(())
            }
            None => {
                self.conn
                    .execute("DELETE FROM settings WHERE key = 'retention_days'", [])?;
                Ok(())
            }
        }
    }

    /// Delete messages older than the retention setting, measured from
    /// `now` (ms). Returns how many were deleted; 0 when retention is off.
    /// Only this machine's copy is touched.
    pub fn purge_expired(&self, now: i64) -> Result<usize, DbError> {
        let Some(days) = self.retention_days()? else {
            return Ok(0);
        };
        let cutoff = now.saturating_sub(i64::from(days) * MS_PER_DAY);
        let messages = self
            .conn
            .execute("DELETE FROM messages WHERE created_at < ?1", [cutoff])?;
        // File history goes too: it shows in the chat next to the messages.
        let transfers = self
            .conn
            .execute("DELETE FROM transfers WHERE updated_at < ?1", [cutoff])?;
        Ok(messages + transfers)
    }

    /// The cutoff (ms since epoch) before which history is deleted, if
    /// retention is on.
    pub fn retention_cutoff(&self, now: i64) -> Result<Option<i64>, DbError> {
        Ok(self
            .retention_days()?
            .map(|d| now.saturating_sub(i64::from(d) * MS_PER_DAY)))
    }
}

const SCHEMA_V1: &str = "
BEGIN;
CREATE TABLE peers (
    id          INTEGER PRIMARY KEY,
    pk          BLOB    NOT NULL CHECK (length(pk) = 32),
    name        TEXT    NOT NULL,
    trust       INTEGER NOT NULL,           -- 0 new, 1 unverified, 2 verified, 3 key changed
    pending_pk  BLOB    CHECK (pending_pk IS NULL OR length(pending_pk) = 32),
    prev_trust  INTEGER,                    -- state to restore, only while key changed
    profile_ver INTEGER,
    avatar_hash TEXT,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX peers_pk ON peers (pk);

CREATE TABLE messages (
    id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
    peer_id     INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    outgoing    INTEGER NOT NULL,
    body        TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,           -- ms since epoch
    status      INTEGER NOT NULL            -- 0 sent, 1 delivered, 2 read, 3 failed, 4 queued
) WITHOUT ROWID;
CREATE INDEX messages_by_peer ON messages (peer_id, created_at);
CREATE INDEX messages_by_time ON messages (created_at);

CREATE TABLE transfers (
    id             BLOB    PRIMARY KEY CHECK (length(id) = 16),
    peer_id        INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    outgoing       INTEGER NOT NULL,
    file_name      TEXT    NOT NULL,
    size           INTEGER NOT NULL,
    blake3         BLOB    NOT NULL CHECK (length(blake3) = 32),
    done_bytes     INTEGER NOT NULL DEFAULT 0,
    status         INTEGER NOT NULL,
    local_path     TEXT,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

PRAGMA user_version = 1;
COMMIT;
";

/// Version 2: file offers waiting for an offline recipient.
const SCHEMA_V2: &str = "
BEGIN;
CREATE TABLE outbox_files (
    id          BLOB    PRIMARY KEY CHECK (length(id) = 16),
    peer_id     INTEGER NOT NULL REFERENCES peers (id) ON DELETE CASCADE,
    sources     TEXT    NOT NULL,           -- JSON: picked paths and every file with size, mtime
    created_at  INTEGER NOT NULL,
    status      INTEGER NOT NULL            -- 0 waiting, 1 source gone, 2 expired
) WITHOUT ROWID;
PRAGMA user_version = 2;
COMMIT;
";

/// Version 3: messages sent by the away auto-reply are marked.
const SCHEMA_V3: &str = "
BEGIN;
ALTER TABLE messages ADD COLUMN auto INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 3;
COMMIT;
";

/// Version 4: a reply keeps what it answers (all NULL for other messages).
const SCHEMA_V4: &str = "
BEGIN;
ALTER TABLE messages ADD COLUMN reply_id BLOB;
ALTER TABLE messages ADD COLUMN reply_mine INTEGER;
ALTER TABLE messages ADD COLUMN reply_text TEXT;
PRAGMA user_version = 4;
COMMIT;
";

/// Version 5: reactions, one per side per message, gone with the message.
/// `emoji` NULL with `pending` 1: we took ours back but have not told yet.
const SCHEMA_V5: &str = "
BEGIN;
CREATE TABLE reactions (
    message_id  BLOB    NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    mine        INTEGER NOT NULL,           -- 1 ours, 0 the contact's
    emoji       TEXT,
    pending     INTEGER NOT NULL DEFAULT 0, -- ours, not yet sent
    PRIMARY KEY (message_id, mine)
) WITHOUT ROWID;
PRAGMA user_version = 5;
COMMIT;
";

/// Version 6: messages can be edited or unsent after they were sent.
const SCHEMA_V6: &str = "
BEGIN;
ALTER TABLE messages ADD COLUMN edited_at INTEGER;
ALTER TABLE messages ADD COLUMN unsent INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN change_state INTEGER NOT NULL DEFAULT 0; -- ours: 0 none, 1 pending, 2 refused
PRAGMA user_version = 6;
COMMIT;
";

fn encode_trust(s: &TrustState) -> (i64, Option<PublicId>, Option<i64>) {
    match s {
        TrustState::New => (0, None, None),
        TrustState::Unverified => (1, None, None),
        TrustState::Verified => (2, None, None),
        TrustState::KeyChanged(kc) => (3, Some(kc.new_key), Some(encode_trust(&kc.previous).0)),
    }
}

fn simple_trust(code: i64) -> Option<TrustState> {
    Some(match code {
        0 => TrustState::New,
        1 => TrustState::Unverified,
        2 => TrustState::Verified,
        _ => return None,
    })
}

fn decode_key(bytes: &[u8]) -> Result<PublicId, DbError> {
    let arr: &[u8; KEY_LEN] = bytes.try_into().map_err(|_| DbError::Corrupt("peers"))?;
    PublicId::from_bytes(arr).map_err(|_| DbError::Corrupt("peers"))
}

fn decode_trust(
    key: PublicId,
    code: i64,
    pending: Option<&[u8]>,
    previous: Option<i64>,
) -> Result<TrustState, DbError> {
    if code == 3 {
        let new_key = decode_key(pending.ok_or(DbError::Corrupt("peers"))?)?;
        let previous = previous
            .and_then(simple_trust)
            .ok_or(DbError::Corrupt("peers"))?;
        return Ok(TrustState::KeyChanged(Box::new(KeyChange {
            old_key: key,
            new_key,
            previous,
        })));
    }
    simple_trust(code).ok_or(DbError::Corrupt("peers"))
}

/// A message row, as `SELECT id, peer_id, outgoing, body, created_at,
/// status, auto, reply_id, reply_mine, reply_text, edited_at, unsent,
/// change_state` gives it.
struct MessageRow {
    id: Vec<u8>,
    peer: i64,
    outgoing: bool,
    body: String,
    created_at: i64,
    status: i64,
    auto: bool,
    reply: Option<(Vec<u8>, bool, String)>,
    edited_at: Option<i64>,
    unsent: bool,
    change: i64,
}

fn message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageRow> {
    let reply_id: Option<Vec<u8>> = r.get(7)?;
    let reply_mine: Option<bool> = r.get(8)?;
    let reply_text: Option<String> = r.get(9)?;
    Ok(MessageRow {
        id: r.get(0)?,
        peer: r.get(1)?,
        outgoing: r.get(2)?,
        body: r.get(3)?,
        created_at: r.get(4)?,
        status: r.get(5)?,
        auto: r.get(6)?,
        reply: reply_id.map(|id| {
            (
                id,
                reply_mine.unwrap_or(false),
                reply_text.unwrap_or_default(),
            )
        }),
        edited_at: r.get(10)?,
        unsent: r.get(11)?,
        change: r.get(12)?,
    })
}

fn stored_message(
    MessageRow {
        id,
        peer,
        outgoing,
        body,
        created_at,
        status,
        auto,
        reply,
        edited_at,
        unsent,
        change,
    }: MessageRow,
) -> Result<StoredMessage, DbError> {
    let corrupt = || DbError::Corrupt("messages");
    let reply = match reply {
        Some((id, mine, text)) => Some(StoredQuote {
            id: MessageId(id.try_into().map_err(|_| corrupt())?),
            mine,
            text,
        }),
        None => None,
    };
    Ok(StoredMessage {
        id: MessageId(id.try_into().map_err(|_| DbError::Corrupt("messages"))?),
        contact: ContactId(peer as u64),
        direction: if outgoing {
            Direction::Outgoing
        } else {
            Direction::Incoming
        },
        body,
        created_at,
        status: MessageStatus::from_code(status).ok_or(DbError::Corrupt("messages"))?,
        auto,
        reply,
        edit: EditInfo {
            edited_at,
            unsent,
            change: Change::from_code(change).ok_or(DbError::Corrupt("messages"))?,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Identity;
    use crate::identity::MemoryStore;
    use std::path::PathBuf;

    struct TempDb(PathBuf);

    impl TempDb {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("mymsg-db-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
        fn path(&self) -> PathBuf {
            self.0.join("history.db")
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn key() -> PublicId {
        Identity::generate().unwrap().public()
    }

    fn contact(id: u64, state: TrustState) -> Contact {
        Contact {
            id: ContactId(id),
            name: format!("person {id}"),
            key: key(),
            state,
        }
    }

    fn msg(n: u8, contact: ContactId, created_at: i64, body: &str) -> StoredMessage {
        StoredMessage {
            id: MessageId([n; 16]),
            contact,
            direction: Direction::Incoming,
            body: body.into(),
            created_at,
            status: MessageStatus::Delivered,
            auto: false,
            reply: None,
            edit: EditInfo::default(),
        }
    }

    /// Raw file bytes of the database and its WAL, after the connection closed.
    fn raw_bytes(path: &Path) -> Vec<u8> {
        let mut raw = std::fs::read(path).unwrap();
        if let Ok(wal) = std::fs::read(path.with_extension("db-wal")) {
            raw.extend(wal);
        }
        raw
    }

    #[test]
    fn copied_file_cannot_be_read_without_the_key() {
        let t = TempDb::new("copied");
        let keys = MemoryStore::default();
        {
            let db = Database::open(&t.path(), &keys).unwrap();
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.insert_message(&msg(1, ContactId(1), 1, "plaintext-marker-xyz"))
                .unwrap();
        }

        let raw = raw_bytes(&t.path());
        assert!(!raw.starts_with(b"SQLite format 3"));
        assert!(!raw.windows(20).any(|w| w == b"plaintext-marker-xyz"));

        // Plain sqlite (no key) cannot read it.
        let plain = Connection::open(t.path()).unwrap();
        let err = plain
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_err();
        assert_eq!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::NotADatabase)
        );
        drop(plain);

        // Nor can another key.
        let wrong = Database::open_with_key(&t.path(), &[7u8; KEY_LEN]).unwrap_err();
        assert!(matches!(wrong, DbError::WrongKey), "{wrong:?}");
    }

    #[test]
    fn database_key_lives_in_the_key_store() {
        let t = TempDb::new("keystore");
        let keys = MemoryStore::default();
        assert!(keys.load().unwrap().is_none());
        drop(Database::open(&t.path(), &keys).unwrap());
        let saved = keys.load().unwrap().expect("key saved on first open");

        // No file beside the database holds the key.
        for entry in std::fs::read_dir(&t.0).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            assert!(!bytes.windows(KEY_LEN).any(|w| w == saved.as_slice()));
        }

        // The same store opens it again.
        Database::open(&t.path(), &keys).unwrap();
    }

    #[test]
    fn missing_key_for_an_existing_file_is_an_error_not_a_reset() {
        let t = TempDb::new("missing");
        drop(Database::open(&t.path(), &MemoryStore::default()).unwrap());
        let err = Database::open(&t.path(), &MemoryStore::default()).unwrap_err();
        assert!(matches!(err, DbError::KeyMissing));
    }

    #[test]
    fn schema_has_the_six_tables() {
        let t = TempDb::new("schema");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let mut names: Vec<String> = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "messages",
                "outbox_files",
                "peers",
                "reactions",
                "settings",
                "transfers"
            ]
        );
    }

    #[test]
    fn contacts_and_trust_states_survive_a_restart() {
        let t = TempDb::new("contacts");
        let keys = MemoryStore::default();
        let changed_from = key();
        let contacts = vec![
            contact(1, TrustState::New),
            contact(2, TrustState::Unverified),
            contact(3, TrustState::Verified),
            Contact {
                id: ContactId(4),
                name: "Somchai".into(),
                key: changed_from,
                state: TrustState::KeyChanged(Box::new(KeyChange {
                    old_key: changed_from,
                    new_key: key(),
                    previous: TrustState::Verified,
                })),
            },
        ];
        {
            let db = Database::open(&t.path(), &keys).unwrap();
            for c in &contacts {
                db.save_contact(c).unwrap();
            }
            // Updating keeps one row.
            let mut renamed = contacts[1].clone();
            renamed.name = "renamed".into();
            db.save_contact(&renamed).unwrap();
        }
        let db = Database::open(&t.path(), &keys).unwrap();
        let loaded = db.load_contacts().unwrap();
        assert_eq!(loaded.len(), 4);
        assert_eq!(loaded[1].name, "renamed");
        for (a, b) in contacts.iter().zip(&loaded) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.key, b.key);
            assert_eq!(a.state, b.state);
        }
        assert!(!loaded[3].can_send());

        // A book rebuilt from the database hands out fresh ids after them.
        let mut book = crate::trust::TrustBook::from_contacts(loaded);
        let obs = book.observe(key(), "someone new", |_| true);
        assert_eq!(obs, crate::trust::Observation::NewContact(ContactId(5)));
    }

    #[test]
    fn history_comes_back_in_time_order_after_a_restart() {
        let t = TempDb::new("history");
        let keys = MemoryStore::default();
        let (a, b) = (ContactId(1), ContactId(2));
        {
            let db = Database::open(&t.path(), &keys).unwrap();
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.save_contact(&contact(2, TrustState::Unverified))
                .unwrap();
            // Inserted out of order, and one for another contact.
            db.insert_message(&msg(3, a, 300, "third")).unwrap();
            db.insert_message(&msg(1, a, 100, "first")).unwrap();
            db.insert_message(&msg(9, b, 150, "other chat")).unwrap();
            let mut mine = msg(2, a, 200, "second");
            mine.direction = Direction::Outgoing;
            mine.status = MessageStatus::Sent;
            db.insert_message(&mine).unwrap();
            db.set_message_status(mine.id, MessageStatus::Read).unwrap();
        }
        let db = Database::open(&t.path(), &keys).unwrap();
        let conv = db.conversation(a).unwrap();
        let bodies: Vec<_> = conv.iter().map(|m| m.body.as_str()).collect();
        assert_eq!(bodies, ["first", "second", "third"]);
        assert_eq!(conv[1].direction, Direction::Outgoing);
        assert_eq!(conv[1].status, MessageStatus::Read);
        assert_eq!(db.conversation(b).unwrap().len(), 1);
    }

    #[test]
    fn receipts_only_move_forward_and_only_from_the_recipient() {
        let t = TempDb::new("receipts");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.save_contact(&contact(2, TrustState::Verified)).unwrap();
        let mut m = msg(1, ContactId(1), 1, "hi");
        m.direction = Direction::Outgoing;
        m.status = MessageStatus::Sent;
        db.insert_message(&m).unwrap();

        // Someone else cannot ack it.
        assert!(
            !db.apply_receipt(m.id, ContactId(2), MessageStatus::Read)
                .unwrap()
        );
        assert!(
            db.apply_receipt(m.id, ContactId(1), MessageStatus::Read)
                .unwrap()
        );
        // A late "delivered" does not undo "read".
        assert!(
            !db.apply_receipt(m.id, ContactId(1), MessageStatus::Delivered)
                .unwrap()
        );
        assert_eq!(
            db.conversation(ContactId(1)).unwrap()[0].status,
            MessageStatus::Read
        );
    }

    #[test]
    fn marking_read_returns_only_unread_incoming() {
        let t = TempDb::new("mark-read");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.insert_message(&msg(1, ContactId(1), 1, "a")).unwrap();
        db.insert_message(&msg(2, ContactId(1), 2, "b")).unwrap();
        let mut mine = msg(3, ContactId(1), 3, "mine");
        mine.direction = Direction::Outgoing;
        db.insert_message(&mine).unwrap();
        assert_eq!(
            db.mark_incoming_read(ContactId(1)).unwrap(),
            [MessageId([1; 16]), MessageId([2; 16])]
        );
        assert!(db.mark_incoming_read(ContactId(1)).unwrap().is_empty());
    }

    #[test]
    fn duplicate_delivery_is_stored_once() {
        let t = TempDb::new("dup");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        let m = msg(5, ContactId(1), 10, "hello");
        assert!(db.insert_message(&m).unwrap());
        assert!(!db.insert_message(&m).unwrap());
        assert_eq!(db.conversation(ContactId(1)).unwrap().len(), 1);
    }

    #[test]
    fn retention_is_off_by_default_and_deletes_nothing() {
        let t = TempDb::new("ret-off");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.insert_message(&msg(1, ContactId(1), 0, "ancient"))
            .unwrap();
        assert_eq!(db.retention_days().unwrap(), None);
        assert_eq!(db.purge_expired(now_ms()).unwrap(), 0);
        assert_eq!(db.conversation(ContactId(1)).unwrap().len(), 1);
    }

    #[test]
    fn retention_deletes_messages_older_than_30_days() {
        let t = TempDb::new("ret-30");
        let keys = MemoryStore::default();
        let now = now_ms();
        let day = MS_PER_DAY;
        {
            let db = Database::open(&t.path(), &keys).unwrap();
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.insert_message(&msg(1, ContactId(1), now - 45 * day, "old-marker-aaaa"))
                .unwrap();
            db.insert_message(&msg(2, ContactId(1), now - 31 * day, "old-marker-bbbb"))
                .unwrap();
            db.insert_message(&msg(3, ContactId(1), now - 29 * day, "recent"))
                .unwrap();
            db.insert_message(&msg(4, ContactId(1), now - day, "yesterday"))
                .unwrap();

            db.set_retention_days(Some(30)).unwrap();
            assert_eq!(db.retention_days().unwrap(), Some(30));
            assert_eq!(db.purge_expired(now).unwrap(), 2);

            let left: Vec<_> = db
                .conversation(ContactId(1))
                .unwrap()
                .into_iter()
                .map(|m| m.body)
                .collect();
            assert_eq!(left, ["recent", "yesterday"]);
            // Checkpoint so the file on disk is what we inspect next.
            db.conn
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
                .unwrap();
        }
        // The setting is kept across launches.
        let db = Database::open(&t.path(), &keys).unwrap();
        assert_eq!(db.retention_days().unwrap(), Some(30));
        assert_eq!(db.conversation(ContactId(1)).unwrap().len(), 2);

        // secure_delete: the deleted text is gone from the decrypted pages too.
        let leftovers: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM messages WHERE body LIKE 'old-marker%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(leftovers, 0);
        let secure: i64 = db
            .conn
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        assert_eq!(secure, 1);
    }

    #[test]
    fn search_finds_text_anywhere_newest_first() {
        let t = TempDb::new("search");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.save_contact(&contact(2, TrustState::Verified)).unwrap();
        let (a, b) = (ContactId(1), ContactId(2));
        for m in [
            msg(1, a, 100, "ใบสั่งซื้อ PO-2027-0412 อนุมัติแล้ว"),
            msg(2, b, 200, "พรุ่งนี้ประชุมห้องใหญ่บ่ายสอง"),
            msg(3, a, 300, "ส่วนลด 100% ครับ"),
            msg(4, a, 400, "ไฟล์ a_b.txt"),
            msg(5, b, 500, "ห้องใหญ่เต็มแล้ว ย้ายไปห้องเล็ก"),
            msg(6, a, 600, "100 บาท abb"),
        ] {
            db.insert_message(&m).unwrap();
        }
        let ids = |needle: &str, who: Option<ContactId>, limit: usize| -> Vec<u8> {
            db.search_messages(needle, who, limit)
                .unwrap()
                .iter()
                .map(|m| m.id.0[0])
                .collect()
        };

        // Latin letters ignore case.
        assert_eq!(ids("po-2027", None, 50), [1]);
        // Thai in the middle of a sentence, newest first.
        assert_eq!(ids("ห้องใหญ่", None, 50), [5, 2]);
        // % and _ are plain characters.
        assert_eq!(ids("100%", None, 50), [3]);
        assert_eq!(ids("a_b", None, 50), [4]);
        // One person only.
        assert_eq!(ids("ห้องใหญ่", Some(a), 50), Vec::<u8>::new());
        assert_eq!(ids("100", Some(a), 50), [6, 3]);
        // The limit keeps the newest.
        assert_eq!(ids("ห้อง", None, 1), [5]);
        // The contact comes back with each hit.
        assert_eq!(
            db.search_messages("ห้องใหญ่", None, 50).unwrap()[0].contact,
            b
        );
        // Nothing to look for finds nothing.
        assert!(ids("", None, 50).is_empty());
    }

    /// 50,000 messages must search in under 300 ms once the page cache is
    /// warm; the first search after opening is printed too. Run it by hand:
    /// `cargo test -p app-core --release -- --ignored search_is_fast --nocapture`
    #[test]
    #[ignore]
    fn search_is_fast() {
        let t = TempDb::new("search-bench");
        let keys = MemoryStore::default();
        let db = Database::open(&t.path(), &keys).unwrap();
        for c in 1..=20 {
            db.save_contact(&contact(c, TrustState::Verified)).unwrap();
        }
        let words = [
            "ประชุม",
            "ส่งไฟล์",
            "อนุมัติ",
            "report",
            "invoice",
            "ห้องใหญ่",
            "พรุ่งนี้",
            "deadline",
            "ลิงก์",
            "ok ครับ",
        ];
        db.conn.execute_batch("BEGIN").unwrap();
        for i in 0..50_000u32 {
            let mut id = [0u8; 16];
            id[..4].copy_from_slice(&i.to_be_bytes());
            let body = format!(
                "{} {} เรื่องที่ {} ช่วยดูให้หน่อยนะครับ ขอบคุณมาก {}",
                words[i as usize % 10],
                words[(i as usize / 10) % 10],
                i,
                words[(i as usize / 100) % 10]
            );
            db.insert_message(&StoredMessage {
                id: MessageId(id),
                contact: ContactId(u64::from(i % 20) + 1),
                direction: Direction::Incoming,
                body,
                created_at: i64::from(i),
                status: MessageStatus::Delivered,
                auto: false,
                reply: None,
                edit: EditInfo::default(),
            })
            .unwrap();
        }
        db.conn.execute_batch("COMMIT").unwrap();
        drop(db);

        // Opened again, the first search reads every page from disk and
        // decrypts it; later ones find them in the page cache.
        let db = Database::open(&t.path(), &keys).unwrap();
        let start = std::time::Instant::now();
        db.search_messages("ไม่มีคำนี้", None, 50).unwrap();
        println!("first search after opening: {:?}", start.elapsed());

        for needle in ["เรื่องที่ 4999", "INVOICE", "ไม่มีคำนี้แน่นอน", "nothing-like-this"]
        {
            let start = std::time::Instant::now();
            let hits = db.search_messages(needle, None, 50).unwrap().len();
            let took = start.elapsed();
            println!("{needle}: {hits} hits in {took:?}");
            assert!(took.as_millis() < 300, "{needle} took {took:?}");
        }
    }

    #[test]
    fn retention_deletes_old_file_history_too() {
        let t = TempDb::new("ret-files");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        let now = now_ms();
        let rec = |id: u8, at: i64| TransferRecord {
            id: [id; 16],
            contact: ContactId(1),
            outgoing: true,
            name: format!("f{id}.png"),
            size: 1,
            manifest_hash: [0; 32],
            done_bytes: 1,
            status: 3,
            local_path: None,
            created_at: at,
            updated_at: at,
        };
        db.save_transfer(&rec(1, now - 40 * MS_PER_DAY)).unwrap();
        db.save_transfer(&rec(2, now - MS_PER_DAY)).unwrap();

        // Off: nothing goes.
        assert_eq!(db.purge_expired(now).unwrap(), 0);
        assert_eq!(db.transfers().unwrap().len(), 2);

        db.set_retention_days(Some(30)).unwrap();
        assert_eq!(db.purge_expired(now).unwrap(), 1);
        let left: Vec<_> = db
            .transfers()
            .unwrap()
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(left, ["f2.png"]);
        assert_eq!(
            db.retention_cutoff(now).unwrap(),
            Some(now - 30 * MS_PER_DAY)
        );
    }

    #[test]
    fn retention_can_be_turned_off_again_and_rejects_zero() {
        let t = TempDb::new("ret-toggle");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.set_retention_days(Some(30)).unwrap();
        db.set_retention_days(None).unwrap();
        assert_eq!(db.retention_days().unwrap(), None);
        assert!(matches!(
            db.set_retention_days(Some(0)),
            Err(DbError::BadRetention)
        ));
    }

    #[test]
    fn deleting_a_contact_deletes_its_messages() {
        let t = TempDb::new("cascade");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.insert_message(&msg(1, ContactId(1), 1, "x")).unwrap();
        db.conn
            .execute("DELETE FROM peers WHERE id = 1", [])
            .unwrap();
        assert!(db.conversation(ContactId(1)).unwrap().is_empty());
    }

    fn queued(n: u8, contact: ContactId, created_at: i64) -> StoredMessage {
        StoredMessage {
            direction: Direction::Outgoing,
            status: MessageStatus::Queued,
            ..msg(n, contact, created_at, &format!("queued {n}"))
        }
    }

    #[test]
    fn a_queued_message_moves_to_delivered_on_its_ack_and_never_back() {
        let t = TempDb::new("queued-ack");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        let m = queued(1, ContactId(1), 1);
        db.insert_message(&m).unwrap();

        assert!(
            db.apply_receipt(m.id, ContactId(1), MessageStatus::Delivered)
                .unwrap()
        );
        assert!(
            db.apply_receipt(m.id, ContactId(1), MessageStatus::Read)
                .unwrap()
        );
        // A late, repeated ack does not move it back.
        assert!(
            !db.apply_receipt(m.id, ContactId(1), MessageStatus::Delivered)
                .unwrap()
        );
        assert_eq!(
            db.conversation(ContactId(1)).unwrap()[0].status,
            MessageStatus::Read
        );
    }

    #[test]
    fn queue_queries_count_order_expire_cancel_and_requeue() {
        let t = TempDb::new("queue");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        db.save_contact(&contact(2, TrustState::Verified)).unwrap();
        let (a, b) = (ContactId(1), ContactId(2));
        db.insert_message(&queued(3, a, 300)).unwrap();
        db.insert_message(&queued(1, a, 100)).unwrap();
        db.insert_message(&queued(2, a, 200)).unwrap();
        db.insert_message(&queued(9, b, 50)).unwrap();
        db.insert_message(&msg(7, a, 150, "incoming")).unwrap();

        assert_eq!(db.queued_count(a).unwrap(), 3);
        assert_eq!(db.contacts_with_queue().unwrap(), [a, b]);
        let order: Vec<_> = db
            .queued_messages(a)
            .unwrap()
            .iter()
            .map(|m| m.id.0[0])
            .collect();
        assert_eq!(order, [1, 2, 3]);

        // Written before 150: only b's and a's first.
        let expired = db.expire_queued(150).unwrap();
        let mut ids: Vec<_> = expired.iter().map(|m| m.id.0[0]).collect();
        ids.sort();
        assert_eq!(ids, [1, 9]);
        assert!(expired.iter().all(|m| m.status == MessageStatus::Failed));
        assert_eq!(db.queued_count(a).unwrap(), 2);

        // Cancel works only while queued.
        assert_eq!(db.delete_queued(MessageId([2; 16])).unwrap(), Some(a));
        assert_eq!(db.delete_queued(MessageId([1; 16])).unwrap(), None); // failed
        assert_eq!(db.delete_queued(MessageId([7; 16])).unwrap(), None); // incoming
        assert_eq!(db.queued_count(a).unwrap(), 1);

        // Retry puts a failed one back, written now, at the end of the chat.
        let back = db
            .requeue_failed(MessageId([1; 16]), 1_000)
            .unwrap()
            .unwrap();
        assert_eq!(
            (back.status, back.created_at),
            (MessageStatus::Queued, 1_000)
        );
        assert!(
            db.requeue_failed(MessageId([3; 16]), 1_000)
                .unwrap()
                .is_none()
        );
        let last = db.conversation(a).unwrap().pop().unwrap();
        assert_eq!(last.id, MessageId([1; 16]));
    }

    #[test]
    fn outbox_files_round_trip_and_expire() {
        let t = TempDb::new("outbox");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        db.save_contact(&contact(1, TrustState::Verified)).unwrap();
        let f = OutboxFile {
            id: [5; 16],
            contact: ContactId(1),
            picked: vec!["C:/รูป".into()],
            files: vec![OutboxSource {
                path: "C:/รูป/a.png".into(),
                size: 3,
                mtime_ms: 9,
            }],
            created_at: 100,
            status: OutboxStatus::Waiting,
        };
        db.insert_outbox_file(&f).unwrap();
        assert_eq!(db.outbox_files().unwrap(), std::slice::from_ref(&f));
        assert_eq!(db.waiting_files_count(ContactId(1)).unwrap(), 1);
        assert_eq!(db.contacts_with_queue().unwrap(), [ContactId(1)]);

        assert_eq!(db.expire_outbox_files(50).unwrap(), 0);
        assert_eq!(db.expire_outbox_files(200).unwrap(), 1);
        assert_eq!(db.outbox_files().unwrap()[0].status, OutboxStatus::Expired);
        assert_eq!(db.waiting_files_count(ContactId(1)).unwrap(), 0);

        assert!(
            db.set_outbox_status(f.id, OutboxStatus::SourceGone)
                .unwrap()
        );
        assert!(db.delete_outbox_file(f.id).unwrap());
        assert!(!db.delete_outbox_file(f.id).unwrap());
        assert!(db.outbox_files().unwrap().is_empty());
    }

    #[test]
    fn a_version_1_database_upgrades_to_2_and_keeps_its_history() {
        let t = TempDb::new("upgrade");
        let key = [3; KEY_LEN];
        {
            // Build a version 1 file by hand, as 0.1.0 left it.
            std::fs::create_dir_all(t.path().parent().unwrap()).unwrap();
            let conn = Connection::open(t.path()).unwrap();
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            let db = Database { conn };
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            insert_old_message(&db, "เก่า");
        }
        let db = Database::open_with_key(&t.path(), &key).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(db.conversation(ContactId(1)).unwrap()[0].body, "เก่า");
        assert!(db.outbox_files().unwrap().is_empty());
    }

    /// A message as builds before schema 3 wrote it (no `auto` column).
    fn insert_old_message(db: &Database, body: &str) {
        db.conn
            .execute(
                "INSERT INTO messages (id, peer_id, outgoing, body, created_at, status)
                 VALUES (?1, 1, 0, ?2, 10, 2)",
                params![[1u8; 16].as_slice(), body],
            )
            .unwrap();
    }

    #[test]
    fn a_version_2_database_upgrades_to_3_and_its_messages_are_not_auto_replies() {
        let t = TempDb::new("upgrade-3");
        let key = [4; KEY_LEN];
        {
            std::fs::create_dir_all(t.path().parent().unwrap()).unwrap();
            let conn = Connection::open(t.path()).unwrap();
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            let db = Database { conn };
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            insert_old_message(&db, "ก่อนรุ่น 3");
        }
        let db = Database::open_with_key(&t.path(), &key).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let m = &db.conversation(ContactId(1)).unwrap()[0];
        assert_eq!(m.body, "ก่อนรุ่น 3");
        assert!(!m.auto);

        // And the mark is kept from now on.
        let reply = StoredMessage {
            auto: true,
            ..msg(2, ContactId(1), 20, "ไม่อยู่")
        };
        db.insert_message(&reply).unwrap();
        assert!(db.conversation(ContactId(1)).unwrap()[1].auto);
        assert!(db.search_messages("ไม่อยู่", None, 5).unwrap()[0].auto);
    }

    #[test]
    fn a_version_3_database_upgrades_to_4_and_replies_keep_what_they_answer() {
        let t = TempDb::new("upgrade-4");
        let key = [5; KEY_LEN];
        {
            std::fs::create_dir_all(t.path().parent().unwrap()).unwrap();
            let conn = Connection::open(t.path()).unwrap();
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .unwrap();
            conn.execute_batch(SCHEMA_V1).unwrap();
            conn.execute_batch(SCHEMA_V2).unwrap();
            conn.execute_batch(SCHEMA_V3).unwrap();
            let db = Database { conn };
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.save_contact(&contact(2, TrustState::Verified)).unwrap();
            insert_old_message(&db, "ก่อนรุ่น 4");
        }
        let db = Database::open_with_key(&t.path(), &key).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let old = &db.conversation(ContactId(1)).unwrap()[0];
        assert_eq!(old.body, "ก่อนรุ่น 4");
        assert_eq!(old.reply, None);

        let quote = StoredQuote {
            id: MessageId([1; 16]),
            mine: true,
            text: "ก่อนรุ่น 4".into(),
        };
        let reply = StoredMessage {
            reply: Some(quote.clone()),
            ..msg(2, ContactId(1), 20, "ตอบ")
        };
        db.insert_message(&reply).unwrap();
        assert_eq!(
            db.conversation(ContactId(1)).unwrap()[1].reply,
            Some(quote.clone())
        );
        assert_eq!(
            db.search_messages("ตอบ", None, 5).unwrap()[0].reply,
            Some(quote)
        );

        // One message, looked up in its own conversation only.
        let id = MessageId([1; 16]);
        assert_eq!(
            db.message_in(ContactId(1), id).unwrap().unwrap().body,
            "ก่อนรุ่น 4"
        );
        assert_eq!(db.message_in(ContactId(2), id).unwrap(), None);
        assert_eq!(
            db.message_in(ContactId(1), MessageId([9; 16])).unwrap(),
            None
        );
    }

    #[test]
    fn a_version_4_database_upgrades_to_5_and_keeps_one_reaction_per_side() {
        let t = TempDb::new("upgrade-5");
        let key = [6; KEY_LEN];
        {
            std::fs::create_dir_all(t.path().parent().unwrap()).unwrap();
            let conn = Connection::open(t.path()).unwrap();
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .unwrap();
            for s in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4] {
                conn.execute_batch(s).unwrap();
            }
            let db = Database { conn };
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.save_contact(&contact(2, TrustState::Verified)).unwrap();
            insert_old_message(&db, "ก่อนรุ่น 5");
        }
        let db = Database::open_with_key(&t.path(), &key).unwrap();
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        let (a, b) = (ContactId(1), ContactId(2));
        let first = MessageId([1; 16]);
        assert_eq!(db.message(first).unwrap().unwrap().body, "ก่อนรุ่น 5");
        assert_eq!(db.message(MessageId([9; 16])).unwrap(), None);
        db.insert_message(&msg(2, a, 20, "สอง")).unwrap();
        db.insert_message(&msg(3, b, 30, "แชทอื่น")).unwrap();
        let second = MessageId([2; 16]);
        let shown = |c| db.reactions(c).unwrap();
        let r = |mine: Option<&str>, theirs: Option<&str>| Reactions {
            mine: mine.map(Into::into),
            theirs: theirs.map(Into::into),
        };

        // Ours waits to be sent; a new pick replaces it.
        db.set_my_reaction(first, Some("👍")).unwrap();
        db.set_my_reaction(first, Some("❤️")).unwrap();
        db.set_their_reaction(first, Some("😂")).unwrap();
        assert_eq!(shown(a)[&first], r(Some("❤️"), Some("😂")));
        assert!(shown(b).is_empty());
        assert_eq!(
            db.pending_reactions(a).unwrap(),
            [(first, Some("❤️".into()))]
        );
        assert_eq!(db.pending_reaction_count(a).unwrap(), 1);
        assert_eq!(db.pending_reaction_count(b).unwrap(), 0);
        assert_eq!(db.contacts_with_queue().unwrap(), [a]);

        // Sent as 👍 but changed to ❤️ meanwhile: ❤️ still goes out.
        db.reaction_sent(first, Some("👍")).unwrap();
        assert_eq!(db.pending_reaction_count(a).unwrap(), 1);
        db.reaction_sent(first, Some("❤️")).unwrap();
        assert!(db.pending_reactions(a).unwrap().is_empty());
        assert!(db.contacts_with_queue().unwrap().is_empty());
        assert_eq!(shown(a)[&first], r(Some("❤️"), Some("😂")));

        // Taken back: hidden at once, told later, then forgotten.
        db.set_my_reaction(first, None).unwrap();
        assert_eq!(shown(a)[&first], r(None, Some("😂")));
        assert_eq!(db.pending_reactions(a).unwrap(), [(first, None)]);
        db.reaction_sent(first, None).unwrap();
        assert!(db.pending_reactions(a).unwrap().is_empty());
        db.set_their_reaction(first, None).unwrap();
        assert!(shown(a).is_empty());

        // A reaction goes with its message, and with the contact.
        db.set_my_reaction(second, Some("🙏")).unwrap();
        db.set_their_reaction(second, Some("😮")).unwrap();
        db.drop_my_reaction(second).unwrap();
        assert_eq!(shown(a)[&second], r(None, Some("😮")));
        db.set_their_reaction(first, Some("😢")).unwrap();
        db.purge_expired(0).unwrap(); // retention off: nothing goes
        db.set_retention_days(Some(1)).unwrap();
        db.conn
            .execute(
                "UPDATE messages SET created_at = 0 WHERE id = ?1",
                [second.0.as_slice()],
            )
            .unwrap();
        db.purge_expired(MS_PER_DAY * 2).unwrap();
        let left: i64 = db
            .conn
            .query_row("SELECT count(*) FROM reactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "both messages of contact 1 were older than a day");
        db.insert_message(&msg(4, b, MS_PER_DAY * 2, "ใหม่"))
            .unwrap();
        db.set_their_reaction(MessageId([4; 16]), Some("👍"))
            .unwrap();
        db.conn
            .execute("DELETE FROM peers WHERE id = 2", [])
            .unwrap();
        let left: i64 = db
            .conn
            .query_row("SELECT count(*) FROM reactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn a_version_5_database_upgrades_to_6_and_messages_can_be_edited_and_unsent() {
        let t = TempDb::new("upgrade-6");
        let key = [7; KEY_LEN];
        {
            std::fs::create_dir_all(t.path().parent().unwrap()).unwrap();
            let conn = Connection::open(t.path()).unwrap();
            let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
            conn.execute_batch(&format!("PRAGMA key = \"x'{hex}'\";"))
                .unwrap();
            for s in [SCHEMA_V1, SCHEMA_V2, SCHEMA_V3, SCHEMA_V4, SCHEMA_V5] {
                conn.execute_batch(s).unwrap();
            }
            let db = Database { conn };
            db.save_contact(&contact(1, TrustState::Verified)).unwrap();
            db.save_contact(&contact(2, TrustState::Verified)).unwrap();
            insert_old_message(&db, "ก่อนรุ่น 6");
        }
        let db = Database::open_with_key(&t.path(), &key).unwrap();
        assert_eq!(db.schema_version().unwrap(), 6);
        let (a, b) = (ContactId(1), ContactId(2));
        let theirs = MessageId([1; 16]);
        assert_eq!(
            db.message(theirs).unwrap().unwrap().edit,
            EditInfo::default()
        );

        // Ours, sent: edited, waiting, then sent.
        let ours = StoredMessage {
            direction: Direction::Outgoing,
            ..msg(2, a, 20, "ประชุม 14.00")
        };
        db.insert_message(&ours).unwrap();
        assert!(db.set_my_edit(ours.id, "ประชุม 15.00", 30).unwrap());
        let m = db.message(ours.id).unwrap().unwrap();
        assert_eq!(m.body, "ประชุม 15.00");
        assert_eq!(m.edit.edited_at, Some(30));
        assert_eq!(m.edit.change, Change::Pending);
        assert_eq!(db.pending_change_count(a).unwrap(), 1);
        assert_eq!(db.contacts_with_queue().unwrap(), [a]);
        assert!(db.search_messages("14.00", None, 5).unwrap().is_empty());
        // Edited again before the first went out: still pending.
        assert!(db.set_my_edit(ours.id, "ประชุม 16.00", 40).unwrap());
        db.change_sent(ours.id, Some(30)).unwrap();
        assert_eq!(db.pending_changes(a).unwrap().len(), 1);
        db.change_sent(ours.id, Some(40)).unwrap();
        assert!(db.pending_changes(a).unwrap().is_empty());
        assert!(db.contacts_with_queue().unwrap().is_empty());

        // Theirs: only newer edits, only from them.
        assert!(!db.apply_their_edit(b, theirs, "ผิดแชท", 50).unwrap());
        assert!(db.apply_their_edit(a, theirs, "แก้แล้ว", 50).unwrap());
        assert!(!db.apply_their_edit(a, theirs, "เก่ากว่า", 45).unwrap());
        assert!(!db.apply_their_edit(a, ours.id, "ของเรา", 60).unwrap());
        assert_eq!(db.message(theirs).unwrap().unwrap().body, "แก้แล้ว");

        // Unsent: text, reactions and quotes go; unread and search skip it.
        let reply = StoredMessage {
            direction: Direction::Outgoing,
            reply: Some(StoredQuote {
                id: theirs,
                mine: false,
                text: "แก้แล้ว".into(),
            }),
            ..msg(3, a, 55, "ตอบ")
        };
        db.insert_message(&reply).unwrap();
        db.set_their_reaction(theirs, Some("👍")).unwrap();
        db.set_my_reaction(theirs, Some("❤️")).unwrap();
        assert_eq!(db.chat_summaries().unwrap()[0].1, 0, "the old one was read");
        db.conn
            .execute(
                "UPDATE messages SET status = 1 WHERE id = ?1",
                [theirs.0.as_slice()],
            )
            .unwrap();
        assert_eq!(db.chat_summaries().unwrap()[0].1, 1);
        assert!(
            !db.apply_their_unsend(a, theirs, 49).unwrap(),
            "older than its edit"
        );
        assert!(db.apply_their_unsend(a, theirs, 70).unwrap());
        let gone = db.message(theirs).unwrap().unwrap();
        assert!(gone.edit.unsent);
        assert_eq!(gone.body, "");
        assert_eq!(gone.edit.change, Change::None);
        assert!(db.reactions(a).unwrap().is_empty());
        assert_eq!(
            db.message(reply.id).unwrap().unwrap().reply.unwrap().text,
            ""
        );
        assert_eq!(db.chat_summaries().unwrap()[0].1, 0);
        assert!(db.search_messages("แก้", None, 5).unwrap().is_empty());
        assert!(
            !db.apply_their_edit(a, theirs, "ฟื้น", 80).unwrap(),
            "unsent is final"
        );
        // A reply that arrives later does not show it either.
        let late = StoredMessage {
            reply: Some(StoredQuote {
                id: theirs,
                mine: true,
                text: "แก้แล้ว".into(),
            }),
            ..msg(4, a, 90, "ตอบช้า")
        };
        db.insert_message(&late).unwrap();
        assert_eq!(
            db.message(late.id).unwrap().unwrap().reply.unwrap().text,
            ""
        );

        // Ours unsent: waiting, then refused by an old app.
        assert!(db.set_my_unsend(ours.id, 100).unwrap());
        assert!(!db.set_my_unsend(ours.id, 101).unwrap());
        assert_eq!(db.pending_changes(a).unwrap()[0].edit.edited_at, Some(100));
        db.change_refused(ours.id).unwrap();
        assert_eq!(
            db.message(ours.id).unwrap().unwrap().edit.change,
            Change::Refused
        );
        assert_eq!(db.pending_change_count(a).unwrap(), 0);

        // Not yet sent: edited here only.
        let q = queued(5, a, 110);
        db.insert_message(&q).unwrap();
        assert!(db.edit_unsent_body(q.id, "แก้ก่อนส่ง").unwrap());
        let m = db.message(q.id).unwrap().unwrap();
        assert_eq!((m.body.as_str(), m.edit), ("แก้ก่อนส่ง", EditInfo::default()));
        assert!(!db.edit_unsent_body(reply.id, "ส่งไปแล้ว").unwrap());
    }

    #[test]
    fn a_newer_schema_is_refused() {
        let t = TempDb::new("newer");
        let keys = MemoryStore::default();
        {
            let db = Database::open(&t.path(), &keys).unwrap();
            db.conn.execute_batch("PRAGMA user_version = 99;").unwrap();
        }
        let err = Database::open(&t.path(), &keys).unwrap_err();
        assert!(matches!(err, DbError::TooNew { found: 99, .. }));
    }

    #[test]
    fn settings_round_trip() {
        let t = TempDb::new("settings");
        let db = Database::open_with_key(&t.path(), &[7; KEY_LEN]).unwrap();
        assert_eq!(db.setting("x").unwrap(), None);
        db.set_setting("x", "1").unwrap();
        db.set_setting("x", "สอง").unwrap();
        assert_eq!(db.setting("x").unwrap().as_deref(), Some("สอง"));
        db.remove_setting("x").unwrap();
        assert_eq!(db.setting("x").unwrap(), None);
        drop(db);
    }
}
