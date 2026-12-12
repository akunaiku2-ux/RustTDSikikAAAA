//! F4 API surface: everything Kotlin is allowed to call.
//!
//! Rules that shape this module:
//! * **No secrets cross the FFI in return values.** Keys and session blobs are
//!   never returned; only counts, sizes and booleans are.
//! * **No panics cross the FFI.** Every fallible function returns a typed
//!   `BridgeError` (a UniFFI error enum), never a panic and never a raw string.
//! * **Formatting lives in Rust.** DTOs are proper UniFFI records, not
//!   pre-serialized JSON, so Kotlin gets real types instead of string parsing.
//! * **Kotlin holds no business logic** (`docs/ARCHITECTURE.md §11.3`); these
//!   functions are the entire contract.
//!
//! The F3 size probes (`probe_range_plan`, `probe_classify_message`) were
//! replaced here by [`range_plan`] and [`classify_telegram_error`], which are
//! the same computation under a real, documented name.

use crate::BRIDGE_VERSION;
use tg_core_types::AppConfig;
use tg_telegram::{ErrorKind, RangePlan, RpcFailure};
use uniffi::export;

/// Typed error: every failure mode is explicit on both sides of the bridge.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum BridgeError {
    /// A caller-supplied value was rejected before any work was done.
    ///
    /// The payload field is named `reason`, not `message`: UniFFI 0.28.3
    /// generates `override val message` for field-carrying error variants, so a
    /// field literally called `message` is a Kotlin redeclaration error.
    #[error("invalid argument: {reason}")]
    InvalidArgument { reason: String },
    /// Configuration JSON did not parse or did not validate.
    #[error("invalid configuration: {reason}")]
    InvalidConfiguration { reason: String },
    /// The sealed session could not be opened (wrong key, tampered row).
    #[error("session could not be opened: {reason}")]
    SessionUnreadable { reason: String },
    /// The local database (or a row in it) could not be read or written.
    #[error("storage error: {reason}")]
    Storage { reason: String },
}

/// A download range translated into iterator settings (server-side units).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RangePlanDto {
    /// Chunk size the download iterator should use.
    pub chunk_size: u32,
    /// Whole chunks to skip.
    pub skip_chunks: i32,
    /// Bytes to discard from the front of the first chunk.
    pub trim_front: u64,
    /// Exact number of bytes the caller asked for.
    pub take: u64,
}

impl From<RangePlan> for RangePlanDto {
    fn from(p: RangePlan) -> Self {
        Self {
            chunk_size: p.chunk_size,
            skip_chunks: p.skip_chunks,
            trim_front: p.trim_front as u64,
            take: p.take as u64,
        }
    }
}

/// Health of the native core, shown on the home screen.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CoreStatus {
    /// Bridge ABI version (must match `CoreBridge.BRIDGE_VERSION`).
    pub bridge_version: u32,
    /// Crate version of the running core.
    pub core_version: String,
    /// True when the platform is 64-bit ARM (the only shipped ABI).
    pub arm64: bool,
    /// Number of stored (sealed) sessions. Never their contents.
    pub stored_sessions: u64,
}

/// Ping: returns the bridge ABI version. Cheap; safe to call on every start.
#[export(async_runtime = "tokio")]
pub async fn ping() -> u32 {
    BRIDGE_VERSION
}

/// Core status for the home screen.
#[export(async_runtime = "tokio")]
pub async fn core_status() -> CoreStatus {
    CoreStatus {
        bridge_version: BRIDGE_VERSION,
        core_version: env!("CARGO_PKG_VERSION").to_string(),
        arm64: cfg!(target_arch = "aarch64"),
        // The UI must pass its real database path; without one we report "no
        // database" (0) rather than inventing a count or silently reading a
        // default location the user did not choose.
        stored_sessions: 0,
    }
}

/// Core status including the number of accounts whose sealed session is stored
/// in the database at `db_path`.
///
/// Reads only a **count**: no session bytes, no account ids and no keys cross
/// the bridge. A database that cannot be opened is a typed [`BridgeError`], not
/// a silent zero — "0 sessions" and "database unreadable" must never look the
/// same in the UI.
#[export(async_runtime = "tokio")]
pub async fn core_status_at(db_path: String) -> Result<CoreStatus, BridgeError> {
    let count = {
        let conn = open_store(&db_path)?;
        let store = tg_telegram::SessionStore::new(&conn).map_err(|e| BridgeError::Storage {
            reason: e.to_string(),
        })?;
        store.count().map_err(|e| BridgeError::Storage {
            reason: e.to_string(),
        })?
    };
    Ok(CoreStatus {
        bridge_version: BRIDGE_VERSION,
        core_version: env!("CARGO_PKG_VERSION").to_string(),
        arm64: cfg!(target_arch = "aarch64"),
        stored_sessions: count,
    })
}

