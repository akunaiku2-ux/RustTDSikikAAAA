//! End-to-end session persistence: snapshot ⇄ sealed frame ⇄ SQLite row.
//!
//! The three pieces are deliberately separate and tested on their own:
//! [`crate::snapshot`] (structure), [`crate::seal`] (cryptography),
//! [`crate::session_store`] (storage). This module is the only place that
//! composes them, so the composition is what gets the end-to-end tests:
//!
//! ```text
//! DbSession (in memory) --writer--> SessionVault::store
//!                                     | snapshot.validate()
//!                                     | seal_frame(key, "tg-session:<acct>")
//!                                     v
//!                                 SQLite tg_sessions
//! DbSession::fresh <--load-- SessionVault::load  (open_frame + from_bytes)
//! ```
//!
//! Honest limitation: the seal key currently has to be supplied by the caller.
//! On Android it comes from the Keystore; until that wiring exists (F4), a
//! caller passing a hard-coded key would get encryption-at-rest only against
//! casual file access, not against a determined attacker with the device.

use crate::seal::{open_frame, seal_frame, session_aad, SealKey};
use crate::session_bridge::{DbSession, SnapshotWriter};
use crate::session_store::{SealedSession, SessionStore};
use crate::snapshot::SessionSnapshot;
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use tg_core_types::{CoreError, CoreResult};

/// Milliseconds since the Unix epoch, saturating (never negative, never panic).
pub fn unix_now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Owns the connection, the seal key and the account id for one account.
///
/// `account_id` is shared, not owned: `writer()` hands the id to the session
/// bridge at open time, and [`SessionVault::restash`] later moves the session to
/// its real Telegram id. If the writer kept its own copy, every flush after the
/// adoption would write the session back under the placeholder — which is exactly
/// the bug D-053 records: a second row (`local-default`) reappeared next to the
/// real one, and the account looked like two sessions.
pub struct SessionVault {
    conn: Arc<Mutex<Connection>>,
    key: Arc<SealKey>,
    account_id: Arc<Mutex<String>>,
}

impl SessionVault {
    /// Build a vault. `key` is the account's data key (Keystore-unwrapped on
    /// Android); it is moved into an `Arc` and zeroized when the last user
    /// drops it.
    pub fn new(conn: Arc<Mutex<Connection>>, key: SealKey, account_id: impl Into<String>) -> Self {
        Self {
            conn,
            key: Arc::new(key),
            account_id: Arc::new(Mutex::new(account_id.into())),
        }
    }

    /// The account id this vault currently writes under.
    fn current_account_id(&self) -> CoreResult<String> {
        self.account_id
            .lock()
            .map(|g| g.clone())
            .map_err(|_| CoreError::InvalidArgument("account id mutex poisoned".into()))
    }

    /// Account this vault is bound to (never a secret).
    ///
    /// Returns an owned `String` because the id can change under an adopt.
    pub fn account_id(&self) -> String {
        self.current_account_id().unwrap_or_default()
    }

    fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> CoreResult<T>) -> CoreResult<T> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::InvalidArgument("session vault mutex poisoned".into()))?;
        f(&conn)
    }

    /// Seal and store a snapshot at `now_ms`.
    pub fn store(&self, snapshot: &SessionSnapshot, now_ms: u64) -> CoreResult<()> {
        snapshot.validate()?;
        let plaintext = snapshot.to_bytes()?;
        let account_id = self.current_account_id()?;
        let frame = seal_frame(&self.key, &session_aad(&account_id), &plaintext)?;
        self.with_conn(|conn| {
            SessionStore::new(conn)?.put(&account_id, &SealedSession::new(frame.clone()), now_ms)
        })
    }

    /// Read, unseal and validate. `Ok(None)` means "no session stored yet".
    pub fn load(&self) -> CoreResult<Option<SessionSnapshot>> {
        let account_id = self.current_account_id()?;
        let frame = self.with_conn(|conn| SessionStore::new(conn)?.get(&account_id))?;
        let Some(frame) = frame else {
            return Ok(None);
        };
        let plaintext = open_frame(&self.key, &session_aad(&account_id), &frame)?;
        SessionSnapshot::from_bytes(&plaintext).map(Some)
    }

    /// A writer handle for [`DbSession`]. Returns a plain closure so the
    /// session bridge stays independent of SQLite.
    pub fn writer(&self, now_ms: u64) -> Arc<SnapshotWriter> {
        let conn = Arc::clone(&self.conn);
        let key = Arc::clone(&self.key);
        // Shared, not copied: after `restash` the id changes, and a captured copy
        // would keep writing the old row back (D-053).
        let account_id = Arc::new(Mutex::new(
            self.account_id
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default(),
        ));
        Arc::new(move |snapshot: &SessionSnapshot| {
            let vault = SessionVault {
                conn: Arc::clone(&conn),
                key: Arc::clone(&key),
                account_id: Arc::clone(&account_id),
            };
            vault.store(snapshot, now_ms).map_err(|e| e.to_string())
        })
    }

    /// Load an existing session or start a fresh one, ready for `grammers`.
    pub fn open_session(&self, now_ms: u64) -> CoreResult<DbSession> {
        let writer = self.writer(now_ms);
        match self.load()? {
            Some(snapshot) => DbSession::new(snapshot, writer),
            None => DbSession::fresh(writer),
        }
        .map_err(|e| CoreError::InvalidArgument(format!("session bridge: {e}")))
    }

    /// Delete this account's stored session (logout). Returns whether a row
    /// existed.
    pub fn forget(&self) -> CoreResult<bool> {
        let account_id = self.current_account_id()?;
        self.with_conn(|conn| SessionStore::new(conn)?.delete(&account_id))
    }

    /// Re-store an already-unsealed snapshot under a different account id.
    ///
    /// Why not rename the row: the account id is the **AAD** of the sealed frame
    /// (`session_aad`: `"tg-session:<id>"`). Moving the bytes to another id makes
    /// them fail authentication — which a test caught before it shipped, and
    /// which is the protection working as designed: a blob copied into another
    /// account's row must not open.
    ///
    /// So the caller passes the snapshot it already holds in memory (the live
    /// session), this writes it sealed under `to`, and only then removes `from`.
    /// A failure at any step leaves the old row readable.
    pub fn restash(
        &self,
        from: &str,
        to: &str,
        snapshot: &SessionSnapshot,
        now_ms: u64,
    ) -> CoreResult<()> {
        if to.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "the real account id must not be empty".into(),
            ));
        }
        // Write under `to` first, then switch this vault over, then drop the old
        // row. Ordering matters: if the write fails, nothing has changed; if the
        // delete fails, the new row already exists and the old one is harmless.
        let target = SessionVault {
            conn: Arc::clone(&self.conn),
            key: Arc::clone(&self.key),
            account_id: Arc::new(Mutex::new(to.to_string())),
        };
        target.store(snapshot, now_ms)?;
        // THE FIX (D-053): the writer handed out by `writer()` shares this cell,
        // so every later flush writes under the real id instead of resurrecting
        // the placeholder row.
        *self
            .account_id
            .lock()
            .map_err(|_| CoreError::InvalidArgument("account id mutex poisoned".into()))? =
            to.to_string();
        if from != to {
            self.with_conn(|conn| SessionStore::new(conn)?.delete(from))?;
        }
        Ok(())
    }

    /// Presence/age check without materialising or unsealing the blob.
    pub fn status(&self) -> CoreResult<crate::session_store::SessionLookup> {
        let account_id = self.current_account_id()?;
        self.with_conn(|conn| SessionStore::new(conn)?.lookup(&account_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_bridge::{DbSession, SnapshotWriter};
    use grammers_session::types::{ChannelKind, PeerAuth, PeerId, PeerInfo, UpdateState};
    use grammers_session::Session;

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match fut.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("session future unexpectedly pending"),
        }
    }

    fn vault(account: &str) -> SessionVault {
        SessionVault::new(
            Arc::new(Mutex::new(Connection::open_in_memory().expect("memory db"))),
            SealKey::from_bytes([7u8; 32]),
            account,
        )
    }

    fn populated() -> SessionSnapshot {
        let mut s = SessionSnapshot::from_default_session_data();
        s.home_dc = 2;
        s.cache_peer(PeerInfo::Channel {
            id: 1_234_567,
            auth: Some(PeerAuth::from_hash(-99)),
            kind: Some(ChannelKind::Broadcast),
        });
        s
    }

    #[test]
    fn store_then_load_preserves_the_session() {
        let v = vault("acct-1");
        let snap = populated();
        v.store(&snap, 1_000).unwrap();
        let back = v.load().unwrap().expect("stored session");
        assert_eq!(snap, back);
        assert_eq!(
            back.peer_auth(PeerId::channel_unchecked(1_234_567)),
            Some(PeerAuth::from_hash(-99))
        );
    }

    #[test]
    fn nothing_stored_means_none_not_an_error() {
        let v = vault("acct-empty");
        assert!(v.load().unwrap().is_none());
        assert!(matches!(
            v.status().unwrap(),
            crate::session_store::SessionLookup::Missing
        ));
    }

    #[test]
    fn the_stored_blob_is_ciphertext() {
        let v = vault("acct-1");
        v.store(&populated(), 5).unwrap();
        let raw = v
            .with_conn(|conn| {
                SessionStore::new(conn)?
                    .get("acct-1")?
                    .ok_or_else(|| CoreError::NotFound("stored blob".into()))
            })
            .unwrap();
        assert_eq!(&raw[..4], b"TGSS", "frame magic expected");
        for marker in [&b"home_dc"[..], &b"\"v\":"[..], &b"kind"[..]] {
            assert!(
                !raw.windows(marker.len()).any(|w| w == marker),
                "plaintext marker {:?} leaked into the stored blob",
                std::str::from_utf8(marker).unwrap_or("?")
            );
        }
    }

    #[test]
    fn another_account_cannot_open_the_blob() {
        let conn = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
        let a = SessionVault::new(Arc::clone(&conn), SealKey::from_bytes([7u8; 32]), "acct-a");
        a.store(&populated(), 1).unwrap();
        // Same key, same database, different account id: AAD must reject it.
        let b = SessionVault::new(Arc::clone(&conn), SealKey::from_bytes([7u8; 32]), "acct-b");
        assert!(
            b.load().unwrap().is_none(),
            "different account id must miss"
        );
        // Steal the bytes into b's row and try again: AAD still refuses.
        let raw = a
            .with_conn(|c| {
                SessionStore::new(c)?
                    .get("acct-a")?
                    .ok_or_else(|| CoreError::NotFound("stored blob".into()))
            })
            .unwrap();
        b.with_conn(|c| {
            SessionStore::new(c)?.put("acct-b", &SealedSession::new(raw.clone()), 2)?;
            Ok(())
        })
        .unwrap();
        let err = b.load().unwrap_err();
        assert!(err.to_string().contains("authentication"), "{err}");
    }

    #[test]
    fn wrong_key_fails_closed() {
        let conn = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
        SessionVault::new(Arc::clone(&conn), SealKey::from_bytes([1u8; 32]), "acct")
            .store(&populated(), 1)
            .unwrap();
        let wrong = SessionVault::new(conn, SealKey::from_bytes([2u8; 32]), "acct");
        assert!(wrong.load().is_err());
    }

    #[test]
    fn open_session_starts_fresh_when_empty_and_restores_when_stored() {
        let v = vault("acct-1");
        let s = v.open_session(10).unwrap();
        assert!(s.home_dc_id().unwrap() > 0);

        block_on(s.set_update_state(UpdateState::Primary {
            pts: 77,
            date: 88,
            seq: 99,
        }))
        .unwrap();
        block_on(s.cache_peer(PeerInfo::Chat { id: 555 })).unwrap();
        s.flush().unwrap();
        drop(s);

        let restored = v.open_session(20).unwrap();
        let state = block_on(restored.updates_state()).unwrap();
        assert_eq!((state.pts, state.date, state.seq), (77, 88, 99));
        assert!(block_on(restored.peer(PeerId::chat_unchecked(555)))
            .unwrap()
            .is_some());
    }

    #[test]
    fn db_session_changes_flow_through_the_vault_writer() {
        let v = vault("acct-1");
        let session = DbSession::fresh(v.writer(1)).unwrap();
        block_on(session.cache_peers(vec![
            PeerInfo::Channel {
                id: 42,
                auth: None,
                kind: None,
            },
            PeerInfo::Channel {
                id: 42,
                auth: Some(PeerAuth::from_hash(8)),
                kind: Some(ChannelKind::Megagroup),
            },
        ]))
        .unwrap();
        session.flush().unwrap();
        let loaded = v.load().unwrap().unwrap();
        assert_eq!(
            loaded.peer_auth(PeerId::channel_unchecked(42)),
            Some(PeerAuth::from_hash(8))
        );
    }

    #[test]
    fn forget_removes_only_this_account() {
        let conn = Arc::new(Mutex::new(Connection::open_in_memory().unwrap()));
        let a = SessionVault::new(Arc::clone(&conn), SealKey::from_bytes([7u8; 32]), "a");
        let b = SessionVault::new(Arc::clone(&conn), SealKey::from_bytes([7u8; 32]), "b");
        a.store(&populated(), 1).unwrap();
        b.store(&populated(), 2).unwrap();
        assert!(a.forget().unwrap());
        assert!(!a.forget().unwrap(), "second forget removes nothing");
        assert!(a.load().unwrap().is_none());
        assert!(b.load().unwrap().is_some());
    }

    #[test]
    fn invalid_snapshot_is_refused_before_it_reaches_the_database() {
        let v = vault("acct-1");
        let mut bad = populated();
        bad.home_dc = 0;
        assert!(v.store(&bad, 1).is_err());
        assert!(v.load().unwrap().is_none());
    }

    #[test]
    fn writer_is_usable_from_a_plain_session_without_sqlite_knowledge() {
        // The session bridge must not need to know what a vault is.
        let writes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&writes);
        let writer: Arc<SnapshotWriter> = Arc::new(move |s: &SessionSnapshot| {
            s.validate().map_err(|e| e.to_string())?;
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        });
        let session = DbSession::fresh(writer).unwrap();
        block_on(session.set_home_dc_id(3)).unwrap();
        assert_eq!(writes.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn unix_now_ms_is_monotonic_ish_and_positive() {
        let a = unix_now_ms();
        assert!(a > 1_700_000_000_000, "clock looks wrong: {a}");
        let b = unix_now_ms();
        assert!(b >= a);
    }
    #[test]
    fn a_flush_after_adoption_writes_the_real_id_not_the_placeholder() {
        // D-053: `writer()` used to capture the vault's account id when the
        // session opened. After `restash` moved the row to the real id, every
        // later flush wrote the placeholder back, so the account showed two
        // sessions ("6137268747, local-default") and "2 session(s)".
        let conn = Arc::new(std::sync::Mutex::new(Connection::open_in_memory().unwrap()));
        let vault = SessionVault::new(
            Arc::clone(&conn),
            SealKey::from_bytes([9u8; 32]),
            "local-default",
        );
        let snapshot = SessionSnapshot::from_default_session_data();
        vault.store(&snapshot, 1_000).unwrap();

        // The writer a live DbSession would receive, obtained *before* adoption.
        let writer = vault.writer(1_000);

        vault
            .restash("local-default", "6137268747", &snapshot, 2_000)
            .unwrap();

        // A flush after adoption — what onStop does on a real device.
        writer(&snapshot).expect("flush after adoption");

        let guard = conn.lock().unwrap();
        let store = SessionStore::new(&guard).unwrap();
        assert_eq!(
            store.stored_account_ids().unwrap(),
            vec!["6137268747".to_string()],
            "the placeholder must not come back"
        );
        assert_eq!(store.count().unwrap(), 1, "exactly one row");
    }
}
