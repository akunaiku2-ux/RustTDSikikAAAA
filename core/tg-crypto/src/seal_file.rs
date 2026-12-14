//! Streaming seal: turn a plaintext file into a `.tgce` file **without loading it
//! into memory**.
//!
//! ## Why two passes and not one
//!
//! The container header carries `plaintext_size` and `plaintext_sha256`, and both are
//! inside the header bytes whose hash every record's AAD is bound to. So the header
//! cannot be written until the digest is known, and the first record cannot be written
//! until the header exists. There is no order in which one forward pass works.
//!
//! ```text
//! pass 1: read the file, hash it                    (one buffer, never the file)
//! pass 2: write header, then read → encrypt → write  (one chunk at a time)
//! ```
//!
//! The file is read twice. That is the honest cost of a header that commits to the
//! whole plaintext, and the property it buys — a sealed file cannot be truncated or
//! spliced without the digest disagreeing — is the one the drive depends on.
//!
//! ## What it does not do
//!
//! It does not decide who may open the file. The caller supplies the slots, exactly as
//! it would for [`crate::object::seal`], along with the content key so it can unwrap
//! them afterwards. This module owns file handling and the record loop.
//!
//! Output goes to `<out>.part` and is renamed only after the last record is flushed, so
//! a crash never leaves a sealed file that looks complete and decrypts to half a file.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::container::{encrypt_record, header_hash, AadMode};
use crate::kdf::xor_keystream;
use crate::slots::WrappedSlot;
use crate::{
    base64_encode, CoreError, CoreResult, Key32, NameProtection, ObjectHeader, DEFAULT_CHUNK_SIZE,
    FORMAT_MAGIC, FORMAT_VERSION, NONCE_PREFIX_LEN,
};

/// How many plaintext bytes are read at a time while hashing.
///
/// One megabyte: large enough that syscall overhead disappears, small enough to be
/// irrelevant next to the file being sealed.
pub const SEAL_READ_BYTES: usize = 1024 * 1024;

/// One sequential pass: `(size, hex digest)` of `path`.
///
/// The size comes from the same read that produces the digest, not from a separate
/// `stat`: a file that changes between the two would otherwise yield a header whose
/// size and digest describe different files.
pub fn hash_file(path: &Path) -> CoreResult<(u64, String)> {
    let mut file = File::open(path)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; SEAL_READ_BYTES];
    let mut total = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| CoreError::InvalidArgument(format!("cannot read source: {e}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total += read as u64;
    }
    // `hasher.finalize()` yields the raw 32-byte digest. It must be rendered as hex
    // directly: passing it through `sha256_hex` would hash the digest a second time and
    // produce a header whose plaintext_sha256 describes nothing a reader can check.
    let digest_bytes = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest_bytes {
        hex.push_str(&format!("{byte:02x}"));
    }
    Ok((total, hex))
}

/// Everything needed to seal, minus the bytes.
pub struct SealPlan {
    pub header: ObjectHeader,
    pub content_key: Key32,
    pub nonce_prefix: [u8; NONCE_PREFIX_LEN],
}

/// Build the header for a file already measured by [`hash_file`].
///
/// The content key is generated here and returned so the caller can wrap it in slots;
/// generating it inside and dropping it — the obvious shape — would produce a header
/// nobody can open.
pub fn plan_file_seal(
    name: &str,
    mime: Option<&str>,
    chunk_size: Option<u32>,
    plaintext_size: u64,
    plaintext_sha256: &str,
    key_material: &[crate::slots::KeyMaterial],
) -> CoreResult<SealPlan> {
    if key_material.is_empty() {
        return Err(CoreError::InvalidArgument(
            "at least one key slot is required".into(),
        ));
    }
    let chunk_size = chunk_size.unwrap_or(DEFAULT_CHUNK_SIZE);
    crate::object::validate_chunk_size(chunk_size)?;

    let content_key = Key32::generate();
    let slots: Vec<WrappedSlot> = key_material
        .iter()
        .map(|m| crate::slots::wrap_content_key(&content_key, m))
        .collect::<CoreResult<Vec<_>>>()?;

    // A fresh prefix per object: reusing one would repeat keystream across files
    // sealed with the same content key, which is the one mistake this container's
    // design makes impossible on purpose.
    let mut prefix = [0u8; NONCE_PREFIX_LEN];
    getrandom::fill(&mut prefix).expect("OS CSPRNG failed");
    let name_ct = xor_keystream(&content_key, &prefix, name.as_bytes())?;
    let header = ObjectHeader {
        format: FORMAT_MAGIC.to_string(),
        v: FORMAT_VERSION,
        chunk_size,
        nonce_prefix_b64: base64_encode(&prefix),
        tag_len: crate::TAG_LEN as u8,
        plaintext_size,
        plaintext_sha256: plaintext_sha256.to_string(),
        name: NameProtection::Sealed {
            cipher_b64: base64_encode(&name_ct),
        },
        mime: mime.map(str::to_string),
        slots,
    };
    header.validate()?;
    Ok(SealPlan {
        header,
        content_key,
        nonce_prefix: prefix,
    })
}

