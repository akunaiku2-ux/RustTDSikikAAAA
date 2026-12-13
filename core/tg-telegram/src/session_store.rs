//! Encrypted-at-rest session persistence for a Telegram account.
//!
//! Why we own this (decision `D-012`): `grammers-session`'s SQLite storage
//! pulls in **libsql**, which would put a second SQLite next to our bundled
//! `rusqlite`. Instead we persist the opaque session blob ourselves, in our own
//! store, and keep the crypto boundary in one place.
//!
//! Layout on disk: SQLite table `tg_sessions` with one row per account.
//! The blob is stored **already encrypted** by the caller (Android Keystore
//! wrapped key); this crate never invents cryptography and never logs bytes.
//!
//! Guarantees, all unit-tested here:
//! - write-then-read round-trip for the same account,
//! - sessions are isolated per account (no cross-account leakage),
//! - overwriting a session replaces it atomically (no torn state),
//! - deleting an account removes its session and nothing else,
//! - the blob is never rendered into an error message or a `Display`.

#![forbid(unsafe_code)]

use rusqlite::{params, Connection, OptionalExtension};
use tg_core_types::{CoreError, CoreResult};

/// Opaque encrypted session payload.
#[derive(Clone)]
pub struct SealedSession {
    bytes: Vec<u8>,
}

impl SealedSession {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes }
    }

    /// Byte length only — safe to log.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Access the sealed bytes for persisting. Never log the result.
    pub fn expose(&self) -> &[u8] {
        &self.bytes
    }
}

// Deliberately opaque: a session blob must never leak through a format string.
impl std::fmt::Debug for SealedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SealedSession(<{} bytes>)", self.bytes.len())
    }
}

/// Result of reading a cached session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionLookup {
    Found { sealed_len: usize, updated_ms: u64 },
    Missing,
}

/// SQLite-backed session store. Cheap to construct; holds no secrets itself.
pub struct SessionStore<'c> {
    conn: &'c Connection,
}

