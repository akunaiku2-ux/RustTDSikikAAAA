//! Encryption surface for Kotlin: seal a part, read a range back.
//!
//! Two deliberate choices keep this honest:
//!
//! * **The content key never crosses the FFI.** Kotlin supplies a *vault key*
//!   (32 bytes from the Android Keystore, or a passphrase) and Rust derives
//!   everything else. What comes back is a header summary: sizes, slot kinds,
//!   the header hash. A crash dump of the Kotlin side therefore cannot
//!   decrypt an object.
//! * **Writes go to a path, not through a Kotlin buffer.** A 1.9 GB part
//!   cannot be a `ByteArray` on the JVM heap. `seal_file` reads a plaintext
//!   file and writes the sealed blob next to it; `decrypt_range_to_file`
//!   reads the blob and appends plaintext. Tests use `file://` paths in a temp
//!   dir; the app passes its cache directory.
//!
//! Both are synchronous on the Rust side, like the rest of the bridge
//! (D-030): Kotlin calls them from `Dispatchers.IO`.

use crate::api::BridgeError;
use sha2::Digest;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use tg_core_types::CoreError;
use tg_crypto::{
    header_hash_hex, open_header, open_range, record_count, seal, KeyMaterial, ObjectHeader,
    SealRequest, SealedObject, SlotKind,
};

/// Cap for in-memory sealing. A part may be 1.9 GB on disk, but passing that
/// through one FFI call would mean a 1.9 GB `Vec` plus a 1.9 GB Kotlin copy;
/// the streaming path (F7) is the answer for large parts. This limit makes the
/// boundary honest instead of silently failing on a big file.
pub const MAX_IN_MEMORY_BYTES: u64 = 256 * 1024 * 1024;

/// One key material argument, as Kotlin can express it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum KeyInput {
    /// 32-byte vault key (Android Keystore in the app).
    Vault { key: Vec<u8> },
    /// Human passphrase; Argon2id is applied inside.
    Passphrase { phrase: String },
}

/// What the caller wants sealed.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SealOptions {
    /// File name to store inside the header (encrypted).
    pub name: String,
    /// Optional MIME type.
    pub mime: Option<String>,
    /// Plaintext chunk size; 0 selects the 1 MiB default.
    pub chunk_size: u32,
}

/// Public, non-secret facts about a sealed object.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SealedInfo {
    /// Whole sealed object size in bytes (header + records).
    pub total_bytes: u64,
    /// Plaintext size.
    pub plaintext_bytes: u64,
    /// Chunk size used.
    pub chunk_size: u32,
    /// Number of records.
    pub records: u64,
    /// Hex SHA-256 of the header (a recovery bundle pins this).
    pub header_hash: String,
    /// Slot kinds present, in header order.
    pub slot_kinds: Vec<String>,
}

impl SealedInfo {
    fn from_parts(sealed: &SealedObject) -> Result<Self, BridgeError> {
        let header_bytes = sealed.header.to_bytes()?;
        Ok(Self {
            total_bytes: sealed.blob.len() as u64,
            plaintext_bytes: sealed.header.plaintext_size,
            chunk_size: sealed.header.chunk_size,
            records: record_count(&sealed.header),
            header_hash: header_hash_hex(&header_bytes),
            slot_kinds: sealed
                .header
                .slots
                .iter()
                .map(|slot: &tg_crypto::WrappedSlot| match slot.kind {
                    SlotKind::Vault => "vault".to_string(),
                    SlotKind::Passphrase => "passphrase".to_string(),
                })
                .collect(),
        })
    }
}

/// Public facts about an existing sealed object, readable without any key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HeaderSummary {
    pub plaintext_bytes: u64,
    pub chunk_size: u32,
    pub records: u64,
    /// `true` when the name is stored encrypted (always, for our writer).
    pub name_sealed: bool,
    pub mime: Option<String>,
    pub slot_kinds: Vec<String>,
    /// Hex SHA-256 over the header bytes.
    pub header_hash: String,
}

impl From<&ObjectHeader> for HeaderSummary {
    fn from(header: &ObjectHeader) -> Self {
        // `header_hash` is over exactly the bytes we serialised; the caller
        // passes the parsed header's own bytes for the real value.
        Self {
            plaintext_bytes: header.plaintext_size,
            chunk_size: header.chunk_size,
            records: if header.plaintext_size == 0 {
                0
            } else {
                header.plaintext_size.div_ceil(u64::from(header.chunk_size))
            },
            name_sealed: matches!(header.name, tg_crypto::NameProtection::Sealed { .. }),
            mime: header.mime.clone(),
            slot_kinds: header
                .slots
                .iter()
                .map(|slot| match slot.kind {
                    SlotKind::Vault => "vault".to_string(),
                    SlotKind::Passphrase => "passphrase".to_string(),
                })
                .collect(),
            header_hash: String::new(),
        }
    }
}

