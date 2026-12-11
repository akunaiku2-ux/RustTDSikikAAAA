//! Split/merge, manifest, and hashing.
//!
//! A file is split into parts (each part is one Telegram document). Each
//! part's manifest entry records size, SHA-256, channel/message ids, and the
//! Telegram file id. The file-level manifest is stored as a JSON document in
//! the channel and mirrored in SQLite (see docs/ARCHITECTURE.md §14.2).
//!
//! This crate implements the pure logic: part boundaries, manifest
//! (de)serialization, and streaming SHA-256. Network and encryption live in
//! other crates.

#![forbid(unsafe_code)]

pub mod range;

pub use range::{map_range_to_parts, CipherRange, EnvelopeSizing, PartSlice};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use tg_core_types::{ChannelId, CoreError, CoreResult, FileId, MessageId, Sha256Hex};

/// Telegram upload chunk size (512 KiB). All parts except the last are a
/// multiple of this size. Verified against TeleDrive `TelegramLimits`
/// (512 KiB parts, 4000/8000 parts) and Telegram-Drive `PART_BYTES`
/// (see docs/rea/teledrive.md, docs/rea/telegram-drive.md).
pub const TELEGRAM_PART_BYTES: u64 = 512 * 1024;

/// Conservative per-part cap: below the 2_000_000_000-byte object cap used
/// by Telegram-Drive and below the 4000-part arithmetic limit for regular
/// accounts (4000 × 512 KiB = 2_097_152_000, so 1_900_000_000 is safe).
pub const DEFAULT_PART_SIZE_BYTES: u64 = 1_900_000_000;

/// Description of one part of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartDescriptor {
    pub index: u32,
    pub size: u64,
    pub sha256: Sha256Hex,
    pub channel_id: Option<ChannelId>,
    pub message_id: Option<MessageId>,
    pub tg_file_id: Option<String>,
}

impl PartDescriptor {
    /// Byte offset of this part within the original file.
    pub fn offset(&self, part_size_bytes: u64) -> u64 {
        u64::from(self.index) * part_size_bytes
    }
}

/// File manifest (v1). Serialized as JSON in the channel + SQLite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileManifest {
    pub v: u32,
    pub file_id: FileId,
    pub name: String,
    pub size: u64,
    pub mime: String,
    pub mtime_unix_ms: i64,
    pub sha256: Sha256Hex,
    pub chunk_size: u64,
    pub parts: Vec<PartDescriptor>,
    pub folder_id: Option<uuid::Uuid>,
    pub tags: Vec<String>,
    pub created_by_device: String,
    pub hlc: String,
}

impl FileManifest {
    /// Validate internal consistency. Returns `Integrity` error on mismatch.
    pub fn validate(&self) -> CoreResult<()> {
        if self.v != 1 {
            return Err(CoreError::Integrity(format!(
                "unsupported manifest v{}",
                self.v
            )));
        }
        if self.parts.is_empty() && self.size > 0 {
            return Err(CoreError::Integrity("manifest has no parts".into()));
        }
        let sum: u64 = self.parts.iter().map(|p| p.size).sum();
        if sum != self.size {
            return Err(CoreError::Integrity(format!(
                "part sizes sum {sum} != file size {}",
                self.size
            )));
        }
        for (i, p) in self.parts.iter().enumerate() {
            if p.index != i as u32 {
                return Err(CoreError::Integrity(format!(
                    "part index {} != position {i}",
                    p.index
                )));
            }
            if p.sha256.as_bytes().is_none() {
                return Err(CoreError::Integrity(format!("part {i} bad sha256")));
            }
        }
        if self.sha256.as_bytes().is_none() {
            return Err(CoreError::Integrity("bad file sha256".into()));
        }
        Ok(())
    }

    /// Serialize to canonical JSON bytes.
    pub fn to_json_bytes(&self) -> CoreResult<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    /// Parse from JSON bytes.
    pub fn from_json_bytes(bytes: &[u8]) -> CoreResult<Self> {
        Ok(serde_json::from_slice(bytes)?)
    }
}

/// Compute part boundaries for a file of `file_size` bytes.
/// Returns a list of (index, offset, length). Empty file → one empty part.
pub fn plan_parts(file_size: u64, part_size_bytes: u64) -> CoreResult<Vec<(u32, u64, u64)>> {
    if part_size_bytes == 0 || part_size_bytes > 2_000_000_000 {
        return Err(CoreError::InvalidArgument(
            "part_size_bytes out of range".into(),
        ));
    }
    if file_size == 0 {
        return Ok(vec![(0, 0, 0)]);
    }
    let count = file_size.div_ceil(part_size_bytes);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let offset = i * part_size_bytes;
        let len = (file_size - offset).min(part_size_bytes);
        out.push((i as u32, offset, len));
    }
    Ok(out)
}

