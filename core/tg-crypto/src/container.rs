//! Per-record encryption and the offset arithmetic that makes seeking cheap.
//!
//! A record is `ciphertext || tag` where the ciphertext is `min(chunk_size,
//! remaining)` bytes. Because every record has a fixed *maximum* size, the
//! byte offset of record `i` is a closed-form function — no index table, no
//! scan, no extra round trip to Telegram.

use crate::{
    base64_encode, nonce_prefix, sha256_hex, CoreError, CoreResult, Key32, ObjectHeader, TAG_LEN,
};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

/// Which AAD a record is bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AadMode {
    /// `"tgce|v1|<header-hash>|chunk|<index>"` — production.
    HeaderBound,
    /// `"tgce-test-aad"` — used only by vectors that need a fixed, printable
    /// AAD. Never written by [`encrypt_record`] callers in the app.
    Fixed,
}

impl AadMode {
    /// The header-bound AAD for one record.
    pub fn aad(&self, header_hash: &[u8; 32], chunk_index: u64) -> Vec<u8> {
        match self {
            AadMode::Fixed => b"tgce-test-aad".to_vec(),
            AadMode::HeaderBound => {
                let mut aad = Vec::with_capacity(8 + 2 + 32 + 7 + 8);
                aad.extend_from_slice(b"tgce|v1|");
                aad.extend_from_slice(header_hash);
                aad.extend_from_slice(b"|chunk|");
                aad.extend_from_slice(&chunk_index.to_be_bytes());
                aad
            }
        }
    }
}

/// Where each record lives in the blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordLayout {
    /// Bytes of `header_len_u32 || header_json` before the first record.
    pub data_offset: u64,
    /// Plaintext bytes per full chunk.
    pub chunk_size: u64,
}

impl RecordLayout {
    /// Build from a parsed header plus its serialised length.
    pub fn new(header: &ObjectHeader, header_json_len: usize) -> CoreResult<Self> {
        Ok(Self {
            data_offset: 4 + header_json_len as u64,
            chunk_size: u64::from(header.chunk_size),
        })
    }

    /// Number of records for `plaintext_size` bytes; 0 for an empty file.
    pub fn record_count(&self, header: &ObjectHeader) -> u64 {
        if header.plaintext_size == 0 {
            0
        } else {
            header.plaintext_size.div_ceil(self.chunk_size)
        }
    }

    /// Ciphertext bytes of record `index` (plaintext part, no tag).
    pub fn record_plaintext_len(&self, header: &ObjectHeader, index: u64) -> CoreResult<u64> {
        let count = self.record_count(header);
        if index >= count {
            return Err(CoreError::InvalidArgument(format!(
                "record {index} outside 0..{count}"
            )));
        }
        let start = index * self.chunk_size;
        Ok((header.plaintext_size - start).min(self.chunk_size))
    }

    /// Byte offset of record `index` within the blob (including its tag).
    pub fn record_offset(&self, index: u64) -> u64 {
        self.data_offset + index * (self.chunk_size + TAG_LEN as u64)
    }

    /// Total ciphertext length implied by the header.
    pub fn total_len(&self, header: &ObjectHeader) -> CoreResult<u64> {
        let count = self.record_count(header);
        if count == 0 {
            return Ok(self.data_offset);
        }
        let full = count - 1;
        let last_len = self.record_plaintext_len(header, full)?;
        Ok(self.record_offset(full) + last_len + TAG_LEN as u64)
    }
}

/// ASCII hash of the header bytes, used as the AAD binding.
pub fn header_hash(header_bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(header_bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Human-checkable form of a header hash (what a recovery bundle pins).
pub fn header_hash_hex(header_bytes: &[u8]) -> String {
    sha256_hex(&header_bytes)
}

/// Seal one record.
///
/// `index` is both the nonce suffix and part of the AAD, so the same plaintext
/// at two indexes yields different ciphertext, and moving a record to another
/// slot fails to open.
pub fn encrypt_record(
    key: &Key32,
    prefix: &[u8; 16],
    mode: AadMode,
    header_hash: &[u8; 32],
    index: u64,
    plaintext: &[u8],
) -> CoreResult<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .map_err(|_| CoreError::InvalidArgument("bad key length".into()))?;
    let nonce = nonce_for(prefix, index);
    let aad = mode.aad(header_hash, index);
    cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| CoreError::InvalidArgument("encryption failed".into()))
}

/// Open one record. Any tampering (bytes, index, header, tag) returns an error
/// and **no partial plaintext**.
pub fn decrypt_record(
    key: &Key32,
    prefix: &[u8; 16],
    mode: AadMode,
    header_hash: &[u8; 32],
    index: u64,
    record: &[u8],
) -> CoreResult<Vec<u8>> {
    if record.len() < TAG_LEN {
        return Err(CoreError::Integrity("record shorter than its tag".into()));
    }
    let cipher = XChaCha20Poly1305::new_from_slice(key.as_bytes())
        .map_err(|_| CoreError::InvalidArgument("bad key length".into()))?;
    let nonce = nonce_for(prefix, index);
    let aad = mode.aad(header_hash, index);
    cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: record,
                aad: &aad,
            },
        )
        .map_err(|_| CoreError::Integrity(format!("record {index} failed authentication")))
}

fn nonce_for(prefix: &[u8; 16], index: u64) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..16].copy_from_slice(prefix);
    nonce[16..].copy_from_slice(&index.to_be_bytes());
    nonce
}

