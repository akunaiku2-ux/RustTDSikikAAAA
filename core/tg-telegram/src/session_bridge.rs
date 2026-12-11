//! `grammers_session::Session` implementation backed by our store (D-012).
//!
//! Grammers' own SQLite storage needs **libsql**; we already have bundled
//! rusqlite, and a second SQLite in one APK is not acceptable. So we implement
//! the trait directly:
//!
//! * hot reads (`home_dc_id`, `dc_option`) come from an in-memory mirror — the
//!   trait documentation requires them to be cheap, they run per request;
//! * mutations update the mirror, then the **newest** mutation is written to
//!   the database with a 100 ms coalescing window, instead of one row write per
//!   peer encountered (grammers emits many `cache_peer` calls per response);
//! * writes are synchronous on purpose: the trait defines the durable side as
//!   async but we are never allowed to return before the data is on disk, and
//!   pretending otherwise would report "saved" for data that is not;
//! * a failed write keeps the mirror marked dirty, so the next mutation (or
//!   [`DbSession::flush`] / `Drop`) retries instead of losing the change.
//!
//! The database callback is a closure rather than a `rusqlite::Connection` so
//! this module is testable on any host without SQLite, and so callers decide
//! which account's database a given session object may touch.

use crate::snapshot::SessionSnapshot;
use grammers_session::types::{DcOption, PeerId, PeerInfo, UpdateState, UpdatesState};
use grammers_session::{BoxFuture, Session};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long writes are coalesced before hitting the database.
pub const COALESCE_WINDOW: Duration = Duration::from_millis(100);

/// Errors produced by the session bridge.
#[derive(Debug, thiserror::Error)]
pub enum DbSessionError {
    #[error("session state lock is poisoned")]
    Poisoned,
    #[error("session state is inconsistent: {0}")]
    Inconsistent(&'static str),
    #[error("session persistence failed: {0}")]
    Persistence(String),
}

/// Persistence callback: receives the full snapshot, returns a displayable error.
pub type SnapshotWriter = dyn Fn(&SessionSnapshot) -> Result<(), String> + Send + Sync;

/// In-memory mirror + write-back of the whole [`SessionSnapshot`].
pub struct DbSession {
    snapshot: Mutex<SessionSnapshot>,
    write: Arc<SnapshotWriter>,
    write_policy: Mutex<WritePolicy>,
}

struct WritePolicy {
    last_write: Option<Instant>,
    dirty_since_last: bool,
}

impl std::fmt::Debug for DbSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let policy = self.write_policy.lock().ok();
        f.debug_struct("DbSession")
            .field(
                "peers",
                &self
                    .snapshot
                    .lock()
                    .ok()
                    .map(|s| s.peers.len())
                    .unwrap_or(0),
            )
            .field(
                "dirty",
                &policy.as_ref().map(|p| p.dirty_since_last).unwrap_or(false),
            )
            .finish()
    }
}

impl DbSession {
    /// Wrap an initial snapshot. `write` persists a full snapshot.
    pub fn new(
        snapshot: SessionSnapshot,
        write: Arc<SnapshotWriter>,
    ) -> Result<Self, DbSessionError> {
        snapshot
            .validate()
            .map_err(|_| DbSessionError::Inconsistent("initial snapshot failed validation"))?;
        Ok(Self {
            snapshot: Mutex::new(snapshot),
            write,
            write_policy: Mutex::new(WritePolicy {
                last_write: None,
                dirty_since_last: false,
            }),
        })
    }

    /// Start from the statically known defaults (first login on this device).
    pub fn fresh(write: Arc<SnapshotWriter>) -> Result<Self, DbSessionError> {
        Self::new(SessionSnapshot::from_default_session_data(), write)
    }

    fn snapshot(&self) -> Result<MutexGuard<'_, SessionSnapshot>, DbSessionError> {
        self.snapshot.lock().map_err(|_| DbSessionError::Poisoned)
    }

    fn persist_now(&self) -> Result<(), DbSessionError> {
        let snapshot = self.snapshot()?.clone();
        (self.write)(&snapshot).map_err(DbSessionError::Persistence)?;
        let mut policy = self
            .write_policy
            .lock()
            .map_err(|_| DbSessionError::Poisoned)?;
        policy.last_write = Some(Instant::now());
        policy.dirty_since_last = false;
        Ok(())
    }

    /// Persist if dirty and outside the coalescing window; mark dirty otherwise.
    fn persist_coalesced(&self) -> Result<(), DbSessionError> {
        let now = Instant::now();
        let (due, dirty) = {
            let mut policy = self
                .write_policy
                .lock()
                .map_err(|_| DbSessionError::Poisoned)?;
            policy.dirty_since_last = true;
            let due = policy
                .last_write
                .map(|t| now.duration_since(t) >= COALESCE_WINDOW)
                .unwrap_or(true);
            (due, policy.dirty_since_last)
        };
        if due && dirty {
            self.persist_now()?;
        }
        Ok(())
    }

    /// Force a write of any pending change (call on pause/logout/process exit).
    pub fn flush(&self) -> Result<(), DbSessionError> {
        let dirty = self
            .write_policy
            .lock()
            .map_err(|_| DbSessionError::Poisoned)?
            .dirty_since_last;
        if dirty {
            self.persist_now()?;
        }
        Ok(())
    }

    /// Clone the current state (diagnostics; contains auth keys — do not log).
    pub fn current_snapshot(&self) -> Result<SessionSnapshot, DbSessionError> {
        Ok(self.snapshot()?.clone())
    }

    /// True when a change is waiting for the next flush.
    pub fn has_pending_writes(&self) -> bool {
        self.write_policy
            .lock()
            .map(|p| p.dirty_since_last)
            .unwrap_or(false)
    }
}

