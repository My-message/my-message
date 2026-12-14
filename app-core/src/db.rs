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
const SCHEMA_VERSION: i64 = 1;

const MS_PER_DAY: i64 = 86_400_000;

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
    /// Outgoing, the peer was offline and it could not be delivered.
    Failed,
}

impl MessageStatus {
    fn code(self) -> i64 {
        match self {
            Self::Sent => 0,
            Self::Delivered => 1,
            Self::Read => 2,
            Self::Failed => 3,
        }
    }

    fn from_code(c: i64) -> Option<Self> {
        Some(match c {
            0 => Self::Sent,
            1 => Self::Delivered,
            2 => Self::Read,
            3 => Self::Failed,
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
             PRAGMA journal_mode = WAL;",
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
            "INSERT OR IGNORE INTO messages (id, peer_id, outgoing, body, created_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                m.id.0.as_slice(),
                m.contact.0 as i64,
                m.direction == Direction::Outgoing,
                m.body,
                m.created_at,
                m.status.code()
            ],
        )?;
        Ok(n == 1)
    }

    pub fn set_message_status(&self, id: MessageId, status: MessageStatus) -> Result<(), DbError> {
        self.conn.execute(
            "UPDATE messages SET status = ?2 WHERE id = ?1",
            params![id.0.as_slice(), status.code()],
        )?;
        Ok(())
    }

    /// Apply a receipt from `contact` to one of our outgoing messages. Only
    /// moves forward (sent -> delivered -> read; a failed message that the
    /// peer did get moves too). Returns whether the status changed.
    pub fn apply_receipt(
        &self,
        id: MessageId,
        contact: ContactId,
        status: MessageStatus,
    ) -> Result<bool, DbError> {
        let n = self.conn.execute(
            "UPDATE messages SET status = ?3
             WHERE id = ?1 AND peer_id = ?2 AND outgoing = 1
               AND (status < ?3 OR status = ?4)",
            params![
                id.0.as_slice(),
                contact.0 as i64,
                status.code(),
                MessageStatus::Failed.code()
            ],
        )?;
        Ok(n == 1)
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

    /// The conversation with one contact, oldest first. Messages with the
    /// same timestamp keep their id order (ULIDs sort by time too).
    pub fn conversation(&self, contact: ContactId) -> Result<Vec<StoredMessage>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, outgoing, body, created_at, status FROM messages
             WHERE peer_id = ?1 ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([contact.0 as i64], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, bool>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, outgoing, body, created_at, status) = row?;
            out.push(StoredMessage {
                id: MessageId(id.try_into().map_err(|_| DbError::Corrupt("messages"))?),
                contact,
                direction: if outgoing {
                    Direction::Outgoing
                } else {
                    Direction::Incoming
                },
                body,
                created_at,
                status: MessageStatus::from_code(status).ok_or(DbError::Corrupt("messages"))?,
            });
        }
        Ok(out)
    }

    // ----- retention -----------------------------------------------------

    /// Days of history to keep, or `None` when automatic deletion is off
    /// (the default).
    /// Per contact: incoming messages not yet read, and the time of the
    /// newest message either way.
    pub fn chat_summaries(&self) -> Result<Vec<(ContactId, u32, i64)>, DbError> {
        let mut st = self.conn.prepare(
            "SELECT peer_id,
                    SUM(CASE WHEN outgoing = 0 AND status < 2 THEN 1 ELSE 0 END),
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
        Ok(self
            .conn
            .execute("DELETE FROM messages WHERE created_at < ?1", [cutoff])?)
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
    status      INTEGER NOT NULL            -- 0 sent, 1 delivered, 2 read, 3 failed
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
    fn schema_has_the_four_tables() {
        let t = TempDb::new("schema");
        let db = Database::open(&t.path(), &MemoryStore::default()).unwrap();
        assert_eq!(db.schema_version().unwrap(), 1);
        let mut names: Vec<String> = db
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        names.sort();
        assert_eq!(names, ["messages", "peers", "settings", "transfers"]);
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
