//! Domain types, errors, and configuration shared across TG Cloud crates.
//!
//! This crate is the single source of truth for identifiers, file/part
//! descriptors, and typed errors. It has no Android or Telegram dependencies
//! and must compile and test on the host (Linux).

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Opaque file identifier (UUID v4).
pub type FileId = uuid::Uuid;
/// Opaque part identifier (UUID v4).
pub type PartId = uuid::Uuid;
/// Opaque job identifier (UUID v4).
pub type JobId = uuid::Uuid;

/// Telegram channel identifier as reported by MTProto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChannelId(pub i64);

/// Telegram message identifier within a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageId(pub i64);

/// SHA-256 digest rendered as lowercase hex.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Sha256Hex(pub String);

impl Sha256Hex {
    /// Create from raw digest bytes.
    pub fn from_bytes(bytes: &[u8; 32]) -> Self {
        Self(hex_encode(bytes))
    }

    /// Parse a 64-character lowercase hex string. Returns `None` on bad input.
    pub fn parse(s: &str) -> Option<Self> {
        if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self(s.to_ascii_lowercase()))
    }

    /// Raw bytes, if the stored hex is well-formed.
    pub fn as_bytes(&self) -> Option<[u8; 32]> {
        if self.0.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, chunk) in self.0.as_bytes().chunks(2).enumerate() {
            let hi = hex_val(chunk[0])?;
            let lo = hex_val(chunk[1])?;
            out[i] = (hi << 4) | lo;
        }
        Some(out)
    }
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn hex_encode(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Typed error for core operations. No `unwrap`/`expect` in production paths:
/// every fallible operation returns this type (or a crate-specific subtype).
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("integrity check failed: {0}")]
    Integrity(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("cancelled")]
    Cancelled,
}

pub type CoreResult<T> = Result<T, CoreError>;

/// Application configuration (non-secret values only).
/// Secrets (api_hash, bot tokens, keys) never live here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub part_size_bytes: u64,
    pub chunk_size_bytes: usize,
    pub max_concurrent_parts_per_bot: usize,
    pub max_concurrent_chunks_per_part: usize,
    pub max_channel_messages_per_minute: u32,
    pub cache_max_bytes: u64,
    pub tokio_worker_threads: usize,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            // 1_900_000_000 < 2_000_000_000 conservative Telegram object cap
            // (see docs/ARCHITECTURE.md §14.1 and docs/rea/telegram-drive.md).
            part_size_bytes: 1_900_000_000,
            chunk_size_bytes: 512 * 1024,
            max_concurrent_parts_per_bot: 2,
            max_concurrent_chunks_per_part: 4,
            max_channel_messages_per_minute: 20,
            cache_max_bytes: 512 * 1024 * 1024,
            tokio_worker_threads: 4,
        }
    }
}

impl AppConfig {
    /// Validate configuration. Returns `InvalidArgument` on bad values.
    pub fn validate(&self) -> CoreResult<()> {
        if self.part_size_bytes == 0 || self.part_size_bytes > 2_000_000_000 {
            return Err(CoreError::InvalidArgument(
                "part_size_bytes must be in 1..=2_000_000_000".into(),
            ));
        }
        if self.chunk_size_bytes == 0 || self.chunk_size_bytes > 16 * 1024 * 1024 {
            return Err(CoreError::InvalidArgument(
                "chunk_size_bytes out of range".into(),
            ));
        }
        if self.max_concurrent_parts_per_bot == 0 || self.max_concurrent_parts_per_bot > 8 {
            return Err(CoreError::InvalidArgument(
                "max_concurrent_parts_per_bot out of range".into(),
            ));
        }
        if self.tokio_worker_threads == 0 || self.tokio_worker_threads > 8 {
            return Err(CoreError::InvalidArgument(
                "tokio_worker_threads out of range".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_roundtrip() {
        let bytes = [0xabu8; 32];
        let h = Sha256Hex::from_bytes(&bytes);
        assert_eq!(h.0.len(), 64);
        assert_eq!(h.as_bytes(), Some(bytes));
        assert_eq!(Sha256Hex::parse(&h.0), Some(h.clone()));
        assert_eq!(Sha256Hex::parse("xyz"), None);
    }

    #[test]
    fn config_defaults_validate() {
        AppConfig::default().validate().unwrap();
    }

    #[test]
    fn config_rejects_oversize_part() {
        let c = AppConfig {
            part_size_bytes: 2_000_000_001,
            ..AppConfig::default()
        };
        assert!(c.validate().is_err());
    }
}