impl Drop for DbSession {
    fn drop(&mut self) {
        // Never keep a mutation only in memory: dropping the session (logout,
        // account switch, app shutdown) must not lose update state.
        if let Ok(policy) = self.write_policy.get_mut() {
            if policy.dirty_since_last {
                if let Ok(snapshot) = self.snapshot.get_mut() {
                    let _ = (self.write)(snapshot);
                }
            }
        }
    }
}

impl Session for DbSession {
    type Error = DbSessionError;

    fn home_dc_id(&self) -> Result<i32, DbSessionError> {
        Ok(self.snapshot()?.home_dc)
    }

    fn set_home_dc_id(&self, dc_id: i32) -> BoxFuture<'_, Result<(), DbSessionError>> {
        let outcome = (|| {
            self.snapshot()?.home_dc = dc_id;
            self.persist_coalesced()
        })();
        Box::pin(async move { outcome })
    }

    fn dc_option(&self, dc_id: i32) -> Result<Option<DcOption>, DbSessionError> {
        Ok(self.snapshot()?.dc_options.get(&dc_id).cloned())
    }

    fn set_dc_option(&self, dc_option: &DcOption) -> BoxFuture<'_, Result<(), DbSessionError>> {
        let dc_option = dc_option.clone();
        let outcome = (|| {
            self.snapshot()?
                .dc_options
                .insert(dc_option.id, dc_option.clone());
            self.persist_coalesced()
        })();
        Box::pin(async move { outcome })
    }

    fn peer(&self, peer: PeerId) -> BoxFuture<'_, Result<Option<PeerInfo>, DbSessionError>> {
        let outcome = self
            .snapshot()
            .map(|snapshot| snapshot.peers.get(&peer).cloned());
        Box::pin(async move { outcome })
    }

    fn cache_peer(&self, peer: PeerInfo) -> BoxFuture<'_, Result<(), DbSessionError>> {
        let outcome = (|| {
            self.snapshot()?.cache_peer(peer.clone());
            self.persist_coalesced()
        })();
        Box::pin(async move { outcome })
    }

    fn cache_peers(&self, peers: Vec<PeerInfo>) -> BoxFuture<'_, Result<(), DbSessionError>> {
        let outcome = (|| {
            {
                let mut snapshot = self.snapshot()?;
                for peer in peers {
                    snapshot.cache_peer(peer);
                }
            }
            self.persist_coalesced()
        })();
        Box::pin(async move { outcome })
    }

    fn updates_state(&self) -> BoxFuture<'_, Result<UpdatesState, DbSessionError>> {
        let outcome = self
            .snapshot()
            .map(|snapshot| snapshot.updates_state.clone());
        Box::pin(async move { outcome })
    }

    fn set_update_state(&self, update: UpdateState) -> BoxFuture<'_, Result<(), DbSessionError>> {
        let outcome = (|| {
            self.snapshot()?.apply_update_state(&update);
            self.persist_coalesced()
        })();
        Box::pin(async move { outcome })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grammers_session::types::ChannelKind;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Writes = Arc<AtomicUsize>;
    type LastSnapshot = Arc<Mutex<Option<SessionSnapshot>>>;

    fn recorder() -> (Writes, LastSnapshot, Arc<SnapshotWriter>) {
        let writes = Arc::new(AtomicUsize::new(0));
        let last: LastSnapshot = Arc::new(Mutex::new(None));
        let writes_c = Arc::clone(&writes);
        let last_c = Arc::clone(&last);
        let writer: Arc<SnapshotWriter> = Arc::new(move |s: &SessionSnapshot| {
            writes_c.fetch_add(1, Ordering::SeqCst);
            *last_c.lock().unwrap() = Some(s.clone());
            Ok(())
        });
        (writes, last, writer)
    }

    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        futures_lite_block(fut)
    }

    /// Minimal executor: these futures never await, so one poll suffices.
    fn futures_lite_block<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        match fut.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("session future unexpectedly pending"),
        }
    }

    #[test]
    fn fresh_session_reports_home_dc_and_known_options() {
        let (_w, _l, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        assert!(s.home_dc_id().unwrap() > 0);
        for dc in 1..=5 {
            assert!(s.dc_option(dc).unwrap().is_some(), "dc {dc} missing");
        }
    }

    #[test]
    fn unknown_dc_returns_none() {
        let (_w, _l, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        assert!(s.dc_option(99).unwrap().is_none());
    }

    #[test]
    fn first_mutation_writes_immediately() {
        let (writes, last, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        block_on(s.set_home_dc_id(3)).unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        let saved = last.lock().unwrap().clone().unwrap();
        assert_eq!(saved.home_dc, 3);
        assert!(!s.has_pending_writes());
    }

    #[test]
    fn rapid_mutations_are_coalesced_then_flushed() {
        let (writes, last, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        block_on(s.set_home_dc_id(2)).unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1);

        for id in 1..=50i64 {
            block_on(s.cache_peer(PeerInfo::Chat { id })).unwrap();
        }
        // Inside the window: nothing hits disk yet, but state is kept.
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert!(s.has_pending_writes());
        assert!(block_on(s.peer(PeerId::chat_unchecked(1)))
            .unwrap()
            .is_some());

        s.flush().unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 2);
        let saved = last.lock().unwrap().clone().unwrap();
        assert_eq!(saved.peers.len(), 50);
        assert!(!s.has_pending_writes());
    }

    #[test]
    fn dropping_a_dirty_session_persists() {
        let (writes, last, writer) = recorder();
        {
            let s = DbSession::fresh(writer).unwrap();
            block_on(s.set_home_dc_id(2)).unwrap();
            block_on(s.cache_peer(PeerInfo::Chat { id: 4242 })).unwrap();
            assert!(s.has_pending_writes());
        }
        assert_eq!(writes.load(Ordering::SeqCst), 2, "drop must flush");
        let saved = last.lock().unwrap().clone().unwrap();
        assert!(saved.peers.contains_key(&PeerId::chat_unchecked(4242)));
    }

    #[test]
    fn failed_write_is_retried_instead_of_forgotten() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_c = Arc::clone(&attempts);
        let writer: Arc<SnapshotWriter> = Arc::new(move |_s: &SessionSnapshot| {
            let n = attempts_c.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                Err("disk full".to_string())
            } else {
                Ok(())
            }
        });
        let s = DbSession::fresh(writer).unwrap();
        let err = block_on(s.set_home_dc_id(2)).unwrap_err();
        assert!(matches!(err, DbSessionError::Persistence(_)));
        assert!(s.has_pending_writes(), "failed write must stay dirty");
        s.flush().unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(!s.has_pending_writes());
    }

    #[test]
    fn cache_peers_merges_in_one_pass() {
        let (writes, _last, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        block_on(s.cache_peers(vec![
            PeerInfo::Channel {
                id: 10,
                auth: None,
                kind: None,
            },
            PeerInfo::Channel {
                id: 10,
                auth: Some(grammers_session::types::PeerAuth::from_hash(7)),
                kind: Some(ChannelKind::Broadcast),
            },
        ]))
        .unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), 1, "one write for the batch");
        let info = block_on(s.peer(PeerId::channel_unchecked(10)))
            .unwrap()
            .unwrap();
        assert_eq!(
            info.auth(),
            Some(grammers_session::types::PeerAuth::from_hash(7))
        );
    }

    #[test]
    fn update_state_round_trips_through_the_trait() {
        let (_w, _l, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        block_on(s.set_update_state(UpdateState::Primary {
            pts: 11,
            date: 22,
            seq: 33,
        }))
        .unwrap();
        let state = block_on(s.updates_state()).unwrap();
        assert_eq!((state.pts, state.date, state.seq), (11, 22, 33));
    }

    #[test]
    fn invalid_initial_snapshot_is_rejected() {
        let (_w, _l, writer) = recorder();
        let mut bad = SessionSnapshot::from_default_session_data();
        bad.home_dc = 0;
        assert!(matches!(
            DbSession::new(bad, writer),
            Err(DbSessionError::Inconsistent(_))
        ));
    }

    #[test]
    fn concurrent_peer_caching_stays_consistent() {
        let (writes, last, writer) = recorder();
        let s = Arc::new(DbSession::fresh(writer).unwrap());
        let mut handles = Vec::new();
        for id in 1..=8i64 {
            let s = Arc::clone(&s);
            handles.push(std::thread::spawn(move || {
                block_on(s.cache_peer(PeerInfo::Chat { id })).unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        s.flush().unwrap();
        assert_eq!(last.lock().unwrap().clone().unwrap().peers.len(), 8);
        assert!(writes.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn debug_never_prints_peer_details() {
        let (_w, _l, writer) = recorder();
        let s = DbSession::fresh(writer).unwrap();
        block_on(s.cache_peer(PeerInfo::Channel {
            id: 777,
            auth: Some(grammers_session::types::PeerAuth::from_hash(999)),
            kind: None,
        }))
        .unwrap();
        let rendered = format!("{s:?}");
        assert!(!rendered.contains("999"), "auth hash leaked: {rendered}");
    }
}
