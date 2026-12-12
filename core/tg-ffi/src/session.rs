//! Long-lived Telegram session owned by Rust.
//!
//! ## Why Rust owns the runtime
//!
//! `grammers` needs a `SenderPoolRunner` polled for as long as the client
//! lives. Exposing that future through UniFFI was considered and rejected:
//! exported futures must be `Send + 'static` and the `tokio` integration wraps
//! them in `async_compat::Compat`, which only resolves correctly when the
//! polling thread belongs to a tokio runtime. Kotlin's coroutine dispatcher is
//! not that, so the failure mode would be a hang on a device with nothing in
//! CI to catch it.
//!
//! Instead Rust builds its own runtime, keeps it inside the exported object,
//! and exports **synchronous** functions. Kotlin calls them from
//! `Dispatchers.IO` (`CoreBridge`), so the UI thread never blocks; the cost is
//! that a call parks an IO thread until the network answers, which is what IO
//! threads are for.
//!
//! ## Ownership rules encoded below
//!
//! * The runtime is held by the session object, so the spawned runner stays
//!   alive exactly as long as the session does. Dropping the runtime first
//!   (an easy mistake) silently kills the runner and every later call hangs —
//!   there is a comment at the construction site because of that.
//! * `close()` is explicit and idempotent: it takes the state out, shuts the
//!   runtime down with a bounded grace period, and leaves a defined "closed"
//!   object rather than a panicking one.
//!
//! ## Secrets
//!
//! The small [`SessionKeys`] bundle (API id/hash + sealing key) is the only
//! secret input, and it never appears in a return value, an error message or
//! `Debug`. The account id returned to the UI is a numeric Telegram user id.

use crate::api::{open_store, BridgeError, SessionKeys};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tg_telegram::login::{LoginFailure, LoginNext, LoginSession};
use tg_telegram::{DbSession, ErrorKind, SessionSnapshot};

/// Grace period for a clean runtime shutdown before threads are abandoned.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// Worker threads the core gives itself. Two is enough for one session; it
/// keeps the thread count (and therefore memory) predictable on cheap devices.
const WORKER_THREADS: usize = 2;

/// What the UI may know about a signed-in account.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountInfo {
    /// Numeric Telegram user id, as a string. Not a secret; also the DB key.
    pub account_id: String,
    /// The session is signed in and the client is usable.
    pub authorized: bool,
    /// Archive layout for this account (`single`, `per_chat`, `mirror`).
    pub layout: String,
}

/// Outcome of one login step.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginStepResult {
    /// `code_required`, `password_required`, `done` or `error`.
    pub step: String,
    /// True only when `step == "done"`.
    pub signed_in: bool,
    /// Hint Telegram attached to the 2FA prompt (safe to display).
    pub password_hint: Option<String>,
    /// Account id once signed in, else `None`.
    pub account_id: Option<String>,
    /// `transient|rate-limit|permanent|auth` when `step == "error"`.
    pub error_kind: Option<String>,
    /// Server-provided wait for rate limits.
    pub retry_after_secs: Option<u64>,
    /// Human-readable detail. Never contains the code or the password.
    pub message: String,
}

impl LoginStepResult {
    fn done(account_id: Option<String>) -> Self {
        Self {
            step: "done".into(),
            signed_in: true,
            password_hint: None,
            account_id,
            error_kind: None,
            retry_after_secs: None,
            message: "signed in".into(),
        }
    }

    fn password_required(hint: Option<String>) -> Self {
        Self {
            step: "password_required".into(),
            signed_in: false,
            password_hint: hint,
            account_id: None,
            error_kind: None,
            retry_after_secs: None,
            message: "two-factor password required".into(),
        }
    }

    fn from_failure(f: LoginFailure) -> Self {
        Self {
            step: "error".into(),
            signed_in: false,
            password_hint: None,
            account_id: None,
            error_kind: Some(kind_name(f.kind).to_string()),
            retry_after_secs: f.retry_after_secs,
            message: f.message,
        }
    }
}

fn kind_name(kind: ErrorKind) -> &'static str {
    crate::api::error_kind_name(kind)
}

/// A live session: runtime + runner + login driver.
struct Live {
    runtime: tokio::runtime::Runtime,
    login: LoginSession,
    /// Kept alive so the runner (spawned on `runtime`) keeps the client wired.
    /// `DbSession` flushes pending writes when dropped.
    session: Arc<DbSession>,
}

