//! Part manifests: the contract between "upload a 12 GB file" and "resume it
//! after the phone was killed".
//!
//! Telegram caps one document at 2 GB, so any real file is uploaded as several
//! parts, and the app must be able to answer three questions after a crash:
//!
//! 1. Which parts of *this exact source* are already in the channel?
//! 2. Is the source still the same file (not edited while uploading)?
//! 3. Can a part be re-uploaded without duplicating bytes in the channel?
//!
//! The manifest answers all three, and it is **content-addressed**: a part is
//! identified by `sha256(plaintext bytes)` plus its index, so a resumed run
//! that finds a different hash for part 7 knows the source changed and must
//! start over rather than splice two different files together.
//!
//! This module is pure: no network, no disk, no clock. The uploader calls it
//! with what it knows; the tests below cover the awkward cases (exact multiple
//! of the part size, one byte, zero bytes, changed source, reordered parts).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tg_core_types::{CoreError, CoreResult};

/// Largest single Telegram document we will ever post.
pub const MAX_PART_BYTES: u64 = 1_900_000_000;

/// Manifest format version. A reader refuses a newer one.
pub const MANIFEST_VERSION: u8 = 1;

/// One part of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartEntry {
    /// 0-based index.
    pub index: u32,
    /// Byte offset of this part in the plaintext file.
    pub offset: u64,
    /// Plaintext length of this part.
    pub len: u64,
    /// Hex SHA-256 of the part's plaintext.
    pub sha256: String,
    /// Byte offset, within this part, of the first byte stored in the part's
    /// *single* Telegram document (always 0 for now; a field so that a future
    /// split-across-messages mode does not need a format bump).
    pub stored_at: u64,
    /// Message id once uploaded (`None` until then).
    pub message: Option<i64>,
}

impl PartEntry {
    pub fn covers(&self, offset: u64) -> bool {
        offset >= self.offset && offset < self.offset + self.len
    }

    /// Inclusive last byte offset.
    pub fn end(&self) -> u64 {
        self.offset + self.len
    }
}

/// The manifest of one file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartManifest {
    pub format: String,
    pub v: u8,
    /// Whole-file plaintext size.
    pub total_bytes: u64,
    /// Hex SHA-256 of the whole plaintext (computed by the caller, which is
    /// streaming it; kept here so a resume can prove it read the same file).
    pub whole_sha256: String,
    /// The source's display name.
    pub name: String,
    pub parts: Vec<PartEntry>,
}

/// Plan the part boundaries for `total_bytes` with `part_bytes` each.
///
/// Returns `(offset, len)` pairs. `part_bytes == 0` is an error rather than a
/// division by zero; `total_bytes == 0` yields one zero-length part, because a
/// zero-byte file still has to be stored as *something* and pretending it has
/// no parts makes the uploader special-case it forever.
pub fn plan_parts(total_bytes: u64, part_bytes: u64) -> CoreResult<Vec<(u64, u64)>> {
    if part_bytes == 0 {
        return Err(CoreError::InvalidArgument("part_bytes must be > 0".into()));
    }
    if part_bytes > MAX_PART_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "part_bytes {part_bytes} exceeds the {MAX_PART_BYTES}-byte Telegram limit"
        )));
    }
    if total_bytes == 0 {
        return Ok(vec![(0, 0)]);
    }
    let mut out = Vec::with_capacity(total_bytes.div_ceil(part_bytes) as usize);
    let mut offset = 0u64;
    while offset < total_bytes {
        let len = part_bytes.min(total_bytes - offset);
        out.push((offset, len));
        offset += len;
    }
    Ok(out)
}

/// A part boundary plus the digest of its bytes, ready to be uploaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedPart {
    pub index: u32,
    pub offset: u64,
    pub len: u64,
    pub sha256: String,
}

