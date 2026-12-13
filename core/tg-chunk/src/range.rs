//! Range → chunk/part mapping for streaming, and the encryption envelope
//! arithmetic that decides how much a ciphertext grows.
//!
//! This is the layer that makes **seek in an encrypted stream** possible: a
//! decrypted stream is addressed by plaintext offsets, and each plaintext
//! chunk maps to exactly one ciphertext record. Both directions are inverses,
//! which is property-tested below.

use tg_core_types::{CoreError, CoreResult};

/// One ciphertext record's footprint: `plaintext_len` bytes plus
/// `tag_len` authentication tag and no padding (our format keeps fixed
/// chunk sizes; the final record may be shorter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeSizing {
    pub chunk_size: u64,
    pub tag_len: u64,
}

impl EnvelopeSizing {
    /// Default: 1 MiB plaintext chunks, 16-byte Poly1305 tag.
    pub const DEFAULT: Self = Self {
        chunk_size: 1024 * 1024,
        tag_len: 16,
    };

    pub fn new(chunk_size: u64, tag_len: u64) -> CoreResult<Self> {
        if chunk_size == 0 || chunk_size > 16 * 1024 * 1024 {
            return Err(CoreError::InvalidArgument("chunk_size out of range".into()));
        }
        if tag_len == 0 || tag_len > 64 {
            return Err(CoreError::InvalidArgument("tag_len out of range".into()));
        }
        Ok(Self {
            chunk_size,
            tag_len,
        })
    }

    /// Number of chunks for a plaintext of `plaintext_len` bytes.
    pub fn chunk_count(&self, plaintext_len: u64) -> u64 {
        if plaintext_len == 0 {
            0
        } else {
            plaintext_len.div_ceil(self.chunk_size)
        }
    }

    /// Ciphertext length for a plaintext length. This is the number that must
    /// fit inside a Telegram part, hence the "leave room for the envelope" rule.
    pub fn ciphertext_len(&self, plaintext_len: u64) -> u64 {
        plaintext_len + self.chunk_count(plaintext_len) * self.tag_len
    }

    /// Plaintext capacity of a Telegram part of `part_bytes`, after the
    /// envelope overhead and a caller-provided header allowance.
    pub fn plaintext_capacity(&self, part_bytes: u64, header_bytes: u64) -> CoreResult<u64> {
        if part_bytes <= header_bytes {
            return Err(CoreError::InvalidArgument(
                "part smaller than header".into(),
            ));
        }
        let payload = part_bytes - header_bytes;
        // Worst case: every chunk costs chunk_size + tag_len.
        let per_chunk = self
            .chunk_size
            .checked_add(self.tag_len)
            .ok_or_else(|| CoreError::InvalidArgument("overflow".into()))?;
        let full_chunks = payload / per_chunk;
        let remainder = payload % per_chunk;
        // A partial chunk still carries a tag, so it only holds
        // `remainder.saturating_sub(tag_len)` plaintext bytes.
        Ok(full_chunks * self.chunk_size + remainder.saturating_sub(self.tag_len))
    }

    /// Ciphertext byte offset and length covering plaintext range
    /// `[offset, offset+len)`. Chunk-aligned on both ends: the caller decrypts
    /// whole records and slices, which keeps AEAD verification intact.
    pub fn map_plaintext_range(&self, offset: u64, len: u64) -> CoreResult<CipherRange> {
        if len == 0 {
            return Ok(CipherRange {
                first_chunk: offset / self.chunk_size,
                chunk_count: 0,
                cipher_offset: 0,
                cipher_len: 0,
                plaintext_skip: 0,
            });
        }
        let first_chunk = offset / self.chunk_size;
        let last_byte = offset
            .checked_add(len - 1)
            .ok_or_else(|| CoreError::InvalidArgument("range overflow".into()))?;
        let last_chunk = last_byte / self.chunk_size;
        let chunk_count = last_chunk - first_chunk + 1;
        let plaintext_skip = offset % self.chunk_size;
        let cipher_offset = first_chunk * (self.chunk_size + self.tag_len);
        let cipher_len = chunk_count * (self.chunk_size + self.tag_len);
        Ok(CipherRange {
            first_chunk,
            chunk_count,
            cipher_offset,
            cipher_len,
            plaintext_skip,
        })
    }
}

/// Result of [`EnvelopeSizing::map_plaintext_range`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CipherRange {
    /// Index of the first ciphertext record to read.
    pub first_chunk: u64,
    /// How many records to read.
    pub chunk_count: u64,
    /// Byte offset (within the ciphertext object) of the first record.
    pub cipher_offset: u64,
    /// Bytes to read from the ciphertext object.
    pub cipher_len: u64,
    /// Bytes to drop from the start of the first decrypted chunk.
    pub plaintext_skip: u64,
}

/// A slice of a file resolved to physical storage: part index, part offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSlice {
    pub part_index: u32,
    pub offset_in_part: u64,
    pub len: u64,
}