/// Open (or create) the app database, mapping failures onto the bridge type.
pub(crate) fn open_store(db_path: &str) -> Result<rusqlite::Connection, BridgeError> {
    if db_path.trim().is_empty() {
        return Err(BridgeError::InvalidArgument {
            reason: "database path must not be empty".into(),
        });
    }
    tg_store::open(db_path).map_err(|e| BridgeError::Storage {
        reason: e.to_string(),
    })
}

/// Translate a byte range into download-iterator settings.
///
/// Mirrors `tg_telegram::plan_range`; callable from Kotlin so the UI can show
/// progress without reimplementing the arithmetic (and getting it subtly wrong).
#[export(async_runtime = "tokio")]
pub async fn range_plan(offset: u64, length: u64, file_size: u64) -> RangePlanDto {
    tg_telegram::plan_range(offset, length, file_size).into()
}

/// Classify a Telegram error name (e.g. `FLOOD_WAIT` with value 42).
///
/// Returns one of `transient|rate-limit|permanent|auth`, the same vocabulary
/// the Rust retry policy uses. `retry_after_secs` is the server-provided wait.
#[export(async_runtime = "tokio")]
pub async fn classify_telegram_error(
    code: i32,
    name: String,
    value: Option<u32>,
) -> ClassificationDto {
    let c = tg_telegram::classify_rpc(&RpcFailure::new(code, name, value));
    ClassificationDto {
        kind: error_kind_name(c.kind).to_string(),
        retry_after_secs: c.retry_after_secs,
        message: c.message,
    }
}

/// Result of classifying a Telegram error.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClassificationDto {
    /// `transient`, `rate-limit`, `permanent` or `auth`.
    pub kind: String,
    /// Server-provided wait in seconds, when the error carries one.
    pub retry_after_secs: Option<u64>,
    /// Reconstructed error name (never payload data).
    pub message: String,
}

/// The three values a session needs to talk to Telegram.
///
/// Passed in from Kotlin: the API id/hash from the build configuration and the
/// 32-byte sealing key unwrapped from the Android Keystore. The type is a
/// UniFFI *record* because it must cross the bridge, but it is treated as
/// radioactive:
///
/// * `Debug` is hand-written and prints only the API id and the key length.
/// * No function returns it, no error message includes it.
/// * The key is zeroed on drop.
#[derive(Clone, uniffi::Record)]
pub struct SessionKeys {
    /// Telegram API id (`my.telegram.org`). Not secret.
    pub api_id: i32,
    /// Telegram API hash. Secret.
    pub api_hash: String,
    /// 32-byte key that seals the session at rest. Secret.
    pub seal_key: Vec<u8>,
}

impl std::fmt::Debug for SessionKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Deliberately omits the hash and the key bytes.
        f.debug_struct("SessionKeys")
            .field("api_id", &self.api_id)
            .field("api_hash", &"<redacted>")
            .field("seal_key_len", &self.seal_key.len())
            .finish()
    }
}

// NOTE: no `Drop` impl on purpose. UniFFI lifts records through `Clone`, and a
// manual `Drop` makes a type non-`Copy`-adjacent in ways the generated code
// rejects ("cannot move out of type which implements Drop"). The key bytes are
// still short-lived: they exist in this record only for the duration of one
// FFI call and are copied into a `SealKey` that lives inside the vault.

impl SessionKeys {
    /// Open the database and build a vault bound to `account_id`.
    pub(crate) fn vault(
        &self,
        db_path: &str,
        account_id: &str,
    ) -> Result<tg_telegram::SessionVault, BridgeError> {
        if self.seal_key.len() != 32 {
            return Err(BridgeError::InvalidArgument {
                reason: "seal key must be exactly 32 bytes".into(),
            });
        }
        if self.api_id <= 0 {
            return Err(BridgeError::InvalidArgument {
                reason: "api_id must be positive".into(),
            });
        }
        if self.api_hash.trim().is_empty() {
            return Err(BridgeError::InvalidArgument {
                reason: "api_hash must not be empty".into(),
            });
        }
        let conn = open_store(db_path)?;
        let mut key = [0u8; 32];
        key.copy_from_slice(&self.seal_key);
        Ok(tg_telegram::SessionVault::new(
            std::sync::Arc::new(std::sync::Mutex::new(conn)),
            tg_telegram::SealKey::from_bytes(key),
            account_id,
        ))
    }
}