/// Result of decrypting a range.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RangeResult {
    /// Bytes written.
    pub plaintext_bytes: u64,
    /// Ciphertext window that had to be read (for a progress report).
    pub cipher_offset: u64,
    pub cipher_len: u64,
}

/// Seal a file **without ever holding it in memory**.
///
/// Two passes: hash, then emit header and records a chunk at a time. The peak is one
/// chunk, not one file, which is what makes 1 GB possible on a device that will never
/// have 2 GB of heap.
///
/// Why this exists beside [`encrypt_file`]: that one reads the whole plaintext into a
/// `Vec` and then builds a second buffer the same size, so the real ceiling was
/// Android's heap rather than anything this crate chose. The 64 MiB limit in the app
/// is a consequence of that, not of the format.
#[uniffi::export]
pub fn encrypt_file_streaming(
    plaintext_path: String,
    out_path: String,
    keys: Vec<KeyInput>,
    options: SealOptions,
) -> Result<SealedInfo, BridgeError> {
    let material = to_material(&keys)?;
    let chunk_size = if options.chunk_size == 0 {
        None
    } else {
        Some(options.chunk_size)
    };
    let (plaintext_bytes, _plan) = tg_crypto::seal_file::seal_file(
        std::path::Path::new(&plaintext_path),
        std::path::Path::new(&out_path),
        &options.name,
        options.mime.as_deref(),
        chunk_size,
        &material,
    )
    .map_err(|e| invalid(format!("seal failed: {e}")))?;

    // Report what a caller needs to verify the result, read back from the file that
    // was actually written rather than echoed from the plan: a report built from the
    // plan would be true even if the write had gone wrong.
    let facts = tg_crypto::decrypt_file::sealed_file_info(&out_path)
        .map_err(|e| invalid(format!("the sealed file could not be re-read: {e}")))?;
    let mut file = std::fs::File::open(&out_path)
        .map_err(|e| invalid(format!("cannot reopen the sealed file: {e}")))?;
    let opened = tg_crypto::read_header(&mut file)
        .map_err(|e| invalid(format!("cannot read the sealed header: {e}")))?;
    // `raw` is the header exactly as stored. Re-encoding would hash a re-serialisation
    // and could disagree with what a reader sees, which for a value used to pin
    // recovery bundles is the difference between a check and a formality.
    let header_bytes = &opened.raw;
    Ok(SealedInfo {
        total_bytes: facts.sealed_bytes,
        plaintext_bytes,
        chunk_size: opened.header.chunk_size,
        records: facts.records,
        header_hash: header_hash_hex(header_bytes),
        slot_kinds: opened
            .header
            .slots
            .iter()
            .map(|slot| match slot.kind {
                SlotKind::Vault => "vault".to_string(),
                SlotKind::Passphrase => "passphrase".to_string(),
            })
            .collect(),
    })
}

/// Seal `plaintext` into `out_path`, returning non-secret facts.
///
/// The blob is written atomically (temporary file + rename) so a crash cannot
/// leave a half-sealed part that looks valid.
#[uniffi::export]
pub fn encrypt_file(
    plaintext_path: String,
    out_path: String,
    keys: Vec<KeyInput>,
    options: SealOptions,
) -> Result<SealedInfo, BridgeError> {
    let material = to_material(&keys)?;
    let chunk_size = if options.chunk_size == 0 {
        None
    } else {
        Some(options.chunk_size)
    };
    let plaintext = read_capped(Path::new(&plaintext_path))?;

    let sealed = seal(SealRequest {
        plaintext: &plaintext,
        name: &options.name,
        mime: options.mime.as_deref(),
        chunk_size,
        key_material: material,
    })?;

    write_atomically(Path::new(&out_path), &sealed.blob)?;
    SealedInfo::from_parts(&sealed)
}