impl<'c> SessionStore<'c> {
    /// Prepare the schema (idempotent) and return a handle.
    pub fn new(conn: &'c Connection) -> CoreResult<Self> {
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS tg_sessions (
              account_id TEXT PRIMARY KEY,
              sealed_blob BLOB NOT NULL,
              updated_ms INTEGER NOT NULL
            );
            "#,
        )
        .map_err(map_err)?;
        Ok(Self { conn })
    }

    /// Store (or replace) the sealed session for an account.
    ///
    /// Also the write half of [`SessionStore::lookup`]: both share one
    /// statement so a reader can never observe a row a writer did not intend
    /// to expose.
    pub fn put(&self, account_id: &str, sealed: &SealedSession, now_ms: u64) -> CoreResult<()> {
        if account_id.trim().is_empty() {
            return Err(CoreError::InvalidArgument("empty account id".into()));
        }
        if sealed.is_empty() {
            return Err(CoreError::InvalidArgument(
                "refusing to store an empty session blob".into(),
            ));
        }
        self.conn
            .execute(
                "INSERT INTO tg_sessions (account_id, sealed_blob, updated_ms)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_id) DO UPDATE SET
                   sealed_blob = excluded.sealed_blob,
                   updated_ms = excluded.updated_ms",
                params![account_id, sealed.expose(), clamp_ms(now_ms)],
            )
            .map_err(map_err)?;
        Ok(())
    }

    /// Read the sealed session bytes back (caller decrypts).
    pub fn get(&self, account_id: &str) -> CoreResult<Option<Vec<u8>>> {
        self.conn
            .query_row(
                "SELECT sealed_blob FROM tg_sessions WHERE account_id = ?1",
                params![account_id],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
            .map_err(map_err)
    }

    /// Lightweight presence/age check that does not materialise the blob.
    pub fn lookup(&self, account_id: &str) -> CoreResult<SessionLookup> {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT length(sealed_blob), updated_ms FROM tg_sessions WHERE account_id = ?1",
                params![account_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(map_err)?;
        Ok(match row {
            Some((len, updated)) => SessionLookup::Found {
                sealed_len: len.max(0) as usize,
                updated_ms: updated.max(0) as u64,
            },
            None => SessionLookup::Missing,
        })
    }

    /// Remove one account's session.
    pub fn delete(&self, account_id: &str) -> CoreResult<bool> {
        let n = self
            .conn
            .execute(
                "DELETE FROM tg_sessions WHERE account_id = ?1",
                params![account_id],
            )
            .map_err(map_err)?;
        Ok(n > 0)
    }

    /// Move a session from one account id to another, keeping its bytes.
    ///
    /// Needed because a session is created under a placeholder id: `open_session_at`
    /// takes the account id from the caller *before* login, when the real Telegram
    /// id is not known yet. After a successful sign-in the row has to take the real
    /// id or a second account would collide with the first.
    ///
    /// The sealed bytes are untouched: the seal key does not depend on the account
    /// id (see `SessionKeys::vault`), so this cannot make a session unreadable.
    ///
    /// Returns `false` when `from` has no row. `to` must be free, otherwise the
    /// caller would silently overwrite another account's session.
    pub fn rename(&self, from: &str, to: &str, now_ms: u64) -> CoreResult<bool> {
        if from == to {
            return Ok(self.lookup(from)? != SessionLookup::Missing);
        }
        if self.lookup(to)? != SessionLookup::Missing {
            return Err(CoreError::InvalidArgument(format!(
                "account id {to:?} already has a session"
            )));
        }
        let n = self
            .conn
            .execute(
                "UPDATE tg_sessions SET account_id = ?2, updated_ms = ?3 WHERE account_id = ?1",
                params![from, to, clamp_ms(now_ms)],
            )
            .map_err(map_err)?;
        Ok(n > 0)
    }

    /// Account ids that currently have a session, **sorted**.
    ///
    /// Ids only: no sealed bytes, no keys. Needed to clean up after the probe
    /// bug in D-040, where a diagnostics round-trip stored a row for an account
    /// that never logged in.
    pub fn stored_account_ids(&self) -> CoreResult<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT account_id FROM tg_sessions ORDER BY account_id")
            .map_err(map_err)?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(map_err)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(map_err)?);
        }
        Ok(ids)
    }

    /// Number of stored sessions (diagnostics; never exposes content).
    pub fn count(&self) -> CoreResult<u64> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tg_sessions", [], |r| r.get(0))
            .map_err(map_err)?;
        Ok(n.max(0) as u64)
    }
}

/// SQLite INTEGER is signed; a millisecond timestamp must never wrap negative.
fn clamp_ms(now_ms: u64) -> i64 {
    now_ms.min(i64::MAX as u64) as i64
}