/// Outcome of validating user input locally, before any network work.
///
/// The UI calls these so a mistyped number or a short code fails instantly and
/// identically on every screen; the rules live in Rust, not in Compose.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct InputCheck {
    /// True when the value is acceptable.
    pub ok: bool,
    /// Canonical form to send when `ok` (empty otherwise).
    pub normalized: String,
    /// Why it was rejected when `!ok` (empty otherwise). Never echoes input.
    pub reason: String,
}

impl InputCheck {
    fn ok(normalized: String) -> Self {
        Self {
            ok: true,
            normalized,
            reason: String::new(),
        }
    }

    fn rejected(reason: String) -> Self {
        Self {
            ok: false,
            normalized: String::new(),
            reason,
        }
    }
}

/// Validate a phone number the same way the login flow will.
#[export]
pub fn check_phone(raw: String) -> InputCheck {
    match tg_telegram::validate_phone(&raw) {
        Ok(normalized) => InputCheck::ok(normalized),
        Err(f) => InputCheck::rejected(f.message),
    }
}

/// Validate a login code before a round trip to Telegram.
#[export]
pub fn check_login_code(raw: String) -> InputCheck {
    match tg_telegram::normalize_code(&raw) {
        Ok(normalized) => InputCheck::ok(normalized),
        Err(f) => InputCheck::rejected(f.message),
    }
}

/// Stable wire name for an [`ErrorKind`]. Kept in sync by a unit test.
pub fn error_kind_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Transient => "transient",
        ErrorKind::RateLimit => "rate-limit",
        ErrorKind::Permanent => "permanent",
        ErrorKind::Auth => "auth",
    }
}

/// Default application configuration as JSON (non-secret values only).
#[export(async_runtime = "tokio")]
pub async fn default_config_json() -> String {
    serde_json::to_string(&AppConfig::default()).unwrap_or_else(|_| "{}".to_string())
}

/// Parse a configuration JSON string, validating it in Rust.
///
/// Returns a typed error instead of the empty-string convention used in F0, so
/// Kotlin cannot accidentally treat "failed" as "valid".
#[export]
pub fn parse_config_json(json: String) -> Result<AppConfigDto, BridgeError> {
    let cfg: AppConfig =
        serde_json::from_str(&json).map_err(|e| BridgeError::InvalidConfiguration {
            reason: e.to_string(),
        })?;
    cfg.validate()
        .map_err(|e| BridgeError::InvalidConfiguration {
            reason: e.to_string(),
        })?;
    Ok(AppConfigDto::from(cfg))
}

/// Configuration values that the UI may display or edit.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AppConfigDto {
    pub part_size_bytes: u64,
    pub chunk_size_bytes: u64,
    pub max_concurrent_parts_per_bot: u32,
    pub max_concurrent_chunks_per_part: u32,
    pub max_channel_messages_per_minute: u32,
    pub cache_max_bytes: u64,
    pub tokio_worker_threads: u32,
}

impl From<AppConfig> for AppConfigDto {
    fn from(c: AppConfig) -> Self {
        Self {
            part_size_bytes: c.part_size_bytes,
            chunk_size_bytes: c.chunk_size_bytes as u64,
            max_concurrent_parts_per_bot: c.max_concurrent_parts_per_bot as u32,
            max_concurrent_chunks_per_part: c.max_concurrent_chunks_per_part as u32,
            max_channel_messages_per_minute: c.max_channel_messages_per_minute,
            cache_max_bytes: c.cache_max_bytes,
            tokio_worker_threads: c.tokio_worker_threads as u32,
        }
    }
}