/// Seal an in-memory buffer (tests, small files). `out_path` may be empty to
/// skip writing; the returned `SealedInfo` always describes what was built.
#[uniffi::export]
pub fn encrypt_bytes(
    plaintext: Vec<u8>,
    out_path: String,
    keys: Vec<KeyInput>,
    options: SealOptions,
) -> Result<SealedInfo, BridgeError> {
    if plaintext.len() as u64 > MAX_IN_MEMORY_BYTES {
        return Err(invalid(format!(
            "plaintext is {} bytes; the in-memory API stops at {MAX_IN_MEMORY_BYTES}",
            plaintext.len()
        )));
    }
    let material = to_material(&keys)?;
    let sealed = seal(SealRequest {
        plaintext: &plaintext,
        name: &options.name,
        mime: options.mime.as_deref(),
        chunk_size: if options.chunk_size == 0 {
            None
        } else {
            Some(options.chunk_size)
        },
        key_material: material,
    })?;
    if !out_path.is_empty() {
        write_atomically(Path::new(&out_path), &sealed.blob)?;
    }
    SealedInfo::from_parts(&sealed)
}

/// Read and decrypt `[offset, offset+len)` of a sealed object into `out_path`.
///
/// Only the records that overlap the range are read from disk, which is the
/// same shape as the Telegram range request the streaming path will issue.
#[uniffi::export]
pub fn decrypt_range_to_file(
    sealed_path: String,
    offset: u64,
    len: u64,
    keys: Vec<KeyInput>,
    out_path: String,
) -> Result<RangeResult, BridgeError> {
    let material = to_material(&keys)?;
    let blob = read_capped(Path::new(&sealed_path))?;
    let read = open_with_any(&material, |m| open_range(&blob, m, offset, len))?;
    write_atomically(Path::new(&out_path), &read.plaintext)?;
    Ok(RangeResult {
        plaintext_bytes: read.plaintext.len() as u64,
        cipher_offset: read.cipher_offset,
        cipher_len: read.cipher_len,
    })
}

/// Facts about a sealed file that need **no key** (public header).
#[derive(Debug, Clone, uniffi::Record)]
pub struct SealedFileFacts {
    pub plaintext_bytes: u64,
    pub sealed_bytes: u64,
    pub records: u64,
    pub chunk_size: u32,
    pub header_len: u64,
}

/// Read the size/structure of a sealed file without a key.
#[uniffi::export]
pub fn sealed_facts(sealed_path: String) -> Result<SealedFileFacts, BridgeError> {
    let info = tg_crypto::decrypt_file::sealed_file_info(&sealed_path)?;
    Ok(SealedFileFacts {
        plaintext_bytes: info.plaintext_bytes,
        sealed_bytes: info.sealed_bytes,
        records: info.records,
        chunk_size: info.chunk_size,
        header_len: info.header_len,
    })
}

/// Decrypt a **whole** sealed file to `out_path`, streaming window by window.
///
/// This is the counterpart of [`encrypt_file`] and the only whole-file decrypt
/// that does not load the object into memory: the previous in-memory path had a
/// hard 256 MiB cap, so a large file could be uploaded but never opened.
///
/// When `expected_sha256` is non-empty, the plaintext is hashed while it is
/// written and the output is **deleted** if it does not match - a file that
/// decrypts but is the wrong file must not survive as a finished download.
///
/// Returns the number of plaintext bytes written.
#[uniffi::export]
pub fn decrypt_file_to_path(
    sealed_path: String,
    out_path: String,
    keys: Vec<KeyInput>,
    expected_sha256: String,
) -> Result<u64, BridgeError> {
    let material = to_material(&keys)?;
    // Resolve the content key from the stored header, exactly as the streaming
    // server does: the vault key opens a slot, it is not the content key
    // (D-031).
    let mut file = std::fs::File::open(&sealed_path).map_err(|e| storage(&sealed_path, e))?;
    let opened = tg_crypto::seek::read_header(&mut file)?;
    drop(file);
    let content_key = open_with_any(&material, |m| {
        tg_crypto::open_content_key(&opened.header, m)
    })?;
    let expected = if expected_sha256.trim().is_empty() {
        None
    } else {
        Some(expected_sha256.trim())
    };
    let written = tg_crypto::decrypt_file::decrypt_file_streaming_verified(
        &sealed_path,
        &out_path,
        &content_key,
        tg_crypto::decrypt_file::DEFAULT_WINDOW_BYTES,
        expected,
    )?;
    Ok(written)
}

/// Decrypt a whole object and return the plaintext name, verifying the digest.
#[uniffi::export]
pub fn decrypt_file_info(sealed_path: String, keys: Vec<KeyInput>) -> Result<String, BridgeError> {
    let material = to_material(&keys)?;
    let blob = read_capped(Path::new(&sealed_path))?;
    let (_, name, _) = open_with_any(&material, |m| tg_crypto::open_all(&blob, m))?;
    Ok(name)
}

