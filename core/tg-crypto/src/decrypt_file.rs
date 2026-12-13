//! Streaming decrypt: turn a sealed `.tgce` file into plaintext **without
//! loading it into memory**.
//!
//! ## Why this exists
//!
//! Until now the only whole-file entry points were:
//!
//! * `decrypt_range_to_file` - correct but it reads the **entire** blob into
//!   memory (`read_capped`, hard stop at 256 MB) before decrypting a slice;
//! * `decrypt_file_info` - reads the whole blob just to return the file name.
//!
//! So a 1.9 GB file could be uploaded in parts and streamed over HTTP, but
//! **could not be written back to disk**. That is the case this project exists
//! for, so the gap is closed here rather than papered over with a bigger cap.
//!
//! ## Design
//!
//! One pass over the file, window by window:
//!
//! ```text
//! header (parsed once)
//!   └─ for each window of <= WINDOW plaintext bytes:
//!        seek to the first record covering it
//!        read only those records (ciphertext)
//!        decrypt -> plaintext -> write
//! ```
//!
//! `crate::seek::decrypt_range` already does the hard part (record
//! alignment, AAD, nonce derivation); this module supplies the file handle, the
//! window loop, and the two things a real download needs:
//!
//! * **Atomic output.** Plaintext goes to `<out>.part` and is renamed only on
//!   success. A cancelled download never leaves a plausible-looking short file.
//! * **Whole-file verification.** The decrypted bytes are hashed as they are
//!   written and compared with the manifest's `whole_sha256`. A file that
//!   decrypts but does not match is deleted, not reported as done.
//!
//! ## What it deliberately does not do
//!
//! It does not fetch anything. `download_part` in the transfer layer writes the
//! ciphertext to disk; this reads that file. Keeping the network out means the
//! whole path is testable with a local file - which is the only way to test it
//! honestly before a real login exists.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::seek::{decrypt_range_with_header, read_header, OpenedHeader};
use crate::Key32;
use tg_core_types::{CoreError, CoreResult};

/// Plaintext bytes decrypted per inner request.
///
/// 4 MiB means a 1.9 GB file is ~475 windows and each window needs at most two
/// 64 KiB records read past its end, so the ciphertext read stays bounded and
/// proportional. Larger windows cost memory proportional to the window; smaller
/// ones add seek calls without reducing the bytes read (records are aligned).
pub const DEFAULT_WINDOW_BYTES: u64 = 4 * 1024 * 1024;

/// Facts about a sealed file that a download screen can show **before** asking
/// for a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedFileInfo {
    /// Plaintext size, from the authenticated header.
    pub plaintext_bytes: u64,
    /// Ciphertext size on disk.
    pub sealed_bytes: u64,
    /// Records (chunks) in the object.
    pub records: u64,
    /// Chunk size the file was sealed with (the header stores a `u32`).
    pub chunk_size: u32,
    /// Header bytes as stored; hashed, never trusted from a re-serialisation.
    pub header_len: u64,
}

/// Total length in bytes the sealed header describes, including its prefix.
///
/// Returns an error rather than a guess when the header is malformed: a caller
/// that cannot state the size cannot decide whether a copy is complete.
pub fn sealed_file_info(sealed_path: &str) -> CoreResult<SealedFileInfo> {
    let mut file = open(sealed_path)?;
    let opened = read_header(&mut file)?;
    let sealed_bytes = file
        .metadata()
        .map_err(|e| io_error("stat", sealed_path, e))?
        .len();
    let header = &opened.header;
    Ok(SealedFileInfo {
        plaintext_bytes: header.plaintext_size,
        sealed_bytes,
        records: crate::record_count(header),
        chunk_size: header.chunk_size,
        header_len: opened.wire_len,
    })
}

/// Decrypt a whole sealed file into `out_path`, streaming.
///
/// Returns the plaintext size written. The output appears atomically: on any
/// error, `<out_path>` is left untouched and the partial file is removed.
pub fn decrypt_file_streaming(
    sealed_path: &str,
    out_path: &str,
    content_key: &Key32,
    window_bytes: u64,
) -> CoreResult<u64> {
    decrypt_file_streaming_verified(sealed_path, out_path, content_key, window_bytes, None)
}

