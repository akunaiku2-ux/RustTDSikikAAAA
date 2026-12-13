//! Range decryption straight from a seekable reader.
//!
//! [`crate::open_range`] needs the whole blob in memory. That is fine for a
//! test and wrong for a 1.9 GB part on a phone: the entire point of the record
//! layout is that byte `[a,b)` only needs the records that cover it.
//!
//! This module does the arithmetic and the seeks — and nothing else. It does
//! not touch Telegram, a cache or an index: it takes any `Read + Seek` and asks
//! for exactly the bytes it needs. The loopback streaming server
//! (`tg-stream`) uses it with a file handle; a future fetch-through cache can
//! use it with an HTTP-range reader.
//!
//! The property that matters is *how much* it reads, and it is tested: serving
//! a 1 KiB range out of a 4 MiB object must read about two records, not 4 MiB.

use crate::container::{header_hash, AadMode, RecordLayout};
use crate::object::RangeRead;
use crate::{nonce_prefix, CoreError, CoreResult, Key32, ObjectHeader, TAG_LEN};
use std::io::{Read, Seek, SeekFrom};

/// A header as stored on the wire.
///
/// The **raw JSON bytes** are kept, because the AAD binds `sha256(header_json)`
/// exactly as written. Re-serialising to recompute that hash looks equivalent
/// and is not: a file whose stored header has different whitespace would then
/// be accepted (its records would authenticate against the canonical form)
/// even though the bytes a reader sees are not the bytes the writer signed.
#[derive(Debug, Clone)]
pub struct OpenedHeader {
    pub header: ObjectHeader,
    /// Header JSON exactly as stored.
    pub raw: Vec<u8>,
    /// `4 + raw.len()`: where the first record starts.
    pub wire_len: u64,
}

/// Read just the header from a reader.
pub fn read_header<R: Read + Seek>(reader: &mut R) -> CoreResult<OpenedHeader> {
    reader
        .seek(SeekFrom::Start(0))
        .map_err(|e| CoreError::InvalidArgument(format!("seek to header: {e}")))?;
    let mut len_bytes = [0u8; 4];
    reader.read_exact(&mut len_bytes).map_err(|e| {
        CoreError::InvalidArgument(format!("blob shorter than its length prefix: {e}"))
    })?;
    let json_len = u32::from_le_bytes(len_bytes) as usize;
    if json_len > crate::MAX_HEADER_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "header length {json_len} exceeds {}",
            crate::MAX_HEADER_BYTES
        )));
    }
    let mut raw = vec![0u8; json_len];
    reader.read_exact(&mut raw).map_err(|e| {
        CoreError::InvalidArgument(format!("blob truncated inside the header: {e}"))
    })?;
    let header = ObjectHeader::from_bytes(&raw)?;
    Ok(OpenedHeader {
        header,
        wire_len: 4 + json_len as u64,
        raw,
    })
}

/// Decrypt `[offset, offset+len)` from a seekable TGCE reader.
///
/// Reads: the header, then only the record bytes that cover the range. The
/// caller keeps ownership of the reader, so the same handle can serve many
/// ranges (which is what a media player does: a seek, then a burst).
///
/// `offset > plaintext_size` is an error; an overshoot past EOF is clamped
/// (the same contract as [`crate::open_range`]).
pub fn decrypt_range<R: Read + Seek>(
    reader: &mut R,
    content_key: &Key32,
    offset: u64,
    len: u64,
) -> CoreResult<RangeRead> {
    // `read_header` rewinds, so this is safe to call repeatedly on one handle.
    let opened = read_header(reader)?;
    decrypt_range_with_header(reader, content_key, &opened, offset, len)
}