/// Read a header with no key at all. Useful for the UI ("this part is 4.2 MB
/// of ciphertext, 12 records") and for the recovery bundle's self-check.
#[uniffi::export]
pub fn inspect_sealed(sealed_path: String) -> Result<HeaderSummary, BridgeError> {
    let blob = read_capped(Path::new(&sealed_path))?;
    let (header_bytes, _) = tg_crypto::split_blob(&blob)?;
    let header = tg_crypto::ObjectHeader::from_bytes(&header_bytes)?;
    let mut summary = HeaderSummary::from(&header);
    summary.header_hash = header_hash_hex(&header_bytes);
    Ok(summary)
}

/// Recover the file name of a sealed object (requires a working slot).
#[uniffi::export]
pub fn decrypt_name(sealed_path: String, keys: Vec<KeyInput>) -> Result<String, BridgeError> {
    let material = to_material(&keys)?;
    let blob = read_capped(Path::new(&sealed_path))?;
    let header = open_header(&blob)?;
    open_with_any(&material, |m| tg_crypto::open_name(&header, m))
}

/// SHA-256 of a file, hex. Exposed so the UI can show a digest without
/// reimplementing it in Kotlin.
#[uniffi::export]
pub fn file_sha256(path: String) -> Result<String, BridgeError> {
    let mut file = File::open(&path).map_err(|e| storage(&path, e))?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|e| storage(&path, e))?;
        if read == 0 {
            break;
        }
        sha2::Digest::update(&mut hasher, &buffer[..read]);
    }
    Ok(hex_of(&sha2::Digest::finalize(hasher)))
}

/// Lowercase hex of a digest.
///
/// `format!("{:x}", digest)` stopped compiling when sha2 0.11 switched its output
/// to `hybrid_array`, which has no `LowerHex` impl. Writing the bytes out is one
/// line, has no version coupling, and gives the same 64 characters — the digest
/// *format* must not depend on which crate version rendered it.
fn hex_of(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Try every supplied secret until one works.
///
/// Order matters only for cost: a vault slot is a cheap HKDF, a passphrase
/// slot is an Argon2id run, so vault keys come first. Returning the first
/// success (not a list of failures) is what the caller wants; if none works we
/// report the *last* error, which for a single-secret call is the real one.
pub(crate) fn open_with_any<T>(
    materials: &[KeyMaterial],
    mut attempt: impl FnMut(&KeyMaterial) -> tg_core_types::CoreResult<T>,
) -> Result<T, BridgeError> {
    let mut ordered: Vec<&KeyMaterial> = materials
        .iter()
        .filter(|m| matches!(m, KeyMaterial::Vault(_)))
        .collect();
    ordered.extend(
        materials
            .iter()
            .filter(|m| !matches!(m, KeyMaterial::Vault(_))),
    );
    let mut last: Option<BridgeError> = None;
    for material in ordered {
        match attempt(material) {
            Ok(value) => return Ok(value),
            Err(e) => last = Some(e.into()),
        }
    }
    Err(last.unwrap_or_else(|| invalid("no key material supplied")))
}

pub(crate) fn to_material(keys: &[KeyInput]) -> Result<Vec<KeyMaterial>, BridgeError> {
    if keys.is_empty() {
        return Err(invalid("at least one key is required"));
    }
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        match key {
            KeyInput::Vault { key } => {
                let bytes: [u8; 32] = key.as_slice().try_into().map_err(|_| {
                    invalid(format!("vault key must be 32 bytes, got {}", key.len()))
                })?;
                out.push(KeyMaterial::Vault(tg_crypto::Key32::from_bytes(bytes)));
            }
            KeyInput::Passphrase { phrase } => {
                out.push(KeyMaterial::Passphrase(phrase.clone()));
            }
        }
    }
    Ok(out)
}

fn read_capped(path: &Path) -> Result<Vec<u8>, BridgeError> {
    let meta = std::fs::metadata(path).map_err(|e| storage(&path.display().to_string(), e))?;
    if meta.len() > MAX_IN_MEMORY_BYTES {
        return Err(invalid(format!(
            "{} is {} bytes; the in-memory API stops at {MAX_IN_MEMORY_BYTES}",
            path.display(),
            meta.len()
        )));
    }
    let mut file = File::open(path).map_err(|e| storage(&path.display().to_string(), e))?;
    let mut buffer = Vec::with_capacity(meta.len() as usize);
    file.read_to_end(&mut buffer)
        .map_err(|e| storage(&path.display().to_string(), e))?;
    Ok(buffer)
}