/// Map a logical file range onto one or more part slices, given the part size.
/// Used by the streaming server: a Range header becomes a list of part reads.
pub fn map_range_to_parts(
    file_size: u64,
    part_size: u64,
    offset: u64,
    len: u64,
) -> CoreResult<Vec<PartSlice>> {
    if part_size == 0 {
        return Err(CoreError::InvalidArgument("part_size must be > 0".into()));
    }
    if len == 0 {
        return Ok(Vec::new());
    }
    let end = offset
        .checked_add(len)
        .ok_or_else(|| CoreError::InvalidArgument("range overflow".into()))?;
    if end > file_size {
        return Err(CoreError::InvalidArgument(format!(
            "range {offset}..{end} exceeds file size {file_size}"
        )));
    }
    let mut out = Vec::new();
    let mut cursor = offset;
    while cursor < end {
        let part_index = (cursor / part_size) as u32;
        let offset_in_part = cursor % part_size;
        let part_remaining = part_size - offset_in_part;
        let take = part_remaining.min(end - cursor);
        out.push(PartSlice {
            part_index,
            offset_in_part,
            len: take,
        });
        cursor += take;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn ciphertext_len_zero_and_small() {
        let s = EnvelopeSizing::DEFAULT;
        assert_eq!(s.ciphertext_len(0), 0);
        assert_eq!(s.ciphertext_len(1), 1 + 16);
        assert_eq!(s.ciphertext_len(s.chunk_size), s.chunk_size + 16);
        assert_eq!(s.ciphertext_len(s.chunk_size + 1), s.chunk_size + 1 + 32);
    }

    #[test]
    fn capacity_leaves_room_for_tags() {
        let s = EnvelopeSizing::DEFAULT;
        let cap = s.plaintext_capacity(1_900_000_000, 4096).unwrap();
        assert!(s.ciphertext_len(cap) <= 1_900_000_000 - 4096);
        assert!(cap < 1_900_000_000);
    }

    #[test]
    fn range_mapping_is_chunk_aligned() {
        let s = EnvelopeSizing::DEFAULT;
        let r = s.map_plaintext_range(0, 10).unwrap();
        assert_eq!(r.first_chunk, 0);
        assert_eq!(r.chunk_count, 1);
        assert_eq!(r.cipher_offset, 0);
        assert_eq!(r.cipher_len, s.chunk_size + s.tag_len);
        assert_eq!(r.plaintext_skip, 0);

        let r = s.map_plaintext_range(s.chunk_size - 1, 2).unwrap();
        assert_eq!(r.first_chunk, 0);
        assert_eq!(r.chunk_count, 2);
        assert_eq!(r.plaintext_skip, s.chunk_size - 1);
    }

    #[test]
    fn empty_range_is_empty() {
        let s = EnvelopeSizing::DEFAULT;
        let r = s.map_plaintext_range(123, 0).unwrap();
        assert_eq!(r.chunk_count, 0);
        assert_eq!(r.cipher_len, 0);
    }

    #[test]
    fn range_overflow_is_rejected() {
        let s = EnvelopeSizing::DEFAULT;
        assert!(s.map_plaintext_range(u64::MAX, 2).is_err());
    }

    #[test]
    fn part_mapping_single_and_crossing() {
        let parts = map_range_to_parts(1000, 400, 0, 100).unwrap();
        assert_eq!(
            parts,
            vec![PartSlice {
                part_index: 0,
                offset_in_part: 0,
                len: 100
            }]
        );

        let parts = map_range_to_parts(1000, 400, 350, 100).unwrap();
        assert_eq!(
            parts,
            vec![
                PartSlice {
                    part_index: 0,
                    offset_in_part: 350,
                    len: 50
                },
                PartSlice {
                    part_index: 1,
                    offset_in_part: 0,
                    len: 50
                },
            ]
        );
    }

    #[test]
    fn part_mapping_rejects_out_of_range() {
        assert!(map_range_to_parts(1000, 400, 900, 200).is_err());
        assert!(map_range_to_parts(1000, 0, 0, 1).is_err());
        assert!(map_range_to_parts(1000, 400, u64::MAX, 10).is_err());
    }

    #[test]
    fn part_mapping_empty_range() {
        assert!(map_range_to_parts(1000, 400, 0, 0).unwrap().is_empty());
    }

    proptest! {
        /// Reading any range must cover exactly that range, in order, with no
        /// gaps and no overlaps.
        #[test]
        fn ranges_tile_exactly(
            file_size in 1u64..5_000_000,
            part_size in 1u64..1_000_000,
            offset_seed in 0u64..5_000_000,
            len_seed in 0u64..5_000_000,
        ) {
            let offset = offset_seed % file_size;
            let len = (len_seed % (file_size - offset)).min(file_size - offset);
            let slices = map_range_to_parts(file_size, part_size, offset, len).unwrap();
            let total: u64 = slices.iter().map(|s| s.len).sum();
            prop_assert_eq!(total, len);
            let mut expected = offset;
            for s in &slices {
                prop_assert_eq!(s.part_index as u64, expected / part_size);
                prop_assert_eq!(s.offset_in_part, expected % part_size);
                expected += s.len;
            }
        }

        /// Cipher-range mapping must be the inverse of the plaintext layout:
        /// the ciphertext slice always covers the requested plaintext bytes.
        #[test]
        fn cipher_range_covers_request(
            chunk in 1u64..65536,
            offset in 0u64..10_000_000,
            len in 0u64..100_000,
        ) {
            let Some(s) = EnvelopeSizing::new(chunk, 16).ok() else { return Ok(()) };
            let r = s.map_plaintext_range(offset, len).unwrap();
            if len == 0 {
                prop_assert_eq!(r.cipher_len, 0);
                return Ok(());
            }
            // The decrypted bytes available at plaintext_skip must cover len.
            let decrypted_available = r.chunk_count * chunk - r.plaintext_skip;
            prop_assert!(decrypted_available >= len);
            // And the ciphertext slice length matches chunk_count records.
            prop_assert_eq!(r.cipher_len, r.chunk_count * (chunk + 16));
            prop_assert_eq!(r.cipher_offset, r.first_chunk * (chunk + 16));
        }
    }
}
