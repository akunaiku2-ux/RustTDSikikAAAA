//! UniFFI bridge between Rust core and Kotlin UI.
//!
//! Only simple DTOs + async functions cross this boundary. Rust is the
//! source of truth for transfer state; Kotlin consumes `Flow`s.
//! Panics never cross FFI: all errors are typed strings/records.
//!
//! F0 status: UDL-free proc-macro bindings with a ping + config DTO.
//! Full API (accounts, transfers, streaming) lands in F4.

// NOTE: this crate intentionally does NOT use `#![forbid(unsafe_code)]`:
// UniFFI's generated scaffolding contains `unsafe extern "C"` glue that we do
// not author. All hand-written logic lives in `unsafe_code`-forbidden crates.

use tg_core_types::AppConfig;
use uniffi::export;

uniffi::setup_scaffolding!();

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

/// TEMPORARY F3 size probe: computes a real download range plan through the
/// live grammers adapter's pure half, so the linker cannot drop the type and
/// the APK measurement reflects the true cost of shipping the adapter.
#[export(async_runtime = "tokio")]
pub async fn probe_range_plan(offset: u64, length: u64, file_size: u64) -> String {
    let plan = tg_telegram::plan_range(offset, length, file_size);
    format!(
        "{{\"chunk_size\":{},\"skip_chunks\":{},\"trim_front\":{},\"take\":{}}}",
        plan.chunk_size, plan.skip_chunks, plan.trim_front, plan.take
    )
}

/// TEMPORARY F3 size probe: exercises the invocation classifier through the
/// live adapter's error path (constructs no network client).
#[export(async_runtime = "tokio")]
pub async fn probe_classify_message(error_name: String) -> String {
    let failure = tg_telegram::RpcFailure::new(420, error_name, Some(7));
    let c = tg_telegram::classify_rpc(&failure);
    format!("{:?}", c.kind)
}

/// Validate a config JSON string. Returns an error string or empty on success.
#[export(async_runtime = "tokio")]
pub async fn validate_config_json(json: String) -> String {
    match serde_json::from_str::<AppConfig>(&json) {
        Ok(cfg) => match cfg.validate() {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        },
        Err(e) => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ping_returns_version() {
        assert_eq!(ping().await, BRIDGE_VERSION);
    }

    #[tokio::test]
    async fn range_probe_matches_core_logic() {
        let json = probe_range_plan(1000, 10, 1 << 20).await;
        assert!(json.contains("\"trim_front\":1000"), "{json}");
        assert!(json.contains("\"take\":10"), "{json}");
    }

    #[tokio::test]
    async fn classify_probe_reports_rate_limit() {
        assert_eq!(
            probe_classify_message("FLOOD_WAIT".into()).await,
            "RateLimit"
        );
    }

    #[tokio::test]
    async fn default_config_is_valid() {
        let json = default_config_json().await;
        assert_eq!(validate_config_json(json).await, "");
    }
}