/// Write `source` sealed to `out_path`, following `plan`. Returns bytes written.
pub fn seal_file_with_plan(source: &Path, out_path: &Path, plan: &SealPlan) -> CoreResult<u64> {
    let header_bytes = plan.header.to_bytes()?;
    let hash = header_hash(&header_bytes);
    let chunk = plan.header.chunk_size as usize;

    let mut input = File::open(source)
        .map_err(|e| CoreError::InvalidArgument(format!("cannot open source: {e}")))?;
    let temp = temp_path_for(out_path);
    let mut out = BufWriter::new(
        File::create(&temp)
            .map_err(|e| CoreError::InvalidArgument(format!("cannot create output: {e}")))?,
    );

    let result = (|| -> CoreResult<u64> {
        out.write_all(&(header_bytes.len() as u32).to_le_bytes())
            .map_err(io_err)?;
        out.write_all(&header_bytes).map_err(io_err)?;

        let mut buffer = vec![0u8; chunk];
        let mut index = 0u64;
        let mut total = 0u64;
        loop {
            // Top up rather than trusting one read: `read` may return fewer bytes than
            // asked on a regular file, and a silently short record would corrupt the
            // seal while every later record stayed self-consistent.
            let mut filled = 0usize;
            while filled < chunk {
                let read = input.read(&mut buffer[filled..]).map_err(io_err)?;
                if read == 0 {
                    break;
                }
                filled += read;
            }
            if filled == 0 {
                break;
            }
            let record = encrypt_record(
                &plan.content_key,
                &plan.nonce_prefix,
                AadMode::HeaderBound,
                &hash,
                index,
                &buffer[..filled],
            )?;
            out.write_all(&record).map_err(io_err)?;
            total += filled as u64;
            index += 1;
            if filled < chunk {
                break;
            }
        }

        if total != plan.header.plaintext_size {
            return Err(CoreError::InvalidArgument(format!(
                "the source ended after {total} bytes but the header says {}",
                plan.header.plaintext_size
            )));
        }
        out.flush().map_err(io_err)?;
        Ok(total)
    })();

    // A partial output must never be left where a reader could find it.
    match result {
        Ok(total) => {
            drop(out);
            std::fs::rename(&temp, out_path).map_err(|e| {
                CoreError::InvalidArgument(format!("cannot finish sealed output: {e}"))
            })?;
            Ok(total)
        }
        Err(e) => {
            drop(out);
            let _ = std::fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Hash a file, plan, then seal it. The whole streaming path in one call.
pub fn seal_file(
    source: &Path,
    out_path: &Path,
    name: &str,
    mime: Option<&str>,
    chunk_size: Option<u32>,
    key_material: &[crate::slots::KeyMaterial],
) -> CoreResult<(u64, SealPlan)> {
    let (size, digest) = hash_file(source)?;
    let plan = plan_file_seal(name, mime, chunk_size, size, &digest, key_material)?;
    seal_file_with_plan(source, out_path, &plan)?;
    Ok((size, plan))
}

fn io_err(e: std::io::Error) -> CoreError {
    CoreError::InvalidArgument(format!("sealed write failed: {e}"))
}

fn temp_path_for(out_path: &Path) -> PathBuf {
    let mut name = out_path.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object::{open_header, open_range, split_blob};
    use crate::slots::KeyMaterial;
    use crate::Key32;

    fn material() -> Vec<KeyMaterial> {
        // A vault key, not a passphrase: a passphrase slot runs Argon2id, which would
        // make each test take a second for no benefit — the slot kind is irrelevant to
        // what these check, which is file handling.
        vec![KeyMaterial::Vault(Key32::from_bytes([0x11u8; 32]))]
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tgseal-{}-{}", std::process::id(), name));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The streaming output must be an ordinary TGCE file.
    ///
    /// This is the whole claim: a file sealed without ever holding the plaintext is
    /// indistinguishable, to every reader that already exists, from one sealed in
    /// memory. If this passes, lifting the 64 MiB limit is a change of call site, not
    /// a change of format.
    #[test]
    fn a_streamed_file_opens_with_the_existing_reader() {
        let dir = temp("opens");
        let src = dir.join("input.bin");
        let out = dir.join("output.tgce");
        // 3.5 chunks: the last record is partial, which is the boundary most likely to
        // be wrong in a loop that reads by chunk.
        let chunk = 65_536u32;
        let plain: Vec<u8> = (0..(chunk as usize * 3 + 1000))
            .map(|i| (i % 251) as u8)
            .collect();
        assert!(
            plain.len() > chunk as usize * 3,
            "three full records and a tail"
        );
        std::fs::write(&src, &plain).unwrap();

        let (size, plan) =
            seal_file(&src, &out, "streamed.bin", None, Some(chunk), &material()).expect("seal");
        assert_eq!(size, plain.len() as u64);
        assert_eq!(plan.header.plaintext_size, plain.len() as u64);
        assert_eq!(plan.header.plaintext_sha256, crate::sha256_hex(&plain));

        let blob = std::fs::read(&out).unwrap();
        let header = open_header(&blob).expect("header");
        assert_eq!(header.plaintext_size, plain.len() as u64);
        let read = open_range(&blob, &material()[0], 0, plain.len() as u64).expect("range");
        assert_eq!(
            read.plaintext, plain,
            "the streamed file must decrypt identically"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A range read in the middle of a streamed file must land on the right bytes.
    ///
    /// Record alignment is where a streaming writer and a random-access reader can
    /// disagree: if the writer's chunking were off by one byte, this would still
    /// decrypt (a whole-file read would too) but a seek would return the wrong window.
    #[test]
    fn a_range_in_the_middle_of_a_streamed_file_is_correct() {
        let dir = temp("range");
        let src = dir.join("input.bin");
        let out = dir.join("output.tgce");
        let chunk = 65_536u32;
        let plain: Vec<u8> = (0..(chunk as usize * 2 + 1234))
            .map(|i| ((i * 7) % 256) as u8)
            .collect();
        std::fs::write(&src, &plain).unwrap();
        seal_file(&src, &out, "r.bin", None, Some(chunk), &material()).expect("seal");

        let blob = std::fs::read(&out).unwrap();
        // Chunk boundaries and record interiors, derived from the chunk size rather
        // than typed: the first version hard-coded offsets for a 1 KiB chunk, which
        // the container rejects outright.
        let c = chunk as u64;
        let end = plain.len() as u64;
        for (offset, len) in [(0u64, 10u64), (c - 1, 4), (c + 500, 2048), (end - 1, 1)] {
            let read = open_range(&blob, &material()[0], offset, len).expect("range");
            assert_eq!(
                read.plaintext,
                &plain[offset as usize..(offset + len) as usize],
                "range {offset}+{len}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A source that shrinks between hashing and sealing must be refused, and must
    /// leave nothing behind — not a short file, not a temporary.
    #[test]
    fn a_source_that_shrank_is_refused_and_leaves_no_output() {
        let dir = temp("shrunk");
        let src = dir.join("input.bin");
        let out = dir.join("output.tgce");
        std::fs::write(&src, vec![3u8; 200_000]).unwrap();
        let (size, digest) = hash_file(&src).unwrap();
        assert_eq!(size, 200_000);

        let plan = plan_file_seal("s.bin", None, Some(65_536), size, &digest, &material()).unwrap();
        // Shrink after the header was planned: the race the check exists for.
        std::fs::write(&src, vec![3u8; 150_000]).unwrap();

        assert!(
            seal_file_with_plan(&src, &out, &plan).is_err(),
            "a short source must not be sealed silently"
        );
        assert!(!out.exists(), "no output may remain when the seal failed");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .count();
        assert_eq!(leftovers, 0, "the temporary file must be cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An empty file is a valid object with zero records, and must round-trip.
    #[test]
    fn an_empty_file_seals_and_opens_as_empty() {
        let dir = temp("empty");
        let src = dir.join("empty.bin");
        let out = dir.join("empty.tgce");
        std::fs::write(&src, b"").unwrap();
        let (size, _plan) = seal_file(&src, &out, "e.bin", None, None, &material()).unwrap();
        assert_eq!(size, 0);
        let blob = std::fs::read(&out).unwrap();
        let (_, records) = split_blob(&blob).expect("split");
        assert!(
            records.is_empty(),
            "zero plaintext bytes means zero records"
        );
        let header = open_header(&blob).expect("header");
        assert_eq!(header.plaintext_size, 0);
        assert_eq!(header.plaintext_sha256, crate::sha256_hex(b""));
        assert_eq!(
            header.plaintext_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "the digest of empty input, checked against the known value"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