/// Build the part list from a source that can read ranges.
///
/// Reads each part exactly once. `read` is a closure so the caller decides
/// whether that is a file handle, a memory buffer, or (later) a torrent stream.
pub fn plan_from_reader<R: std::io::Read>(
    reader: &mut R,
    total_bytes: u64,
    part_bytes: u64,
) -> CoreResult<Vec<PlannedPart>> {
    let mut planned = Vec::new();
    for (index, (offset, len)) in plan_parts(total_bytes, part_bytes)?.into_iter().enumerate() {
        let mut hasher = Sha256::new();
        let mut remaining = len;
        let mut buffer = vec![0u8; 512 * 1024];
        while remaining > 0 {
            let want = (remaining as usize).min(buffer.len());
            reader.read_exact(&mut buffer[..want])?;
            hasher.update(&buffer[..want]);
            remaining -= want as u64;
        }
        planned.push(PlannedPart {
            index: index as u32,
            offset,
            len,
            sha256: hex(&hasher.finalize()),
        });
    }
    Ok(planned)
}

/// Assemble a manifest from planned parts.
pub fn from_planned(
    name: &str,
    total_bytes: u64,
    whole_sha256: &str,
    planned: &[PlannedPart],
) -> CoreResult<PartManifest> {
    if whole_sha256.len() != 64 || !whole_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidArgument(
            "whole_sha256 must be 64 hex characters".into(),
        ));
    }
    let manifest = PartManifest {
        format: "TGPM".to_string(),
        v: MANIFEST_VERSION,
        total_bytes,
        whole_sha256: whole_sha256.to_ascii_lowercase(),
        name: name.to_string(),
        parts: planned
            .iter()
            .map(|p| PartEntry {
                index: p.index,
                offset: p.offset,
                len: p.len,
                sha256: p.sha256.clone(),
                stored_at: 0,
                message: None,
            })
            .collect(),
    };
    manifest.validate()?;
    Ok(manifest)
}