/// [`decrypt_range`] when the header is already parsed (a server that keeps
/// one file open and serves many ranges should parse once).
pub fn decrypt_range_with_header<R: Read + Seek>(
    reader: &mut R,
    content_key: &Key32,
    opened: &OpenedHeader,
    offset: u64,
    len: u64,
) -> CoreResult<RangeRead> {
    let header = &opened.header;
    if offset > header.plaintext_size {
        return Err(CoreError::InvalidArgument("offset past end of file".into()));
    }
    let len = len.min(header.plaintext_size - offset);
    if len == 0 {
        return Ok(RangeRead {
            plaintext: Vec::new(),
            cipher_offset: 0,
            cipher_len: 0,
        });
    }

    // Hash the bytes that are actually on disk. This is the whole reason
    // `OpenedHeader` carries `raw`.
    let hash = header_hash(&opened.raw);
    let prefix = nonce_prefix(header)?;
    let layout = RecordLayout::new(header, opened.raw.len())?;
    let range = header.sizing()?.map_plaintext_range(offset, len)?;

    let first_index = range.first_chunk;
    let last_index = first_index + range.chunk_count - 1;
    let first_record_off = layout.record_offset(first_index);
    let last_plaintext = layout.record_plaintext_len(header, last_index)?;
    let last_record_off = layout.record_offset(last_index);
    let cipher_len = last_record_off + last_plaintext + TAG_LEN as u64 - first_record_off;

    if cipher_len > MAX_RANGE_READ_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "range needs {cipher_len} ciphertext bytes, above the {MAX_RANGE_READ_BYTES} cap; \
             read in smaller windows"
        )));
    }

    reader
        .seek(SeekFrom::Start(first_record_off))
        .map_err(|e| CoreError::InvalidArgument(format!("seek to record: {e}")))?;
    let mut window = vec![0u8; cipher_len as usize];
    reader
        .read_exact(&mut window)
        .map_err(|e| CoreError::InvalidArgument(format!("short read of record window: {e}")))?;

    let mut out = Vec::with_capacity(len as usize);
    for chunk in 0..range.chunk_count {
        let index = first_index + chunk;
        let record_plaintext = layout.record_plaintext_len(header, index)? as usize;
        let start = (layout.record_offset(index) - first_record_off) as usize;
        let end = start + record_plaintext + TAG_LEN;
        let plaintext = crate::decrypt_record(
            content_key,
            &prefix,
            AadMode::HeaderBound,
            &hash,
            index,
            &window[start..end],
        )?;
        let skip = if chunk == 0 {
            range.plaintext_skip as usize
        } else {
            0
        };
        let take = (len as usize - out.len()).min(plaintext.len().saturating_sub(skip));
        out.extend_from_slice(&plaintext[skip..skip + take]);
    }
    if out.len() as u64 != len {
        return Err(CoreError::Integrity(format!(
            "decrypted {} bytes for a {len}-byte range",
            out.len()
        )));
    }

    Ok(RangeRead {
        plaintext: out,
        cipher_offset: first_record_off,
        cipher_len,
    })
}