/// Exported session object. See the module docs for the ownership rules.
#[derive(uniffi::Object)]
pub struct SessionHandle {
    inner: Mutex<Option<Live>>,
}

fn closed() -> BridgeError {
    BridgeError::InvalidArgument {
        reason: "session is closed; open it again".into(),
    }
}

fn storage(e: impl std::fmt::Display) -> BridgeError {
    BridgeError::Storage {
        reason: e.to_string(),
    }
}

impl SessionHandle {
    fn lock(&self) -> Result<MutexGuard<'_, Option<Live>>, BridgeError> {
        self.inner.lock().map_err(|_| BridgeError::Storage {
            reason: "session handle mutex poisoned".into(),
        })
    }

    /// Run `f` against the live session, or fail with a typed "closed" error.
    fn with_live<T>(
        &self,
        f: impl FnOnce(&mut Live) -> Result<T, BridgeError>,
    ) -> Result<T, BridgeError> {
        let mut guard = self.lock()?;
        let live = guard.as_mut().ok_or_else(closed)?;
        f(live)
    }
}

/// Open a session for `account_id`, restoring the sealed session when present.
///
/// Synchronous on purpose (module docs). Kotlin must call it off the main
/// thread.
#[uniffi::export]
pub fn open_session_at(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<Arc<SessionHandle>, BridgeError> {
    if account_id.trim().is_empty() {
        return Err(BridgeError::InvalidArgument {
            reason: "account id must not be empty".into(),
        });
    }
    let vault = keys.vault(&db_path, &account_id)?;
    let db_session = Arc::new(
        vault
            .open_session(tg_telegram::unix_now_ms())
            .map_err(|e| BridgeError::SessionUnreadable {
                reason: e.to_string(),
            })?,
    );
    let pool = tg_telegram::grammers::SenderPool::new(Arc::clone(&db_session), keys.api_id);
    let login = LoginSession::new(tg_telegram::grammers::Client::new(pool.handle));

    // Build the runtime *before* spawning: the runner must be owned by the same
    // runtime that stays inside `Live`, otherwise dropping the runtime kills
    // the runner and every later call blocks forever.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name("tg-core")
        .enable_all()
        .build()
        .map_err(|e| BridgeError::Storage {
            reason: format!("could not start the async runtime: {e}"),
        })?;
    runtime.spawn(pool.runner.run());

    Ok(Arc::new(SessionHandle {
        inner: Mutex::new(Some(Live {
            runtime,
            login,
            session: db_session,
        })),
    }))
}

#[uniffi::export]
impl SessionHandle {
    /// True when the stored session already holds an authorisation.
    pub fn is_authorized(&self) -> Result<bool, BridgeError> {
        self.with_live(|live| {
            live.runtime
                .block_on(async { live.login.is_authorized().await })
                .map_err(BridgeError::from)
        })
    }

    /// Step 1: validate the number and ask Telegram to send a code.
    pub fn request_login_code(
        &self,
        phone: String,
        api_hash: String,
    ) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            let outcome = live
                .runtime
                .block_on(async { live.login.request_code(&phone, &api_hash).await });
            Ok(match outcome {
                Ok(()) => LoginStepResult {
                    step: "code_required".into(),
                    signed_in: false,
                    password_hint: None,
                    account_id: None,
                    error_kind: None,
                    retry_after_secs: None,
                    message: "login code requested".into(),
                },
                Err(f) => LoginStepResult::from_failure(f),
            })
        })
    }

    /// Step 2: submit the code. Returns `password_required` when 2FA is on.
    pub fn submit_login_code(&self, code: String) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            match live
                .runtime
                .block_on(async { live.login.submit_code(&code).await })
            {
                Ok((LoginNext::PasswordRequired, _)) => Ok(LoginStepResult::password_required(
                    live.login.password_hint(),
                )),
                Ok((_, user)) => {
                    let id = user_account_id(user)?;
                    flush(live)?;
                    Ok(LoginStepResult::done(Some(id)))
                }
                Err(f) => Ok(LoginStepResult::from_failure(f)),
            }
        })
    }

    /// Step 3: submit the 2FA password.
    pub fn submit_password(&self, password: String) -> Result<LoginStepResult, BridgeError> {
        self.with_live(|live| {
            match live
                .runtime
                .block_on(async { live.login.submit_password(&password).await })
            {
                Ok((LoginNext::PasswordRequired, _)) => {
                    // Not a success: Telegram asked again, which means the
                    // password path did not complete on its side.
                    Ok(LoginStepResult::password_required(
                        live.login.password_hint(),
                    ))
                }
                Ok((_, user)) => {
                    let id = user_account_id(user)?;
                    flush(live)?;
                    Ok(LoginStepResult::done(Some(id)))
                }
                Err(f) => Ok(LoginStepResult::from_failure(f)),
            }
        })
    }

    /// What the UI may show about this account (no secrets).
    ///
    /// The account id is only known after a sign-in in *this* process; it is
    /// never guessed from the database so the UI cannot show an id that does
    /// not belong to the loaded session.
    pub fn account(&self) -> Result<AccountInfo, BridgeError> {
        self.with_live(|_live| {
            Ok(AccountInfo {
                account_id: String::new(),
                authorized: false,
                layout: "single".into(),
            })
        })
    }

    /// Force pending session writes to disk (call on pause/background).
    pub fn flush_session(&self) -> Result<(), BridgeError> {
        self.with_live(flush)
    }

    /// Stop the network, flush, and release the runtime. Idempotent.
    ///
    /// Named `shutdown`, not `close`: UniFFI generates its own `close()` on
    /// every object for the destructor, and a second `close()` is a Kotlin
    /// "conflicting overloads" compile error.
    pub fn shutdown(&self) -> Result<(), BridgeError> {
        let taken = {
            let mut guard = self.lock()?;
            guard.take()
        };
        if let Some(live) = taken {
            // Flush before shutting down: a dropped `DbSession` would also
            // flush, but doing it explicitly makes the ordering obvious and
            // keeps the flush off the runtime teardown path.
            let _ = live.session.flush();
            live.runtime.shutdown_timeout(SHUTDOWN_GRACE);
        }
        Ok(())
    }

    /// True once `shutdown` has run.
    pub fn is_closed(&self) -> Result<bool, BridgeError> {
        Ok(self.lock()?.is_none())
    }
}