/// Offsets of every record, for a streaming reader that wants to plan ranges.
pub fn iter_record_offsets(layout: &RecordLayout, header: &ObjectHeader) -> CoreResult<Vec<u64>> {
    let count = layout.record_count(header);
    let mut out = Vec::with_capacity(count as usize);
    for index in 0..count {
        out.push(layout.record_offset(index));
    }
    Ok(out)
}

/// Convenience for tools/tests: encode a nonce prefix for a header literal.
pub fn encode_prefix(prefix: &[u8; 16]) -> String {
    base64_encode(prefix)
}

/// Re-export so callers can build a header without importing `nonce_prefix`.
pub fn header_nonce_prefix(header: &ObjectHeader) -> CoreResult<[u8; 16]> {
    nonce_prefix(header)
}

/// Total record count without building a layout (needs the header only).
pub fn record_count(header: &ObjectHeader) -> u64 {
    if header.plaintext_size == 0 {
        0
    } else {
        header.plaintext_size.div_ceil(u64::from(header.chunk_size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key32 {
        Key32::from_bytes([9u8; 32])
    }

    fn prefix() -> [u8; 16] {
        [3u8; 16]
    }

    #[test]
    fn a_record_round_trips_and_is_bound_to_its_index() {
        let hash = [7u8; 32];
        let ct =
            encrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 5, b"hello").unwrap();
        assert_eq!(
            decrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 5, &ct).unwrap(),
            b"hello"
        );
        // Same bytes, different index: the nonce AND the AAD change.
        assert!(decrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 6, &ct).is_err());
    }

    #[test]
    fn a_record_is_bound_to_the_header_it_was_written_under() {
        let ct = encrypt_record(
            &key(),
            &prefix(),
            AadMode::HeaderBound,
            &[1u8; 32],
            0,
            b"payload",
        )
        .unwrap();
        // A mutated header (different hash) must not open the record.
        assert!(
            decrypt_record(&key(), &prefix(), AadMode::HeaderBound, &[2u8; 32], 0, &ct).is_err()
        );
    }

    #[test]
    fn any_single_bit_flip_fails_closed_without_partial_plaintext() {
        let hash = [0u8; 32];
        let ct = encrypt_record(
            &key(),
            &prefix(),
            AadMode::HeaderBound,
            &hash,
            0,
            &[0xAB; 64],
        )
        .unwrap();
        for byte in 0..ct.len() {
            let mut broken = ct.clone();
            broken[byte] ^= 0x01;
            assert!(
                decrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 0, &broken).is_err(),
                "flip at byte {byte} must be detected"
            );
        }
    }

    #[test]
    fn truncated_records_are_rejected_before_decryption() {
        let hash = [0u8; 32];
        let ct = encrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 0, b"x").unwrap();
        assert!(decrypt_record(
            &key(),
            &prefix(),
            AadMode::HeaderBound,
            &hash,
            0,
            &ct[..ct.len() - 1]
        )
        .is_err());
        assert!(decrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 0, &[]).is_err());
    }

    #[test]
    fn nonce_prefix_must_match_or_nothing_opens() {
        let hash = [0u8; 32];
        let ct = encrypt_record(&key(), &prefix(), AadMode::HeaderBound, &hash, 0, b"z").unwrap();
        let mut other = prefix();
        other[0] ^= 0xFF;
        assert!(decrypt_record(&key(), &other, AadMode::HeaderBound, &hash, 0, &ct).is_err());
    }

    #[test]
    fn record_offsets_are_closed_form_and_stay_inside_the_total() {
        let header = ObjectHeader {
            format: crate::FORMAT_MAGIC.into(),
            v: crate::FORMAT_VERSION,
            chunk_size: 64 * 1024,
            nonce_prefix_b64: encode_prefix(&prefix()),
            tag_len: 16,
            plaintext_size: 64 * 1024 * 3 + 100,
            plaintext_sha256: "a".repeat(64),
            name: crate::NameProtection::Plain { name: "f".into() },
            mime: None,
            slots: vec![],
        };
        let layout = RecordLayout::new(&header, 200).unwrap();
        assert_eq!(layout.record_count(&header), 4);
        assert_eq!(layout.record_offset(0), 204);
        assert_eq!(layout.record_offset(1), 204 + 64 * 1024 + 16);
        let total = layout.total_len(&header).unwrap();
        // last record: 100 plaintext + tag
        assert_eq!(total, layout.record_offset(3) + 100 + 16);
        // Last record's plaintext length is what remains, not a full chunk.
        assert_eq!(layout.record_plaintext_len(&header, 3).unwrap(), 100);
        assert!(layout.record_plaintext_len(&header, 4).is_err());
    }

    #[test]
    fn an_empty_file_has_no_records_and_no_data() {
        let header = ObjectHeader {
            format: crate::FORMAT_MAGIC.into(),
            v: crate::FORMAT_VERSION,
            chunk_size: 64 * 1024,
            nonce_prefix_b64: encode_prefix(&prefix()),
            tag_len: 16,
            plaintext_size: 0,
            plaintext_sha256: "b".repeat(64),
            name: crate::NameProtection::Plain { name: "e".into() },
            mime: None,
            slots: vec![],
        };
        let layout = RecordLayout::new(&header, 120).unwrap();
        assert_eq!(layout.record_count(&header), 0);
        assert_eq!(layout.total_len(&header).unwrap(), 124);
    }
}