/// Cap on one seekable read.
///
/// A media player asks for at most a few hundred KiB; a 16 MiB chunk size with
/// a wide range could otherwise allocate a large buffer in one go. Callers that
/// genuinely need more should ask for several windows (the server does exactly
/// that).
pub const MAX_RANGE_READ_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{seal, SealRequest};
    use std::io::Cursor;

    /// Counts how many bytes were actually pulled from the underlying reader.
    struct Counting<R> {
        inner: R,
        read: u64,
    }

    impl<R: Read> Read for Counting<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.read += n as u64;
            Ok(n)
        }
    }

    impl<R: Seek> Seek for Counting<R> {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(pos)
        }
    }

    /// Seal a fixture and return the blob plus the **content key**.
    ///
    /// The distinction matters (D-031): the vault key only opens a *slot*, and
    /// the slot yields a per-object random content key. An earlier version of
    /// this helper returned the vault key, and every test failed with
    /// "record 0 failed authentication" — a good demonstration that the two
    /// keys are genuinely different things and not a cosmetic split.
    fn sealed(len: usize, chunk: u32) -> (Vec<u8>, Key32) {
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let vault = Key32::from_bytes([0x31u8; 32]);
        let sealed = seal(SealRequest {
            plaintext: &data,
            name: "movie.mp4",
            mime: Some("video/mp4"),
            chunk_size: Some(chunk),
            key_material: vec![crate::KeyMaterial::Vault(vault.clone())],
        })
        .unwrap();
        let content = crate::open_content_key(&sealed.header, &crate::KeyMaterial::Vault(vault))
            .expect("the vault key opens its own slot");
        (sealed.blob, content)
    }

    #[test]
    fn a_seekable_read_matches_the_in_memory_one() {
        let (blob, key) = sealed(300 * 1024 + 17, 64 * 1024);
        let mut cursor = Cursor::new(blob.clone());
        for (offset, len) in [(0u64, 10u64), (65_535, 10), (100_000, 512), (299_000, 5000)] {
            let seekable = decrypt_range(&mut cursor, &key, offset, len).unwrap();
            let in_memory = crate::open_range_with_key(&blob, &key, offset, len).unwrap();
            assert_eq!(seekable.plaintext, in_memory.plaintext, "at {offset}+{len}");
            assert_eq!(seekable.cipher_offset, in_memory.cipher_offset);
            assert_eq!(seekable.cipher_len, in_memory.cipher_len);
        }
    }

    #[test]
    fn reading_a_small_range_reads_only_two_records() {
        // 4 MiB object, 64 KiB records. A 1 KiB read in the middle must touch
        // the header plus at most two records — the whole premise of the format.
        let (blob, key) = sealed(4 * 1024 * 1024, 64 * 1024);
        let mut counting = Counting {
            inner: Cursor::new(blob.clone()),
            read: 0,
        };
        let read = decrypt_range(&mut counting, &key, 2 * 1024 * 1024, 1024).unwrap();
        assert_eq!(read.plaintext.len(), 1024);
        let record = 64 * 1024 + TAG_LEN as u64;
        let header_allowance = 1024; // JSON header fits easily
        assert!(
            counting.read <= header_allowance + 2 * record,
            "read {} of {} bytes; expected ≈ header + 2 records",
            counting.read,
            blob.len()
        );
        // And it really is a tiny fraction of the object.
        assert!(counting.read * 50 < blob.len() as u64);
    }

    #[test]
    fn the_header_is_parsed_once_and_reused_across_ranges() {
        let (blob, key) = sealed(512 * 1024, 64 * 1024);
        let mut reader = Cursor::new(blob.clone());
        let opened = read_header(&mut reader).unwrap();
        let mut total = 0u64;
        for offset in [0u64, 100_000, 400_000] {
            let read = decrypt_range_with_header(&mut reader, &key, &opened, offset, 100).unwrap();
            total += read.plaintext.len() as u64;
        }
        assert_eq!(total, 300);
    }

    #[test]
    fn a_truncated_or_corrupt_window_fails_closed() {
        let (blob, key) = sealed(200 * 1024, 64 * 1024);
        // Truncated file: the last record is missing. The read must ask for a
        // range that actually touches it (190 000 was inside record 2, which
        // is intact — a test that expects failure has to aim at the damage).
        let cut = blob[..blob.len() - 500].to_vec();
        let mut cursor = Cursor::new(cut);
        assert!(
            decrypt_range(&mut cursor, &key, 195_000, 5000).is_err(),
            "reading into the missing tail must fail"
        );

        // Flipped bit in the middle record.
        let mut broken = blob.clone();
        let idx = blob.len() / 2;
        broken[idx] ^= 0x01;
        let mut cursor = Cursor::new(broken);
        let result = decrypt_range(&mut cursor, &key, 100_000, 1000);
        assert!(result.is_err(), "a flipped bit must not decrypt");
    }

    #[test]
    fn a_wrong_key_fails_and_returns_no_plaintext() {
        let (blob, _) = sealed(128 * 1024, 64 * 1024);
        let wrong = Key32::from_bytes([0x77u8; 32]);
        let mut cursor = Cursor::new(blob);
        match decrypt_range(&mut cursor, &wrong, 0, 100) {
            Err(CoreError::Integrity(msg)) => {
                assert!(msg.contains("failed authentication"), "{msg}")
            }
            other => panic!("expected Integrity, got {other:?}"),
        }
    }

    #[test]
    fn the_eof_contract_matches_the_in_memory_api() {
        let (blob, key) = sealed(1000, 64 * 1024);
        let mut cursor = Cursor::new(blob);
        assert!(
            decrypt_range(&mut cursor, &key, 1001, 10).is_err(),
            "past EOF"
        );
        let clamped = decrypt_range(&mut cursor, &key, 995, 100).unwrap();
        assert_eq!(clamped.plaintext.len(), 5);
        let empty = decrypt_range(&mut cursor, &key, 1000, 10).unwrap();
        assert!(empty.plaintext.is_empty());
    }

    #[test]
    fn the_header_hash_comes_from_disk_bytes_not_a_reserialisation() {
        // Rewrite the stored header JSON with extra whitespace and leave the
        // records untouched. The AAD binds the *original* bytes, so:
        //  * a reader that hashes what it read must reject the file, and
        //  * a reader that "helpfully" re-serialises and hashes that would
        //    accept it, which is the bug this test exists to prevent.
        let (blob, key) = sealed(10_000, 64 * 1024);
        let len = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]) as usize;
        let original = String::from_utf8(blob[4..4 + len].to_vec()).unwrap();
        let messy = format!(" {original} ");
        let mut tampered = Vec::new();
        tampered.extend_from_slice(&(messy.len() as u32).to_le_bytes());
        tampered.extend_from_slice(messy.as_bytes());
        tampered.extend_from_slice(&blob[4 + len..]);
        let mut cursor = Cursor::new(tampered);
        match decrypt_range(&mut cursor, &key, 0, 10) {
            Err(CoreError::Integrity(_)) => {}
            other => panic!("expected Integrity, got {other:?}"),
        }
    }

    #[test]
    fn one_handle_serves_many_ranges_without_rewinding_by_the_caller() {
        // The server keeps a file open and calls this repeatedly; it must not
        // depend on the caller's current position.
        let (blob, key) = sealed(300 * 1024, 64 * 1024);
        let mut cursor = Cursor::new(blob);
        for offset in [250_000u64, 0, 100_000, 0, 299_000] {
            let read = decrypt_range(&mut cursor, &key, offset, 50).unwrap();
            assert_eq!(read.plaintext.len(), 50, "at {offset}");
        }
    }
}