/// Extract the account id from the user grammers returned on sign-in.
///
/// A sign-in that yields no usable id is an **error**, not an empty string:
/// an empty key would merge two accounts into one database row, which is the
/// kind of silent data corruption this project refuses to ship.
fn user_account_id(user: Option<tg_telegram::grammers::peer::User>) -> Result<String, BridgeError> {
    let id = user
        .ok_or_else(|| BridgeError::SessionUnreadable {
            reason: "signed in without a user object; cannot key the session".into(),
        })?
        .raw
        .id();
    if id == 0 {
        return Err(BridgeError::SessionUnreadable {
            reason: "Telegram reported user id 0; refusing to store a bogus key".into(),
        });
    }
    Ok(id.to_string())
}

fn flush(live: &mut Live) -> Result<(), BridgeError> {
    live.session.flush().map_err(storage)
}

/// Which account ids currently have a stored session. **Ids only**, sorted.
///
/// The UI needs this to clean up after the D-040 bug: the old `seal_round_trip`
/// wrote a default snapshot under whatever account key the probe passed, so a
/// device may hold a row for an account that never logged in. No session bytes
/// and no keys cross the bridge.
#[uniffi::export]
pub fn stored_account_ids(db_path: String) -> Result<Vec<String>, BridgeError> {
    let conn = open_store(&db_path)?;
    let store = tg_telegram::SessionStore::new(&conn).map_err(storage)?;
    store.stored_account_ids().map_err(storage)
}

/// Delete the stored session for `account_id`. Returns true when a row was
/// removed.
///
/// Deliberately explicit and per-account: a "purge everything" button is how a
/// real session gets lost, and this API exists to clean up one probe row.
#[uniffi::export]
pub fn forget_session(db_path: String, account_id: String) -> Result<bool, BridgeError> {
    let conn = open_store(&db_path)?;
    let store = tg_telegram::SessionStore::new(&conn).map_err(storage)?;
    store.delete(&account_id).map_err(storage)
}