/// Streaming SHA-256 over a reader. Never loads the whole file into RAM.
pub fn sha256_of_reader<R: Read>(reader: &mut R) -> CoreResult<Sha256Hex> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut bytes = [0u8; 32];
    bytes.copy_from_slice(&digest);
    Ok(Sha256Hex::from_bytes(&bytes))
}

/// Hash a byte slice (for small inputs / tests).
pub fn sha256_of_bytes(bytes: &[u8]) -> Sha256Hex {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Sha256Hex::from_bytes(&out)
}

/// Write `len` bytes from `reader` starting at `offset` into `writer`,
/// verifying the written count. Used for part extraction.
pub fn copy_range<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    offset: u64,
    len: u64,
) -> CoreResult<u64> {
    // Skip `offset` bytes (reader is positioned at 0 by caller contract).
    let mut skipped = 0u64;
    let mut skip_buf = [0u8; 64 * 1024];
    while skipped < offset {
        let want = (offset - skipped).min(skip_buf.len() as u64) as usize;
        let n = reader.read(&mut skip_buf[..want])?;
        if n == 0 {
            return Err(CoreError::Integrity("source shorter than offset".into()));
        }
        skipped += n as u64;
    }
    let mut written = 0u64;
    let mut buf = [0u8; 64 * 1024];
    while written < len {
        let want = (len - written).min(buf.len() as u64) as usize;
        let n = reader.read(&mut buf[..want])?;
        if n == 0 {
            return Err(CoreError::Integrity("source shorter than length".into()));
        }
        writer.write_all(&buf[..n])?;
        written += n as u64;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn empty_file_one_part() {
        let p = plan_parts(0, DEFAULT_PART_SIZE_BYTES).unwrap();
        assert_eq!(p, vec![(0, 0, 0)]);
    }

    #[test]
    fn small_file_one_part() {
        let p = plan_parts(100, DEFAULT_PART_SIZE_BYTES).unwrap();
        assert_eq!(p, vec![(0, 0, 100)]);
    }

    #[test]
    fn large_file_splits() {
        let size = DEFAULT_PART_SIZE_BYTES * 2 + 123;
        let p = plan_parts(size, DEFAULT_PART_SIZE_BYTES).unwrap();
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], (0, 0, DEFAULT_PART_SIZE_BYTES));
        assert_eq!(p[2], (2, DEFAULT_PART_SIZE_BYTES * 2, 123));
        let sum: u64 = p.iter().map(|(_, _, l)| l).sum();
        assert_eq!(sum, size);
    }

    #[test]
    fn manifest_roundtrip() {
        let m = FileManifest {
            v: 1,
            file_id: uuid::Uuid::new_v4(),
            name: "hello.bin".into(),
            size: 5,
            mime: "application/octet-stream".into(),
            mtime_unix_ms: 0,
            sha256: sha256_of_bytes(b"hello"),
            chunk_size: TELEGRAM_PART_BYTES,
            parts: vec![PartDescriptor {
                index: 0,
                size: 5,
                sha256: sha256_of_bytes(b"hello"),
                channel_id: None,
                message_id: None,
                tg_file_id: None,
            }],
            folder_id: None,
            tags: vec![],
            created_by_device: "test".into(),
            hlc: "0".into(),
        };
        m.validate().unwrap();
        let bytes = m.to_json_bytes().unwrap();
        let back = FileManifest::from_json_bytes(&bytes).unwrap();
        assert_eq!(back.name, "hello.bin");
        assert_eq!(back.parts.len(), 1);
    }

    proptest! {
        #[test]
        fn plan_parts_covers_exactly(size in 0u64..10_000_000) {
            let parts = plan_parts(size, 1_000_000).unwrap();
            let sum: u64 = parts.iter().map(|(_, _, l)| l).sum();
            prop_assert_eq!(sum, size);
            for (i, (idx, off, len)) in parts.iter().enumerate() {
                prop_assert_eq!(*idx as usize, i);
                prop_assert_eq!(*off, (*idx as u64) * 1_000_000);
                prop_assert!(*len <= 1_000_000);
            }
        }
    }
}
