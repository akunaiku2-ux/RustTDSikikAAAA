//! UniFFI bridge between Rust core and Kotlin UI.
//!
//! Only simple DTOs + async functions cross this boundary. Rust is the
//! source of truth for transfer state; Kotlin consumes `Flow`s.
//! Panics never cross FFI: all errors are typed strings/records.
//!
//! F4 status: real API surface in [`api`] (status, range planning, error
//! classification, config, part validation). Account/transfer calls land with
//! the login flow.

// NOTE: this crate intentionally does NOT use `#![forbid(unsafe_code)]`:
// UniFFI's generated scaffolding contains `unsafe extern "C"` glue that we do
// not author. All hand-written logic lives in `unsafe_code`-forbidden crates.

use tg_core_types::AppConfig;
use uniffi::export;

pub mod api;

uniffi::setup_scaffolding!();

pub use api::*;

/// Bridge version (bumped on breaking UDL changes).
pub const BRIDGE_VERSION: u32 = 1;

/// Ping the Rust core from Kotlin. Returns the bridge version.
#[export(async_runtime = "tokio")]
pub async fn ping() -> u32 {
    BRIDGE_VERSION
}

/// Default application configuration as JSON (non-secret values only).
#[export(async_runtime = "tokio")]
pub async fn default_config_json() -> String {
    serde_json::to_string(&AppConfig::default()).unwrap_or_else(|_| "{}".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tg_telegram::TelegramErrorKind as ErrorKind;

    #[tokio::test]
    async fn ping_returns_version() {
        assert_eq!(ping().await, BRIDGE_VERSION);
    }

    #[tokio::test]
    async fn status_reports_the_running_platform() {
        let status = core_status().await;
        assert_eq!(status.bridge_version, BRIDGE_VERSION);
        assert!(!status.core_version.is_empty());
        assert_eq!(status.stored_sessions, 0, "no database is wired yet");
        // Host CI builds x86_64; the APK job builds aarch64.
        assert_eq!(status.arm64, cfg!(target_arch = "aarch64"));
    }

    #[tokio::test]
    async fn range_plan_matches_core_logic() {
        let p = range_plan(1000, 10, 1 << 20).await;
        assert_eq!(p.trim_front, 1000);
        assert_eq!(p.take, 10);
        assert_eq!(p.skip_chunks, 0);
        let clamped = range_plan(100, 1000, 150).await;
        assert_eq!(clamped.take, 50);
    }

    #[tokio::test]
    async fn flood_wait_keeps_its_seconds_across_the_bridge() {
        let c = classify_telegram_error(420, "FLOOD_WAIT".into(), Some(42)).await;
        assert_eq!(c.kind, "rate-limit");
        assert_eq!(c.retry_after_secs, Some(42));
    }

    #[tokio::test]
    async fn error_kind_names_are_unique_and_stable() {
        let names = [
            error_kind_name(ErrorKind::Transient),
            error_kind_name(ErrorKind::RateLimit),
            error_kind_name(ErrorKind::Permanent),
            error_kind_name(ErrorKind::Auth),
        ];
        assert_eq!(names, ["transient", "rate-limit", "permanent", "auth"]);
        let unique: std::collections::HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), 4);
    }

    #[tokio::test]
    async fn default_config_round_trips_through_the_typed_api() {
        let json = default_config_json().await;
        let dto = parse_config_json(json)
            .await
            .expect("default config is valid");
        assert_eq!(dto.part_size_bytes, 1_900_000_000);
        assert_eq!(dto.chunk_size_bytes, 512 * 1024);
    }

    #[tokio::test]
    async fn bad_config_json_is_a_typed_error_not_empty_string() {
        match parse_config_json("{not json".into()).await {
            Err(BridgeError::InvalidConfiguration { message }) => {
                assert!(!message.is_empty())
            }
            other => panic!("expected InvalidConfiguration, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn part_validation_rejects_zero_bytes_with_a_reason() {
        match validate_part("a.bin".into(), 0).await {
            Err(BridgeError::InvalidArgument { message }) => {
                assert!(message.contains("zero"), "{message}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
        assert!(validate_part("a.bin".into(), 1024).await.is_ok());
    }
}