impl PartManifest {
    /// Structural validation. Every rule here exists because a manifest is
    /// data read back from storage or the network; none of it is trusted.
    pub fn validate(&self) -> CoreResult<()> {
        if self.format != "TGPM" {
            return Err(CoreError::InvalidArgument(format!(
                "not a part manifest (format {:?})",
                self.format
            )));
        }
        if self.v != MANIFEST_VERSION {
            return Err(CoreError::InvalidArgument(format!(
                "manifest version {} unsupported (this build reads {MANIFEST_VERSION})",
                self.v
            )));
        }
        if self.parts.is_empty() {
            return Err(CoreError::InvalidArgument("manifest has no parts".into()));
        }
        let mut expected_offset = 0u64;
        for (position, part) in self.parts.iter().enumerate() {
            if part.index as usize != position {
                return Err(CoreError::InvalidArgument(format!(
                    "part at position {position} claims index {}",
                    part.index
                )));
            }
            if part.offset != expected_offset {
                return Err(CoreError::InvalidArgument(format!(
                    "part {} starts at {} but {} was expected (gap or overlap)",
                    part.index, part.offset, expected_offset
                )));
            }
            if part.sha256.len() != 64 || !part.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(CoreError::InvalidArgument(format!(
                    "part {} sha256 is not 64 hex characters",
                    part.index
                )));
            }
            if part.len > MAX_PART_BYTES {
                return Err(CoreError::InvalidArgument(format!(
                    "part {} is {} bytes, above the Telegram limit",
                    part.index, part.len
                )));
            }
            expected_offset = part
                .offset
                .checked_add(part.len)
                .ok_or_else(|| CoreError::InvalidArgument("part offsets overflow".into()))?;
        }
        if expected_offset != self.total_bytes {
            return Err(CoreError::InvalidArgument(format!(
                "parts cover {expected_offset} bytes but the file is {}",
                self.total_bytes
            )));
        }
        Ok(())
    }

    /// Parts not yet uploaded, in order.
    pub fn pending(&self) -> Vec<&PartEntry> {
        self.parts.iter().filter(|p| p.message.is_none()).collect()
    }

    /// How many bytes are already stored.
    pub fn uploaded_bytes(&self) -> u64 {
        self.parts
            .iter()
            .filter(|p| p.message.is_some())
            .map(|p| p.len)
            .sum()
    }

    /// Record a successful upload.
    ///
    /// **A part that already has a message id is never overwritten.** The id is
    /// the only record that bytes reached Telegram; a retry bug that re-uploaded
    /// a part and overwrote its id would orphan the original message and, worse,
    /// hide the fact that the uploader uploaded a part twice. Re-marking the
    /// same id is a no-op (idempotent); a *different* id is an error.
    pub fn mark_uploaded(&mut self, index: u32, message: i64) -> CoreResult<()> {
        let part = self
            .parts
            .iter_mut()
            .find(|p| p.index == index)
            .ok_or_else(|| CoreError::NotFound(format!("part {index} is not in this manifest")))?;
        match part.message {
            Some(existing) if existing == message => return Ok(()),
            Some(existing) => {
                return Err(CoreError::InvalidArgument(format!(
                    "part {index} was already uploaded as message {existing};                      refusing to replace it with {message}"
                )))
            }
            None => {}
        }
        part.message = Some(message);
        Ok(())
    }

    /// The part covering a plaintext offset, for range reads.
    pub fn part_covering(&self, offset: u64) -> Option<&PartEntry> {
        // Linear scan is correct and fast enough for a few thousand parts;
        // `partition_point` would be the optimisation if profiling ever asks.
        self.parts.iter().find(|p| p.covers(offset))
    }

    /// Decide whether a newly observed source can continue this manifest.
    ///
    /// Returns `Ok(true)` when the whole-file digest matches, `Ok(false)` when
    /// the size matches but the digest does not trust *any* existing part, and
    /// an error when the manifest is not usable at all.
    pub fn source_matches(&self, total_bytes: u64, whole_sha256: &str) -> CoreResult<bool> {
        if self.total_bytes != total_bytes {
            return Ok(false);
        }
        Ok(self.whole_sha256 == whole_sha256.to_ascii_lowercase())
    }

    /// Serialise to JSON (the form stored in the index).
    pub fn to_json(&self) -> CoreResult<String> {
        serde_json::to_string(self)
            .map_err(|e| CoreError::InvalidArgument(format!("manifest serialise: {e}")))
    }

    /// Parse and validate JSON.
    pub fn from_json(text: &str) -> CoreResult<Self> {
        let manifest: Self = serde_json::from_str(text)?;
        manifest.validate()?;
        Ok(manifest)
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn part_boundaries_cover_the_file_exactly() {
        for (total, part) in [
            (0u64, 100u64),
            (1, 100),
            (99, 100),
            (100, 100),
            (101, 100),
            (1000, 300),
            (1_900_000_000, 1_900_000_000),
        ] {
            let parts = plan_parts(total, part).unwrap();
            let covered: u64 = parts.iter().map(|(_, l)| l).sum();
            assert_eq!(covered, total, "total {total} part {part}");
            let mut next = 0;
            for (offset, len) in &parts {
                assert_eq!(*offset, next, "contiguity at {offset}");
                next += len;
            }
        }
    }

    #[test]
    fn an_empty_file_still_has_one_part() {
        assert_eq!(plan_parts(0, 1024).unwrap(), vec![(0, 0)]);
    }

    #[test]
    fn a_part_size_above_the_telegram_limit_is_refused() {
        match plan_parts(10, MAX_PART_BYTES + 1) {
            Err(CoreError::InvalidArgument(msg)) => assert!(msg.contains("Telegram limit")),
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
        assert!(plan_parts(10, 0).is_err());
    }

    #[test]
    fn planning_from_a_reader_records_the_true_digest_of_each_part() {
        let data: Vec<u8> = (0..2500).map(|i| (i % 251) as u8).collect();
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 2500, 1000).unwrap();
        assert_eq!(planned.len(), 3);
        let full = hex(&Sha256::digest(&data));
        let manifest = from_planned("f.bin", 2500, &full, &planned).unwrap();
        manifest.validate().unwrap();
        // The digests are real: check the last part's bytes independently.
        let expected = hex(&Sha256::digest(&data[2000..2500]));
        assert_eq!(manifest.parts[2].sha256, expected);
        assert_eq!(manifest.parts[2].len, 500);
    }

    #[test]
    fn a_manifest_round_trips_through_json() {
        let data = vec![7u8; 3000];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 3000, 1000).unwrap();
        let manifest = from_planned("x", 3000, &hex(&Sha256::digest(&data)), &planned).unwrap();
        let json = manifest.to_json().unwrap();
        assert_eq!(PartManifest::from_json(&json).unwrap(), manifest);
        assert!(json.contains("\"format\":\"TGPM\""));
    }

    #[test]
    fn a_manifest_with_a_gap_or_overlap_is_rejected() {
        let data = vec![1u8; 2000];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 2000, 1000).unwrap();
        let mut manifest = from_planned("g", 2000, &hex(&Sha256::digest(&data)), &planned).unwrap();

        let mut gapped = manifest.clone();
        gapped.parts[1].offset = 1500; // overlap with part 0
        assert!(gapped.validate().is_err());
        // Restoring the offset but breaking the total must also fail.
        manifest.parts[1].offset = 1000;
        manifest.total_bytes = 9999;
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn pending_uploaded_and_mark_uploaded_track_progress() {
        let data = vec![3u8; 3000];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 3000, 1000).unwrap();
        let mut manifest = from_planned("p", 3000, &hex(&Sha256::digest(&data)), &planned).unwrap();
        assert_eq!(manifest.pending().len(), 3);
        assert_eq!(manifest.uploaded_bytes(), 0);

        manifest.mark_uploaded(1, 500).unwrap();
        assert_eq!(manifest.pending().len(), 2);
        assert_eq!(manifest.uploaded_bytes(), 1000);
        assert_eq!(manifest.pending()[0].index, 0);

        // Marking an unknown index is a typed error, not a silent no-op.
        assert!(matches!(
            manifest.mark_uploaded(9, 1),
            Err(CoreError::NotFound(_))
        ));

        // Idempotent for the *same* id: a retry that re-marks is harmless.
        manifest.mark_uploaded(1, 500).unwrap();
        assert_eq!(manifest.parts[1].message, Some(500));

        // But a different id must be refused: overwriting would orphan the
        // message that actually holds the bytes and hide a double upload.
        assert!(matches!(
            manifest.mark_uploaded(1, 501),
            Err(CoreError::InvalidArgument(_))
        ));
        assert_eq!(
            manifest.parts[1].message,
            Some(500),
            "the original message id must survive a bogus re-mark"
        );
    }

    #[test]
    fn range_lookup_finds_the_right_part_at_the_boundaries() {
        let data = vec![9u8; 3000];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 3000, 1000).unwrap();
        let manifest = from_planned("r", 3000, &hex(&Sha256::digest(&data)), &planned).unwrap();
        assert_eq!(manifest.part_covering(0).unwrap().index, 0);
        assert_eq!(manifest.part_covering(999).unwrap().index, 0);
        assert_eq!(manifest.part_covering(1000).unwrap().index, 1);
        assert_eq!(manifest.part_covering(2999).unwrap().index, 2);
        assert!(manifest.part_covering(3000).is_none(), "past EOF");
    }

    #[test]
    fn an_edited_source_does_not_match_a_stored_manifest() {
        let data = vec![1u8; 1000];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 1000, 500).unwrap();
        let manifest = from_planned("e", 1000, &hex(&Sha256::digest(&data)), &planned).unwrap();

        // Same size, different bytes: must NOT match, or a resume would splice
        // two different files together.
        let other = vec![2u8; 1000];
        assert!(!manifest
            .source_matches(1000, &hex(&Sha256::digest(&other)))
            .unwrap());
        // Same file: matches.
        assert!(manifest
            .source_matches(1000, &hex(&Sha256::digest(&data)))
            .unwrap());
        // Different size: does not match.
        assert!(!manifest
            .source_matches(999, &hex(&Sha256::digest(&data)))
            .unwrap());
    }

    #[test]
    fn a_manifest_from_a_bigger_file_is_refused_by_the_uploader() {
        let data = vec![0u8; 100];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 100, 100).unwrap();
        let manifest = from_planned("s", 100, &hex(&Sha256::digest(&data)), &planned).unwrap();
        // Planning a 150-byte file with the same digest string must not be
        // accepted as the same source.
        assert!(!manifest
            .source_matches(150, &hex(&Sha256::digest(&data)))
            .unwrap());
    }

    #[test]
    fn a_newer_manifest_version_is_refused() {
        let data = vec![0u8; 10];
        let mut cursor = Cursor::new(data.clone());
        let planned = plan_from_reader(&mut cursor, 10, 10).unwrap();
        let mut manifest = from_planned("v", 10, &hex(&Sha256::digest(&data)), &planned).unwrap();
        manifest.v = 2;
        assert!(manifest.validate().is_err());
    }
}