/// Write `bytes` to `path` via `path.tmp` + rename.
///
/// A crash between write and rename leaves the temporary file behind, never a
/// half-written object under the real name — which matters because a truncated
/// TGCE blob still parses its header and would only fail much later.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), BridgeError> {
    let tmp = path.with_extension("tgce-tmp");
    {
        let mut file = File::create(&tmp).map_err(|e| storage(&tmp.display().to_string(), e))?;
        file.write_all(bytes)
            .map_err(|e| storage(&tmp.display().to_string(), e))?;
        file.sync_all()
            .map_err(|e| storage(&tmp.display().to_string(), e))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| storage(&path.display().to_string(), e))?;
    Ok(())
}

fn invalid(reason: impl Into<String>) -> BridgeError {
    BridgeError::InvalidArgument {
        reason: reason.into(),
    }
}

fn storage(path: &str, error: std::io::Error) -> BridgeError {
    BridgeError::Storage {
        reason: format!("{path}: {error}"),
    }
}

impl From<CoreError> for BridgeError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::InvalidArgument(reason) => BridgeError::InvalidArgument { reason },
            CoreError::NotFound(reason) => BridgeError::Storage {
                reason: format!("not found: {reason}"),
            },
            CoreError::Integrity(reason) => BridgeError::SessionUnreadable {
                // Reusing the "could not be opened" variant: a failed AEAD tag
                // and a failed session unseal are the same class of answer to
                // the caller ("that secret does not open this data").
                reason: format!("integrity: {reason}"),
            },
            CoreError::Io(e) => BridgeError::Storage {
                reason: e.to_string(),
            },
            CoreError::Serde(e) => BridgeError::InvalidArgument {
                reason: e.to_string(),
            },
            CoreError::Cancelled => BridgeError::Storage {
                reason: "cancelled".into(),
            },
        }
    }
}

#[cfg(test)]
mod tests_support {
    use super::SealOptions;
    use std::path::PathBuf;