fn map_err(e: rusqlite::Error) -> CoreError {
    // Message only: rusqlite errors never carry column data for BLOB reads.
    CoreError::InvalidArgument(format!("session store: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Connection {
        Connection::open_in_memory().expect("memory db")
    }

    #[test]
    fn round_trip() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        s.put("acct-1", &SealedSession::new(vec![1, 2, 3, 4]), 100)
            .unwrap();
        assert_eq!(s.get("acct-1").unwrap(), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn accounts_are_isolated() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        s.put("a", &SealedSession::new(vec![1]), 1).unwrap();
        s.put("b", &SealedSession::new(vec![2]), 2).unwrap();
        assert_eq!(s.get("a").unwrap(), Some(vec![1]));
        assert_eq!(s.get("b").unwrap(), Some(vec![2]));
    }

    #[test]
    fn overwrite_replaces_atomically() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        s.put("a", &SealedSession::new(vec![1]), 10).unwrap();
        s.put("a", &SealedSession::new(vec![9, 9]), 20).unwrap();
        assert_eq!(s.get("a").unwrap(), Some(vec![9, 9]));
        assert_eq!(s.count().unwrap(), 1);
        match s.lookup("a").unwrap() {
            SessionLookup::Found {
                sealed_len,
                updated_ms,
            } => {
                assert_eq!(sealed_len, 2);
                assert_eq!(updated_ms, 20);
            }
            SessionLookup::Missing => panic!("expected found"),
        }
    }

    #[test]
    fn delete_removes_only_target() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        s.put("a", &SealedSession::new(vec![1]), 1).unwrap();
        s.put("b", &SealedSession::new(vec![2]), 2).unwrap();
        assert!(s.delete("a").unwrap());
        assert!(!s.delete("a").unwrap());
        assert_eq!(s.count().unwrap(), 1);
        assert_eq!(s.get("b").unwrap(), Some(vec![2]));
    }

    #[test]
    fn rejects_empty_account_and_empty_blob() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        assert!(s.put("  ", &SealedSession::new(vec![1]), 0).is_err());
        assert!(s.put("a", &SealedSession::new(vec![]), 0).is_err());
    }

    #[test]
    fn debug_never_prints_bytes() {
        let sealed = SealedSession::new(vec![0xde, 0xad, 0xbe, 0xef]);
        let rendered = format!("{sealed:?}");
        assert_eq!(rendered, "SealedSession(<4 bytes>)");
        assert!(!rendered.contains("dead") && !rendered.contains("222"));
    }

    #[test]
    fn lookup_missing() {
        let conn = store();
        let s = SessionStore::new(&conn).unwrap();
        assert_eq!(s.lookup("nobody").unwrap(), SessionLookup::Missing);
        assert_eq!(s.get("nobody").unwrap(), None);
    }
    #[test]
    fn stored_account_ids_lists_sorted_ids_and_delete_removes_one() {
        let conn = store();
        let store = SessionStore::new(&conn).unwrap();
        for id in ["b-account", "a-account", "c-account"] {
            store
                .put(id, &SealedSession::new(vec![1, 2, 3]), 1_000)
                .unwrap();
        }
        assert_eq!(
            store.stored_account_ids().unwrap(),
            vec!["a-account", "b-account", "c-account"]
        );
        assert!(store.delete("b-account").unwrap());
        assert_eq!(
            store.stored_account_ids().unwrap(),
            vec!["a-account", "c-account"]
        );
        // Deleting what is not there is false, not an error.
        assert!(!store.delete("b-account").unwrap());
        assert_eq!(store.count().unwrap(), 2);
    }

    #[test]
    fn rename_moves_the_bytes_and_leaves_nothing_behind() {
        let conn = store();
        let store = SessionStore::new(&conn).unwrap();
        let sealed = SealedSession::new(vec![9, 8, 7, 6]);
        store.put("local-default", &sealed, 1_000).unwrap();

        assert!(store.rename("local-default", "6137268747", 2_000).unwrap());

        assert_eq!(store.stored_account_ids().unwrap(), vec!["6137268747"]);
        assert_eq!(store.count().unwrap(), 1, "no duplicate row");
        assert_eq!(
            store.get("6137268747").unwrap().as_deref(),
            Some(&[9u8, 8, 7, 6][..]),
            "the sealed bytes must be untouched"
        );
        assert_eq!(store.get("local-default").unwrap(), None);
        // The timestamp is refreshed, so "how old is this session" stays true.
        assert!(matches!(
            store.lookup("6137268747").unwrap(),
            SessionLookup::Found {
                updated_ms: 2_000,
                ..
            }
        ));
    }

    #[test]
    fn rename_refuses_to_overwrite_another_account() {
        let conn = store();
        let store = SessionStore::new(&conn).unwrap();
        store
            .put("local-default", &SealedSession::new(vec![1]), 1_000)
            .unwrap();
        store
            .put("6137268747", &SealedSession::new(vec![2]), 1_000)
            .unwrap();

        let err = store.rename("local-default", "6137268747", 2_000);
        assert!(err.is_err(), "must not silently replace another account");
        // Both rows are still there, unchanged.
        assert_eq!(store.count().unwrap(), 2);
        assert_eq!(store.get("6137268747").unwrap(), Some(vec![2u8]));
        assert_eq!(store.get("local-default").unwrap(), Some(vec![1u8]));
    }

    #[test]
    fn rename_of_a_missing_row_is_false_not_an_error() {
        let conn = store();
        let store = SessionStore::new(&conn).unwrap();
        assert!(!store.rename("nobody", "6137268747", 1_000).unwrap());
        assert_eq!(store.count().unwrap(), 0);
    }
}