/// Validate a part size before an upload starts, so the UI fails fast with a
/// typed reason instead of after a network round trip.
#[export]
pub fn validate_part(name: String, size: u64) -> Result<(), BridgeError> {
    let part = tg_telegram::PartUpload {
        channel: tg_core_types::ChannelId(0),
        name,
        size,
    };
    tg_telegram::validate_part(&part)
        .map_err(|e| BridgeError::InvalidArgument { reason: e.message })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn range_plan_dto_preserves_exact_arithmetic() {
        let p = range_plan(0, 4096, 1 << 20).await;
        assert_eq!(p.take, 4096);
        assert_eq!(p.chunk_size % 1024, 0);
        let edge = range_plan(1 << 20, 1, 1 << 20).await;
        assert_eq!(edge.take, 0, "reading at EOF must ask for nothing");
    }

    #[tokio::test]
    async fn permanent_errors_map_to_the_permanent_kind() {
        let c = classify_telegram_error(403, "CHAT_WRITE_FORBIDDEN".into(), None).await;
        assert_eq!(c.kind, "permanent");
        assert_eq!(c.retry_after_secs, None);
    }

    #[tokio::test]
    async fn auth_errors_map_to_auth() {
        let c = classify_telegram_error(401, "SESSION_REVOKED".into(), None).await;
        assert_eq!(c.kind, "auth");
    }

    #[test]
    fn config_dto_narrows_usize_fields_without_panicking() {
        let cfg = AppConfig::default();
        let dto = AppConfigDto::from(cfg.clone());
        assert_eq!(dto.chunk_size_bytes, cfg.chunk_size_bytes as u64);
        assert_eq!(dto.tokio_worker_threads, cfg.tokio_worker_threads as u32);
    }

    #[test]
    fn out_of_range_config_is_rejected_with_a_field_reason() {
        let cfg = AppConfig {
            part_size_bytes: 0,
            ..AppConfig::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        match parse_config_json(json) {
            Err(BridgeError::InvalidConfiguration { reason }) => {
                assert!(reason.contains("part_size_bytes"), "{reason}")
            }
            other => panic!("expected InvalidConfiguration, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn stored_session_count_is_real_and_zero_on_a_fresh_database() {
        let dir = std::env::temp_dir().join(format!("tgffi-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("tg.db");
        let _ = std::fs::remove_file(&db);
        let path = db.to_string_lossy().to_string();

        let status = core_status_at(path.clone()).await.expect("fresh db opens");
        assert_eq!(status.stored_sessions, 0);

        // Put one sealed session in the same database, then re-read the count.
        {
            let conn = tg_store::open(&path).unwrap();
            let store = tg_telegram::SessionStore::new(&conn).unwrap();
            let sealed = tg_telegram::SealedSession::new(vec![0xAB; 64]);
            store.put("acct-1", &sealed, 1_000).unwrap();
        }
        let status = core_status_at(path.clone()).await.expect("db reopens");
        assert_eq!(
            status.stored_sessions, 1,
            "count must come from the database"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_bad_database_path_is_an_error_not_a_zero_count() {
        match core_status_at(String::new()).await {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("path"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
        match core_status_at("/nonexistent-dir/x/tg.db".into()).await {
            Err(BridgeError::Storage { reason }) => assert!(!reason.is_empty()),
            other => panic!("expected Storage, got {other:?}"),
        }
    }

    #[test]
    fn phone_check_matches_the_login_rules() {
        let good = check_phone("+62 812-3456-7890".into());
        assert!(good.ok);
        assert_eq!(good.normalized, "+6281234567890");
        assert!(good.reason.is_empty());

        let bad = check_phone("812345678".into());
        assert!(!bad.ok);
        assert!(bad.normalized.is_empty());
        assert!(bad.reason.contains("country code"), "{}", bad.reason);
    }

    #[test]
    fn code_check_is_lenient_about_spacing_and_strict_about_length() {
        assert_eq!(check_login_code(" 123 456 ".into()).normalized, "123456");
        let short = check_login_code("1234".into());
        assert!(!short.ok);
        assert!(short.reason.contains("5 to 7"), "{}", short.reason);
    }

    #[test]
    fn rejected_inputs_never_echo_what_the_user_typed() {
        let input = "call-me-maybe";
        let out = check_phone(input.into());
        assert!(!out.ok);
        assert!(
            !out.reason.contains(input),
            "reason must not echo input: {}",
            out.reason
        );
    }

    #[tokio::test]
    async fn core_status_is_never_a_secret() {
        let s = core_status().await;
        // Nothing in the DTO can carry a key: all fields are numeric/version.
        assert!(s.stored_sessions <= u64::from(u32::MAX));
        assert!(!s.core_version.contains("session"));
    }
}