/// [`decrypt_file_streaming`] with an optional expected SHA-256 of the plaintext.
///
/// When `expected_sha256` is `Some`, the decrypted bytes are hashed as they are
/// written; a mismatch deletes the output and returns an error. This is the
/// check that catches "the parts are fine but they are not the file you meant".
pub fn decrypt_file_streaming_verified(
    sealed_path: &str,
    out_path: &str,
    content_key: &Key32,
    window_bytes: u64,
    expected_sha256: Option<&str>,
) -> CoreResult<u64> {
    if window_bytes == 0 {
        return Err(CoreError::InvalidArgument(
            "window size must be greater than zero".into(),
        ));
    }
    if window_bytes > crate::seek::MAX_RANGE_READ_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "window size {window_bytes} exceeds the {}-byte range cap",
            crate::seek::MAX_RANGE_READ_BYTES
        )));
    }
    let mut source = open(sealed_path)?;
    let opened = read_header(&mut source)?;
    let total = opened.header.plaintext_size;

    let out = Path::new(out_path);
    let partial = partial_path(out);
    // A stale partial from an interrupted run must not be appended to.
    let _ = std::fs::remove_file(&partial);
    let written = write_windows(
        &mut source,
        &opened,
        content_key,
        &partial,
        total,
        window_bytes,
    );

    match written {
        Ok(hash) => {
            if let Some(expected) = expected_sha256 {
                if !hash.eq_ignore_ascii_case(expected) {
                    let _ = std::fs::remove_file(&partial);
                    return Err(CoreError::InvalidArgument(format!(
                        "decrypted file hashes to {hash}, expected {expected}; \
                         the parts do not add up to the requested file"
                    )));
                }
            }
            std::fs::rename(&partial, out).map_err(|e| io_error("rename", out_path, e))?;
            Ok(total)
        }
        Err(e) => {
            // Never leave a partial that looks like a finished download.
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

fn write_windows(
    source: &mut File,
    opened: &OpenedHeader,
    content_key: &Key32,
    partial: &Path,
    total: u64,
    window_bytes: u64,
) -> CoreResult<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let out_file =
        File::create(partial).map_err(|e| io_error("create", &partial.display().to_string(), e))?;
    let mut writer = BufWriter::new(out_file);
    let mut offset = 0u64;
    // The header is parsed once and reused for every window. Calling
    // `decrypt_range` (which re-reads and re-parses the header) inside this loop
    // would be correct but turns a 475-window download into 475 header parses,
    // and makes a small-window caller accidentally quadratic.
    while offset < total {
        let want = window_bytes.min(total - offset);
        let read = decrypt_range_with_header(source, content_key, opened, offset, want)?;
        if read.plaintext.is_empty() && want > 0 {
            return Err(CoreError::InvalidArgument(format!(
                "range at {offset} returned no plaintext; sealed file is truncated"
            )));
        }
        hasher.update(&read.plaintext);
        writer
            .write_all(&read.plaintext)
            .map_err(|e| io_error("write", &partial.display().to_string(), e))?;
        offset += read.plaintext.len() as u64;
        if read.plaintext.len() as u64 != want {
            // Short read: the file claims more plaintext than it holds.
            return Err(CoreError::InvalidArgument(format!(
                "sealed file ended at {offset} of {total} plaintext bytes"
            )));
        }
    }
    // A zero-byte object has no windows; still produce the (empty) file.
    writer
        .flush()
        .map_err(|e| io_error("flush", &partial.display().to_string(), e))?;
    drop(writer);
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn partial_path(out: &Path) -> std::path::PathBuf {
    let mut name = out
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    name.push_str(".part");
    out.with_file_name(name)
}

fn open(path: &str) -> CoreResult<File> {
    File::open(path).map_err(|e| io_error("open", path, e))
}

fn io_error(what: &str, path: &str, e: std::io::Error) -> CoreError {
    CoreError::InvalidArgument(format!("{what} {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "tgdec-{tag}-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().to_string()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn key() -> Key32 {
        Key32::from_bytes([9u8; 32])
    }

    /// Seal `plain` into a `.tgce` file and return its path plus the content key.
    ///
    /// `seal()` generates a random content key and wraps it into one slot per
    /// `KeyMaterial`; the key to open the object with is therefore derived by
    /// `open_content_key`, not returned. These tests unwrap it the same way the
    /// rest of the codebase does (D-031: vault key != content key).
    fn sealed(dir: &TempDir, name: &str, plain: &[u8], chunk: u32) -> (String, Key32) {
        let path = dir.path(name);
        let sealed = crate::seal(crate::SealRequest {
            name: "payload.bin",
            mime: None,
            plaintext: plain,
            chunk_size: Some(chunk),
            key_material: vec![crate::KeyMaterial::Vault(key())],
        })
        .unwrap();
        std::fs::write(&path, &sealed.blob).unwrap();
        let content_key =
            crate::open_content_key(&sealed.header, &crate::KeyMaterial::Vault(key())).unwrap();
        (path, content_key)
    }

    #[test]
    fn info_reports_the_header_facts_without_a_key() {
        let dir = TempDir::new("info");
        let plain = vec![1u8; 100_000];
        let (path, _) = sealed(&dir, "a.tgce", &plain, 64 * 1024);
        let info = sealed_file_info(&path).unwrap();
        assert_eq!(info.plaintext_bytes, 100_000);
        assert_eq!(info.records, 2);
        assert_eq!(info.chunk_size, 64 * 1024);
        assert!(info.sealed_bytes > 100_000, "ciphertext has overhead");
        assert!(info.header_len > 0);
    }

    #[test]
    fn a_whole_file_round_trips_byte_for_byte() {
        let dir = TempDir::new("whole");
        let plain: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let (path, content_key) = sealed(&dir, "b.tgce", &plain, 64 * 1024);
        let out = dir.path("out.bin");
        let n = decrypt_file_streaming(&path, &out, &content_key, DEFAULT_WINDOW_BYTES).unwrap();
        assert_eq!(n, plain.len() as u64);
        assert_eq!(std::fs::read(&out).unwrap(), plain);
        // The .part file is gone after a success.
        assert!(!Path::new(&format!("{out}.part")).exists());
    }

    #[test]
    fn small_windows_produce_the_same_bytes_as_one_big_window() {
        let dir = TempDir::new("windows");
        let plain: Vec<u8> = (0..500_000u32).map(|i| (i * 7 % 253) as u8).collect();
        let (path, content_key) = sealed(&dir, "c.tgce", &plain, 64 * 1024);

        // A 1-byte window over 500 KB would be ~500,000 windows, and every
        // window re-parses the header - an accidentally quadratic test that
        // runs for minutes. The 1-byte case gets a file small enough to be
        // meaningful, and the bigger files use windows that still straddle
        // record boundaries.
        let tiny: Vec<u8> = (0..97u32).map(|i| (i * 11 % 251) as u8).collect();
        let (tiny_path, tiny_key) = sealed(&dir, "tiny.tgce", &tiny, 64 * 1024);
        let tiny_out = dir.path("tiny-out.bin");
        decrypt_file_streaming(&tiny_path, &tiny_out, &tiny_key, 1).unwrap();
        assert_eq!(std::fs::read(&tiny_out).unwrap(), tiny, "window 1");

        for window in [4095u64, 65_536, 1_000_000] {
            let out = dir.path(&format!("out-{window}.bin"));
            decrypt_file_streaming(&path, &out, &content_key, window).unwrap();
            assert_eq!(
                std::fs::read(&out).unwrap(),
                plain,
                "window {window} produced different bytes"
            );
        }
    }

    #[test]
    fn a_large_file_streams_without_holding_it_in_memory() {
        // 64 MB plaintext is well beyond what the old in-memory path would have
        // been comfortable with; the point is that the API does not care.
        let dir = TempDir::new("large");
        let plain = vec![7u8; 64 * 1024 * 1024];
        let (path, content_key) = sealed(&dir, "d.tgce", &plain, 1024 * 1024);
        let out = dir.path("out.bin");
        let n = decrypt_file_streaming(&path, &out, &content_key, DEFAULT_WINDOW_BYTES).unwrap();
        assert_eq!(n, plain.len() as u64);
        assert_eq!(std::fs::metadata(&out).unwrap().len(), plain.len() as u64);
    }

    #[test]
    fn a_zero_byte_object_yields_an_empty_file() {
        let dir = TempDir::new("zero");
        let (path, content_key) = sealed(&dir, "e.tgce", &[], 64 * 1024);
        let out = dir.path("out.bin");
        let n = decrypt_file_streaming(&path, &out, &content_key, DEFAULT_WINDOW_BYTES).unwrap();
        assert_eq!(n, 0);
        assert!(Path::new(&out).exists());
        assert_eq!(std::fs::metadata(&out).unwrap().len(), 0);
    }

    #[test]
    fn the_wrong_key_fails_and_leaves_no_output_behind() {
        let dir = TempDir::new("wrongkey");
        let (path, _) = sealed(&dir, "f.tgce", &vec![3u8; 50_000], 64 * 1024);
        let out = dir.path("out.bin");
        let wrong = Key32::from_bytes([1u8; 32]);
        assert!(decrypt_file_streaming(&path, &out, &wrong, DEFAULT_WINDOW_BYTES).is_err());
        assert!(!Path::new(&out).exists(), "no output on failure");
        assert!(
            !Path::new(&format!("{out}.part")).exists(),
            "no partial left behind"
        );
    }

    #[test]
    fn a_digest_mismatch_deletes_the_decrypted_file() {
        let dir = TempDir::new("digest");
        let plain = vec![5u8; 80_000];
        let (path, content_key) = sealed(&dir, "g.tgce", &plain, 64 * 1024);
        let out = dir.path("out.bin");
        let wrong_digest = "0".repeat(64);
        let err = decrypt_file_streaming_verified(
            &path,
            &out,
            &content_key,
            DEFAULT_WINDOW_BYTES,
            Some(&wrong_digest),
        )
        .unwrap_err();
        assert!(err.to_string().contains("hashes to"), "{err}");
        assert!(
            !Path::new(&out).exists(),
            "a file that fails verification must not survive"
        );
    }

    #[test]
    fn a_correct_digest_is_accepted_in_any_case() {
        let dir = TempDir::new("digestok");
        let plain = vec![6u8; 40_000];
        let (path, content_key) = sealed(&dir, "h.tgce", &plain, 64 * 1024);
        let out = dir.path("out.bin");
        let digest = crate::sha256_hex(&plain).to_uppercase();
        decrypt_file_streaming_verified(
            &path,
            &out,
            &content_key,
            DEFAULT_WINDOW_BYTES,
            Some(&digest),
        )
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), plain);
    }

    #[test]
    fn a_truncated_sealed_file_fails_instead_of_writing_a_short_output() {
        let dir = TempDir::new("truncated");
        let plain = vec![8u8; 200_000];
        let (path, content_key) = sealed(&dir, "i.tgce", &plain, 64 * 1024);
        let blob = std::fs::read(&path).unwrap();
        std::fs::write(&path, &blob[..blob.len() - 5000]).unwrap();
        let out = dir.path("out.bin");
        assert!(decrypt_file_streaming(&path, &out, &content_key, DEFAULT_WINDOW_BYTES).is_err());
        assert!(!Path::new(&out).exists());
    }

    #[test]
    fn a_zero_window_is_rejected_before_any_work() {
        let dir = TempDir::new("badwindow");
        let (path, content_key) = sealed(&dir, "j.tgce", &[1u8; 10], 64 * 1024);
        let out = dir.path("out.bin");
        assert!(decrypt_file_streaming(&path, &out, &content_key, 0).is_err());
        assert!(decrypt_file_streaming(
            &path,
            &out,
            &content_key,
            crate::seek::MAX_RANGE_READ_BYTES + 1
        )
        .is_err());
    }

    #[test]
    fn an_existing_output_is_replaced_only_after_success() {
        let dir = TempDir::new("replace");
        let plain = vec![4u8; 30_000];
        let (path, content_key) = sealed(&dir, "k.tgce", &plain, 64 * 1024);
        let out = dir.path("out.bin");
        std::fs::write(&out, b"older content").unwrap();
        // A failing attempt must leave the old file alone.
        let wrong = Key32::from_bytes([2u8; 32]);
        assert!(decrypt_file_streaming(&path, &out, &wrong, DEFAULT_WINDOW_BYTES).is_err());
        assert_eq!(std::fs::read(&out).unwrap(), b"older content");
        // A successful one replaces it.
        decrypt_file_streaming(&path, &out, &content_key, DEFAULT_WINDOW_BYTES).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), plain);
    }
}
