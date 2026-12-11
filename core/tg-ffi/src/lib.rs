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
    async fn default_config_is_valid() {
        let json = default_config_json().await;
        assert_eq!(validate_config_json(json).await, "");
    }
}