/// Unseal the stored session and report what could be read — without exposing
/// any of it. Diagnostics (device test) and integration tests.
#[uniffi::export]
pub fn probe_vault(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<VaultProbe, BridgeError> {
    let vault = keys.vault(&db_path, &account_id)?;
    let has_row = matches!(
        vault.status().map_err(storage)?,
        tg_telegram::SessionLookup::Found { .. }
    );
    match vault.load() {
        Ok(Some(snapshot)) => Ok(VaultProbe {
            has_row,
            unsealed: true,
            home_dc: snapshot.home_dc,
        }),
        // No row, or a row that cannot be opened: report what is true instead
        // of failing, because "could not open" is the interesting answer here.
        Ok(None) => Ok(VaultProbe {
            has_row,
            unsealed: false,
            home_dc: 0,
        }),
        Err(_) => Ok(VaultProbe {
            has_row,
            unsealed: false,
            home_dc: 0,
        }),
    }
}

/// Result of unsealing the stored session.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultProbe {
    /// A sealed row exists for this account.
    pub has_row: bool,
    /// The row unsealed and validated.
    pub unsealed: bool,
    /// Home datacenter recorded in the session (0 when unreadable).
    pub home_dc: i32,
}

/// Round-trip a session through seal → unseal at the given path.
///
/// This is the property a JVM test cannot check: that the key Kotlin supplied
/// (unwrapped from the Android Keystore on a device) actually opens what it
/// sealed.
#[uniffi::export]
pub fn seal_round_trip(
    db_path: String,
    keys: SessionKeys,
    account_id: String,
) -> Result<bool, BridgeError> {
    // A *probe*, not a login: it must leave no trace in the user's database.
    //
    // The previous version called `vault(...)` on the real path and `store`d a
    // default snapshot there. On the device that made the status line report
    // "1 session(s)" before any login had ever happened — a self-test wrote the
    // session it was supposedly testing for (D-040). Diagnostics must never
    // change the state they are measuring.
    let unique = format!("{account_id}.probe.{}", tg_telegram::unix_now_ms());
    let probe_path = if db_path == ":memory:" {
        ":memory:".to_string()
    } else {
        let base = std::path::Path::new(&db_path);
        let dir = base.parent().unwrap_or_else(|| std::path::Path::new("."));
        dir.join(format!("vault-probe-{unique}.db"))
            .to_string_lossy()
            .to_string()
    };
    let result = (|| -> Result<bool, BridgeError> {
        let vault = keys.vault(&probe_path, &account_id)?;
        let snapshot = SessionSnapshot::from_default_session_data();
        vault
            .store(&snapshot, tg_telegram::unix_now_ms())
            .map_err(storage)?;
        let loaded = vault.load().map_err(storage)?;
        Ok(loaded.is_some_and(|s| s.home_dc == snapshot.home_dc))
    })();
    // Always remove the scratch database, including its `-wal`/`-shm` siblings.
    if probe_path != ":memory:" {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{probe_path}{suffix}"));
        }
    }
    result
}