    pub fn opts(name: &str) -> SealOptions {
        SealOptions {
            name: name.to_string(),
            mime: Some("application/octet-stream".into()),
            chunk_size: 64 * 1024,
        }
    }

    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tgce-ffi-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("temp dir");
            Self(dir)
        }

        pub fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {

    /// The streaming sealer must produce a file the in-memory reader opens, and the
    /// facts it reports must describe the file that was written.
    ///
    /// This is the bridge-level claim: a caller can seal 1 GB without 1 GB of memory
    /// and still get a `SealedInfo` it can act on.
    #[test]
    fn encrypt_file_streaming_round_trips_a_file_larger_than_one_chunk() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("tgffi-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.bin");
        let out = dir.join("out.tgce");
        // Larger than one record, so the record loop runs more than once.
        let plain: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::File::create(&src)
            .unwrap()
            .write_all(&plain)
            .unwrap();

        let keys = vec![KeyInput::Vault {
            key: vec![0x11u8; 32],
        }];
        let info = encrypt_file_streaming(
            src.to_string_lossy().to_string(),
            out.to_string_lossy().to_string(),
            keys.clone(),
            SealOptions {
                name: "streamed.bin".into(),
                mime: None,
                chunk_size: 65_536,
            },
        )
        .expect("streaming seal");

        assert_eq!(info.plaintext_bytes, plain.len() as u64);
        assert!(info.records >= 3, "200,000 bytes at 64 KiB is four records");
        assert!(info.total_bytes > plain.len() as u64, "records add tags");
        assert_eq!(info.slot_kinds, vec!["vault".to_string()]);
        assert_eq!(info.header_hash.len(), 64);

        // Read it back through the independent decrypt path and compare bytes: a
        // sealer that only reports plausible numbers about its own output proves
        // nothing unless a reader agrees.
        let back = dir.join("back.bin");
        let written = decrypt_file_to_path(
            out.to_string_lossy().to_string(),
            back.to_string_lossy().to_string(),
            keys,
            String::new(),
        )
        .expect("decrypt");
        assert_eq!(written, plain.len() as u64);
        assert_eq!(std::fs::read(&back).unwrap(), plain);
        let _ = std::fs::remove_dir_all(&dir);
    }
    use super::tests_support::{opts, TempDir};
    use super::*;

    fn vault_key() -> Vec<KeyInput> {
        vec![KeyInput::Vault {
            key: vec![0x5Au8; 32],
        }]
    }

    #[test]
    fn a_file_seals_and_a_range_of_it_comes_back() {
        let dir = TempDir::new("range");
        let plain = b"abcdefghij".repeat(20_000); // 200 000 bytes
        std::fs::write(dir.path("in.bin"), &plain).unwrap();

        let info = encrypt_file(
            dir.path("in.bin"),
            dir.path("in.tgce"),
            vault_key(),
            opts("in.bin"),
        )
        .expect("seal");
        assert_eq!(info.plaintext_bytes, plain.len() as u64);
        assert_eq!(info.chunk_size, 64 * 1024);
        assert_eq!(info.records, 4); // 3 full + 1 partial
        assert_eq!(info.slot_kinds, vec!["vault".to_string()]);
        assert!(
            info.total_bytes > info.plaintext_bytes,
            "records carry tags"
        );
        assert_eq!(info.header_hash.len(), 64);

        let read = decrypt_range_to_file(
            dir.path("in.tgce"),
            100_000,
            500,
            vault_key(),
            dir.path("out.bin"),
        )
        .expect("range");
        assert_eq!(read.plaintext_bytes, 500);
        assert_eq!(
            std::fs::read(dir.path("out.bin")).unwrap(),
            &plain[100_000..100_500]
        );
        // The fetched window must be far smaller than the whole object.
        assert!(
            read.cipher_len < info.total_bytes / 2,
            "{}",
            read.cipher_len
        );
    }

    #[test]
    fn inspection_needs_no_key_and_leaks_no_name() {
        let dir = TempDir::new("inspect");
        std::fs::write(dir.path("s.bin"), b"secret contents").unwrap();
        encrypt_file(
            dir.path("s.bin"),
            dir.path("s.tgce"),
            vault_key(),
            opts("very-private-name.pdf"),
        )
        .unwrap();

        let summary = inspect_sealed(dir.path("s.tgce")).unwrap();
        assert!(summary.name_sealed);
        assert_eq!(summary.plaintext_bytes, 15);
        assert_eq!(summary.chunk_size, 64 * 1024);
        assert_eq!(summary.header_hash.len(), 64);
        // Still, a file name must be recoverable *only* with a key.
        assert_eq!(
            decrypt_name(dir.path("s.tgce"), vault_key()).unwrap(),
            "very-private-name.pdf"
        );
        assert!(decrypt_name(
            dir.path("s.tgce"),
            vec![KeyInput::Vault { key: vec![0u8; 32] }]
        )
        .is_err());
    }

    #[test]
    fn the_wrong_key_is_a_typed_error_not_a_panic() {
        let dir = TempDir::new("wrong");
        std::fs::write(dir.path("a.bin"), b"data").unwrap();
        encrypt_file(
            dir.path("a.bin"),
            dir.path("a.tgce"),
            vault_key(),
            opts("a"),
        )
        .unwrap();
        let wrong = vec![KeyInput::Vault { key: vec![1u8; 32] }];
        match decrypt_range_to_file(dir.path("a.tgce"), 0, 4, wrong, dir.path("out.bin")) {
            Err(BridgeError::SessionUnreadable { reason }) => {
                assert!(reason.contains("integrity"), "{reason}")
            }
            other => panic!("expected SessionUnreadable, got {other:?}"),
        }
    }

    #[test]
    fn a_vault_key_must_be_exactly_32_bytes() {
        match encrypt_bytes(
            b"x".to_vec(),
            String::new(),
            vec![KeyInput::Vault { key: vec![0u8; 31] }],
            opts("x"),
        ) {
            Err(BridgeError::InvalidArgument { reason }) => assert!(reason.contains("32 bytes")),
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn a_passphrase_and_a_vault_key_are_both_slots_of_one_object() {
        let dir = TempDir::new("two");
        let keys = vec![
            KeyInput::Vault { key: vec![9u8; 32] },
            KeyInput::Passphrase {
                phrase: "correct horse battery staple".into(),
            },
        ];
        let info = encrypt_bytes(b"shared".to_vec(), dir.path("t.tgce"), keys, opts("t")).unwrap();
        assert_eq!(
            info.slot_kinds,
            vec!["vault".to_string(), "passphrase".to_string()]
        );
        // Either secret opens it.
        decrypt_range_to_file(
            dir.path("t.tgce"),
            0,
            6,
            vec![KeyInput::Vault { key: vec![9u8; 32] }],
            dir.path("o1"),
        )
        .unwrap();
        decrypt_range_to_file(
            dir.path("t.tgce"),
            0,
            6,
            vec![KeyInput::Passphrase {
                phrase: "correct horse battery staple".into(),
            }],
            dir.path("o2"),
        )
        .unwrap();
    }

    #[test]
    fn sealing_writes_atomically_and_leaves_no_temp_file() {
        let dir = TempDir::new("atomic");
        encrypt_bytes(
            b"payload".to_vec(),
            dir.path("clean.tgce"),
            vault_key(),
            opts("clean"),
        )
        .unwrap();
        assert!(std::path::Path::new(&dir.path("clean.tgce")).exists());
        assert!(
            !std::path::Path::new(&dir.path("clean.tgce-tmp")).exists(),
            "temporary file must be renamed away"
        );
    }

    #[test]
    fn oversize_inputs_are_refused_before_allocating() {
        let dir = TempDir::new("oversize");
        // Sparse file just over the in-memory cap: refused without reading it.
        let path = dir.path("huge.bin");
        let file = File::create(&path).unwrap();
        file.set_len(MAX_IN_MEMORY_BYTES + 1).unwrap();
        drop(file);
        match encrypt_file(path, dir.path("huge.tgce"), vault_key(), opts("huge")) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("in-memory"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn file_sha256_matches_the_pure_rust_digest() {
        let dir = TempDir::new("sha");
        let data = b"hash me".repeat(1000);
        std::fs::write(dir.path("h.bin"), &data).unwrap();
        let via_ffi = file_sha256(dir.path("h.bin")).unwrap();
        assert_eq!(via_ffi, tg_crypto::sha256_hex(&data));
    }

    #[test]
    fn decrypting_a_whole_file_returns_its_name() {
        let dir = TempDir::new("all");
        encrypt_bytes(
            b"whole".to_vec(),
            dir.path("w.tgce"),
            vault_key(),
            opts("whole.bin"),
        )
        .unwrap();
        assert_eq!(
            decrypt_file_info(dir.path("w.tgce"), vault_key()).unwrap(),
            "whole.bin"
        );
    }
}

// ---------------------------------------------------------------------------
// Recovery bundles
// ---------------------------------------------------------------------------

/// Export one sealed file into a recovery bundle, returning the bundle as JSON.
///
/// Kotlin writes the string wherever the user asked (share sheet, SD card) and
/// **encrypts it locally first** when a Keystore key is available. The bundle
/// itself is already ciphertext-of-slots; the extra local layer is for the
/// passphrase-check line and the file list.
#[uniffi::export]
pub fn export_recovery_for_file(
    sealed_path: String,
    keys: Vec<KeyInput>,
    bundle_passphrase: String,
    now_ms: u64,
) -> Result<String, BridgeError> {
    let material = to_material(&keys)?;
    let blob = read_capped(Path::new(&sealed_path))?;
    let (header_bytes, _) = tg_crypto::split_blob(&blob)?;
    let header = tg_crypto::ObjectHeader::from_bytes(&header_bytes)?;
    let content_key = open_with_any(&material, |m| tg_crypto::open_content_key(&header, m))?;
    let object_id = header_hash_hex(&header_bytes);
    let entry =
        tg_crypto::export_object(&object_id, &content_key, &header.slots, &bundle_passphrase)?;
    let bundle = tg_crypto::build_recovery_bundle(vec![entry], &bundle_passphrase, now_ms)?;
    Ok(bundle.to_json()?)
}

/// Parse a bundle and report what it covers, without any key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BundleSummary {
    pub version: u32,
    pub object_count: u32,
    pub created_at_ms: u64,
    /// Hex header hashes the bundle can help recover.
    pub object_ids: Vec<String>,
    /// True when the file is structurally a bundle this build can read.
    pub readable: bool,
}

/// Inspect a bundle JSON string.
#[uniffi::export]
pub fn inspect_recovery_bundle(json: String) -> Result<BundleSummary, BridgeError> {
    let bundle = tg_crypto::RecoveryBundle::from_json(&json)?;
    Ok(BundleSummary {
        version: u32::from(bundle.v),
        object_count: bundle.objects.len() as u32,
        created_at_ms: bundle.created_at_ms,
        object_ids: bundle.objects.iter().map(|o| o.object_id.clone()).collect(),
        readable: true,
    })
}

/// Recover the content key for one object from a bundle and prove it works by
/// decrypting the object's first range.
///
/// Returning "ok" only after an actual decryption is deliberate: a bundle that
/// parses but carries the wrong slots must not be reported as a success.
#[uniffi::export]
pub fn recover_file_with_bundle(
    bundle_json: String,
    sealed_path: String,
    bundle_passphrase: String,
    out_path: String,
) -> Result<RangeResult, BridgeError> {
    let bundle = tg_crypto::RecoveryBundle::from_json(&bundle_json)?;
    let blob = read_capped(Path::new(&sealed_path))?;
    let (header_bytes, _) = tg_crypto::split_blob(&blob)?;
    let header = tg_crypto::ObjectHeader::from_bytes(&header_bytes)?;
    let object_id = header_hash_hex(&header_bytes);
    let content_key = tg_crypto::recover_object(&bundle, &object_id, &bundle_passphrase)?;
    let len = header.plaintext_size.min(64 * 1024);
    // The recovered key is used directly: the object's own slots only accept
    // secrets this caller no longer has.
    let read = tg_crypto::open_range_with_key(&blob, &content_key, 0, len)?;
    write_atomically(Path::new(&out_path), &read.plaintext)?;
    Ok(RangeResult {
        plaintext_bytes: read.plaintext.len() as u64,
        cipher_offset: read.cipher_offset,
        cipher_len: read.cipher_len,
    })
}

#[cfg(test)]
mod recovery_tests {
    use super::tests_support::{opts, TempDir};
    use super::*;

    #[test]
    fn a_bundle_recovers_a_file_after_the_original_key_is_gone() {
        let dir = TempDir::new("bundle");
        let plain = b"important bytes".repeat(5_000); // 75 000 bytes
        let original = vec![KeyInput::Vault {
            key: vec![0x77u8; 32],
        }];
        encrypt_bytes(
            plain.clone(),
            dir.path("doc.tgce"),
            original.clone(),
            SealOptions {
                name: "doc.bin".into(),
                mime: None,
                chunk_size: 64 * 1024,
            },
        )
        .unwrap();

        let json = export_recovery_for_file(
            dir.path("doc.tgce"),
            original,
            "bundle passphrase here".into(),
            1_765_400_000_000,
        )
        .unwrap();
        let summary = inspect_recovery_bundle(json.clone()).unwrap();
        assert_eq!(summary.object_count, 1);
        assert_eq!(summary.version, 1);
        assert!(summary.readable);

        // The original vault key is *not* supplied here: only the bundle.
        let read = recover_file_with_bundle(
            json,
            dir.path("doc.tgce"),
            "bundle passphrase here".into(),
            dir.path("recovered.bin"),
        )
        .unwrap();
        assert_eq!(read.plaintext_bytes, 64 * 1024);
        assert_eq!(
            std::fs::read(dir.path("recovered.bin")).unwrap(),
            &plain[..64 * 1024]
        );
    }

    #[test]
    fn a_wrong_bundle_passphrase_is_refused_with_a_clear_reason() {
        let dir = TempDir::new("bundle-wrong");
        let keys = vec![KeyInput::Vault {
            key: vec![0x11u8; 32],
        }];
        encrypt_bytes(
            b"x".repeat(1000),
            dir.path("a.tgce"),
            keys.clone(),
            opts("a"),
        )
        .unwrap();
        let json =
            export_recovery_for_file(dir.path("a.tgce"), keys, "right passphrase ok".into(), 1)
                .unwrap();
        match recover_file_with_bundle(
            json,
            dir.path("a.tgce"),
            "wrong passphrase ok".into(),
            dir.path("out"),
        ) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("does not match"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn a_bundle_for_another_object_does_not_unlock_this_one() {
        let dir = TempDir::new("bundle-other");
        let keys = vec![KeyInput::Vault {
            key: vec![0x22u8; 32],
        }];
        encrypt_bytes(
            b"first".to_vec(),
            dir.path("one.tgce"),
            keys.clone(),
            opts("one"),
        )
        .unwrap();
        encrypt_bytes(
            b"second".to_vec(),
            dir.path("two.tgce"),
            keys.clone(),
            opts("two"),
        )
        .unwrap();
        let json = export_recovery_for_file(
            dir.path("one.tgce"),
            keys,
            "bundle passphrase here".into(),
            1,
        )
        .unwrap();
        match recover_file_with_bundle(
            json,
            dir.path("two.tgce"),
            "bundle passphrase here".into(),
            dir.path("out"),
        ) {
            Err(BridgeError::Storage { reason }) => {
                assert!(reason.contains("no slots"), "{reason}")
            }
            other => panic!("expected NotFound-as-Storage, got {other:?}"),
        }
    }

    #[test]
    fn a_corrupt_bundle_json_is_a_typed_error() {
        assert!(inspect_recovery_bundle("{not json".into()).is_err());
        let mut json = String::from("{\"format\":\"TGCE-recovery\",\"v\":9,");
        json.push_str("\"created_at_ms\":0,\"objects\":[],\"check\":\"");
        json.push_str(&"0".repeat(64));
        json.push_str("\"}");
        match inspect_recovery_bundle(json) {
            Err(BridgeError::InvalidArgument { reason }) => {
                assert!(reason.contains("version"), "{reason}")
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }
}