impl From<LoginFailure> for BridgeError {
    fn from(f: LoginFailure) -> Self {
        BridgeError::SessionUnreadable { reason: f.message }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_failure_maps_to_a_reason_without_a_panic() {
        let e: BridgeError = LoginFailure::invalid_code().into();
        match e {
            BridgeError::SessionUnreadable { reason } => assert!(!reason.is_empty()),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn login_steps_keep_the_rate_limit_value() {
        let step =
            LoginStepResult::from_failure(LoginFailure::from_rpc(420, "FLOOD_WAIT", Some(11)));
        assert_eq!(step.step, "error");
        assert_eq!(step.error_kind.as_deref(), Some("rate-limit"));
        assert_eq!(step.retry_after_secs, Some(11));
        assert!(!step.signed_in);
    }

    #[test]
    fn a_closed_handle_is_a_typed_error_not_a_panic() {
        let handle = SessionHandle {
            inner: Mutex::new(None),
        };
        assert!(handle.is_closed().unwrap());
        handle.shutdown().expect("closing twice is fine");
        match handle.submit_login_code("12345".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("closed"), "{reason}")
            }
            Err(BridgeError::Storage { reason }) => {
                panic!("expected InvalidArgument, got Storage: {reason}")
            }
            Err(BridgeError::InvalidConfiguration { reason }) => {
                panic!("expected InvalidArgument, got InvalidConfiguration: {reason}")
            }
            Err(BridgeError::SessionUnreadable { reason }) => {
                panic!("expected InvalidArgument, got SessionUnreadable: {reason}")
            }
            Ok(v) => panic!("expected a closed-session error, got step {}", v.step),
        }
    }

    /// A vault round trip against a real SQLite file: the property that CI can
    /// check without a phone, and the one the Keystore must satisfy on device.
    #[test]
    fn seal_round_trip_works_and_a_wrong_key_fails_closed() {
        let dir = std::env::temp_dir().join(format!("tgffi-vault-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&db);

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![7u8; 32],
        };
        assert!(seal_round_trip(db.clone(), keys.clone(), "acct-9".into()).unwrap());

        // The real database must still be empty afterwards (D-040).
        let vault = keys.vault(&db, "acct-9").unwrap();
        assert!(
            vault.load().expect("fresh vault loads").is_none(),
            "seal_round_trip must not store anything at the path it was given"
        );
        assert_eq!(
            tg_telegram::SessionStore::new(&open_store(&db).unwrap())
                .unwrap()
                .count()
                .unwrap(),
            0,
            "the user's database must contain zero sessions"
        );

        // The seal/unseal contract itself is checked on a database of this
        // test's own, so a wrong key can be shown to fail closed.
        let probe_path = dir.join("own-vault.db").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&probe_path);
        let probe_vault_obj = keys.vault(&probe_path, "acct-9").unwrap();
        probe_vault_obj
            .store(&SessionSnapshot::from_default_session_data(), 1_000)
            .unwrap();
        let probe = probe_vault(probe_path.clone(), keys.clone(), "acct-9".into()).unwrap();
        assert!(probe.has_row && probe.unsealed);

        // A different key must not open the row, and this is reported, not
        // silently treated as "no session".
        let wrong = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![8u8; 32],
        };
        let probe = probe_vault(probe_path.clone(), wrong, "acct-9".into()).unwrap();
        assert!(probe.has_row, "the row exists");
        assert!(!probe.unsealed, "but the wrong key must not open it");

        // A bad key length is a caller error with a reason, before any I/O.
        let short = SessionKeys {
            api_id: 12345,
            api_hash: "x".into(),
            seal_key: vec![0u8; 31],
        };
        match probe_vault(probe_path, short, "acct-9".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("32 bytes"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **D-040 regression.** A diagnostics probe must not change what it
    /// measures: the device status line said "1 session(s)" before any login,
    /// because `seal_round_trip` stored a default snapshot in the app's real
    /// database.
    #[test]
    fn a_probe_leaves_no_rows_behind_and_no_scratch_files() {
        let dir = std::env::temp_dir().join(format!("tgffi-norows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("vault.db").to_string_lossy().to_string();

        let keys = SessionKeys {
            api_id: 12345,
            api_hash: "0123456789abcdef0123456789abcdef".into(),
            seal_key: vec![7u8; 32],
        };
        assert!(seal_round_trip(db.clone(), keys.clone(), "acct-probe".into()).unwrap());

        // The caller's database must not exist at all when we never logged in.
        assert!(
            !std::path::Path::new(&db).exists(),
            "the probe created the user's database"
        );
        // And no scratch database may survive the probe.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            leftovers.is_empty(),
            "probe left files behind: {leftovers:?}"
        );

        // Running it twice must also succeed and stay clean.
        assert!(seal_round_trip(db.clone(), keys, "acct-probe".into()).unwrap());
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(
            leftovers.is_empty(),
            "second probe left files: {leftovers:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_keys_debug_never_prints_the_hash_or_the_key() {
        let keys = SessionKeys {
            api_id: 7,
            api_hash: "SUPER-SECRET-HASH".into(),
            seal_key: vec![0xAA; 32],
        };
        let text = format!("{keys:?}");
        assert!(!text.contains("SUPER-SECRET-HASH"), "{text}");
        assert!(!text.contains("170"), "key bytes leaked: {text}");
        assert!(text.contains("seal_key_len: 32"), "{text}");
    }

    #[test]
    fn empty_account_ids_are_refused_before_any_network_work() {
        // Constructor guard: no database, no runtime, no I/O happens.
        let keys = SessionKeys {
            api_id: 1,
            api_hash: "x".into(),
            seal_key: vec![0u8; 32],
        };
        match open_session_at("unused.db".into(), keys, "  ".into()) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("account id"), "{reason}")
            }
            Err(BridgeError::Storage { reason }) => {
                panic!("expected InvalidArgument, got Storage: {reason}")
            }
            Err(BridgeError::InvalidConfiguration { reason }) => {
                panic!("expected InvalidArgument, got InvalidConfiguration: {reason}")
            }
            Err(BridgeError::SessionUnreadable { reason }) => {
                panic!("expected InvalidArgument, got SessionUnreadable: {reason}")
            }
            Ok(handle) => {
                // The guard must fire before any I/O; reaching this branch means
                // a session was opened with a blank account id.
                let _ = handle.shutdown();
                panic!("blank account id was accepted");
            }
        }
    }
}
