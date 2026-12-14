//! TGCE: our own chunked, **randomly accessible** AEAD container.
//!
//! Design goals (docs/ENCRYPTION_SPEC.md): confidentiality of content and
//! optional metadata, seekable decryption for Range streaming, several key
//! slots, and *fail closed* everywhere.
//!
//! ```text
//! header = { format:"TGCE", v:1, chunk_size, nonce_prefix[16], tag_len,
//!            plaintext_size, plaintext_sha256, flags, slots[1..8] }
//! blob   = header_json_len u32 (LE) | header_json | record_0 | ... | record_n-1
//! record = ciphertext || tag(16)
//! nonce  = nonce_prefix(16) || chunk_index(8 BE)
//! AAD    = "tgce|v1|" || header_hash(32) || "|chunk|" || index(8 BE)
//! ```
//!
//! Why the layout looks like this:
//! * **Chunk index in the nonce.** Each record is sealed exactly once with its
//!   own index, so reordering ciphertext between two objects cannot work: the
//!   AAD and the nonce both change.
//! * **Header hash in the AAD.** The header is authenticated *by every record*,
//!   so tampering with `chunk_size`, the slot list or `plaintext_size` breaks
//!   decryption instead of desynchronising it silently.
//! * **Name/MIME encrypted but length-preserving.** `name_ct` is *streamed*
//!   XOR with a keystream derived from a per-object name key, so the header
//!   length does not leak how long the name is (a length leak is a real
//!   fingerprinting channel).
//! * **Tombstones are real AES-256-GCM records we cannot open.** See the
//!   module-level note below.
//!
//! ## Deliberate limitation: forgetting a passphrase is permanent
//!
//! There is no recovery backdoor. `unwrap` fails closed, and the *only* way to
//! get data back is a slot that still has a working key. The UI must say so;
//! `docs/ENCRYPTION_RECOVERY_DRILL.md` is the drill for that promise.
//!
//! ## Compatibility
//!
//! Nothing here reads TDENC2 or any other project's format (licence
//! unverified). This is an independent design, and version 1 refuses to guess
//! at a future version's semantics.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tg_core_types::{CoreError, CoreResult};
use zeroize::Zeroize;

pub mod container;
pub mod decrypt_file;
pub mod kdf;
pub mod object;
pub mod recovery;
pub mod seal_file;
pub mod seek;
pub mod slots;

pub use container::{
    decrypt_record, encrypt_record, header_hash, header_hash_hex, iter_record_offsets,
    record_count, AadMode, RecordLayout,
};
pub use kdf::{
    derive_content_key, name_keystream, ARGON2_M_COST_KIB, ARGON2_P_COST, ARGON2_T_COST,
    MIN_PASSPHRASE_LEN,
};
pub use object::{
    open_all, open_content_key, open_header, open_name, open_range, open_range_with_key, seal,
    split_blob, DecryptCursor, RangeRead, SealRequest, SealedObject,
};
pub use recovery::{
    build as build_recovery_bundle, export_object, recover as recover_object, RecoveryBundle,
    BUNDLE_FORMAT, BUNDLE_VERSION,
};
pub use seek::{decrypt_range, decrypt_range_with_header, read_header, OpenedHeader};
pub use slots::{
    unwrap_content_key, wrap_content_key, KeyMaterial, SlotKind, WrappedSlot, WRAPPED_SLOT_LEN,
};

/// Magic string at the start of the serialised header.
pub const FORMAT_MAGIC: &str = "TGCE";
/// Container version. A reader refuses anything else (fail closed).
pub const FORMAT_VERSION: u8 = 1;
/// Smallest accepted plaintext chunk (64 KiB per spec).
pub const MIN_CHUNK_SIZE: u32 = 64 * 1024;
/// Largest accepted plaintext chunk (16 MiB per spec).
pub const MAX_CHUNK_SIZE: u32 = 16 * 1024 * 1024;
/// Default plaintext chunk.
pub const DEFAULT_CHUNK_SIZE: u32 = 1024 * 1024;
/// Poly1305 tag length for XChaCha20-Poly1305.
pub const TAG_LEN: usize = 16;
/// Nonce prefix length; the remaining 8 bytes are the chunk index.
pub const NONCE_PREFIX_LEN: usize = 16;
/// Upper bound on the serialised header, so a hostile file cannot make us
/// allocate gigabytes before we authenticate anything.
pub const MAX_HEADER_BYTES: usize = 64 * 1024;
/// 1–8 slots per spec.
pub const MAX_SLOTS: usize = 8;

/// A 32-byte symmetric key. `Debug` never prints bytes; drop zeroizes.
pub struct Key32([u8; 32]);

impl Key32 {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).expect("OS CSPRNG failed");
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Clone for Key32 {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

impl Drop for Key32 {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Key32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key32(<redacted>)")
    }
}

/// Optional protection of the file name in the header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "prot", rename_all = "snake_case")]
pub enum NameProtection {
    /// Name stored as plaintext (not recommended, but legal).
    Plain { name: String },
    /// Name XOR-ed with a keystream; `cipher_len == name.len()` by construction.
    Sealed {
        /// Base64 of the ciphertext bytes.
        cipher_b64: String,
    },
}

/// The authenticated header of a TGCE object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectHeader {
    pub format: String,
    pub v: u8,
    pub chunk_size: u32,
    pub nonce_prefix_b64: String,
    pub tag_len: u8,
    pub plaintext_size: u64,
    /// Lowercase hex SHA-256 of the whole plaintext. Verified on full reads.
    pub plaintext_sha256: String,
    pub name: NameProtection,
    pub mime: Option<String>,
    pub slots: Vec<WrappedSlot>,
}

impl ObjectHeader {
    /// Header bytes as stored (compact JSON). Field order is fixed by serde.
    pub fn to_bytes(&self) -> CoreResult<Vec<u8>> {
        let bytes = serde_json::to_vec(self)
            .map_err(|e| CoreError::InvalidArgument(format!("header serialise: {e}")))?;
        if bytes.len() > MAX_HEADER_BYTES {
            return Err(CoreError::InvalidArgument(format!(
                "header is {} bytes (max {MAX_HEADER_BYTES})",
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> CoreResult<Self> {
        if bytes.len() > MAX_HEADER_BYTES {
            return Err(CoreError::InvalidArgument("header too large".into()));
        }
        let header: Self = serde_json::from_slice(bytes)
            .map_err(|e| CoreError::InvalidArgument(format!("header parse: {e}")))?;
        header.validate()?;
        Ok(header)
    }

    /// Structural checks that do **not** need a key.
    ///
    /// Every bound here is also a defence: an absurd `chunk_size` would make
    /// the range maths overflow, and a slot list outside 1..=8 means the file
    /// was not written by us.
    pub fn validate(&self) -> CoreResult<()> {
        if self.format != FORMAT_MAGIC {
            return Err(CoreError::InvalidArgument(format!(
                "not a TGCE object (magic {:?})",
                self.format
            )));
        }
        if self.v != FORMAT_VERSION {
            return Err(CoreError::InvalidArgument(format!(
                "unsupported TGCE version {} (this build reads {})",
                self.v, FORMAT_VERSION
            )));
        }
        if self.chunk_size < MIN_CHUNK_SIZE || self.chunk_size > MAX_CHUNK_SIZE {
            return Err(CoreError::InvalidArgument(
                "header chunk_size out of range".into(),
            ));
        }
        if u32::from(self.tag_len) as usize != TAG_LEN {
            return Err(CoreError::InvalidArgument(
                "header tag_len is not 16; refusing to guess".into(),
            ));
        }
        let prefix = base64_decode(&self.nonce_prefix_b64)?;
        if prefix.len() != NONCE_PREFIX_LEN {
            return Err(CoreError::InvalidArgument(
                "nonce_prefix must be 16 bytes".into(),
            ));
        }
        if self.slots.is_empty() || self.slots.len() > MAX_SLOTS {
            return Err(CoreError::InvalidArgument(format!(
                "slot count {} outside 1..={MAX_SLOTS}",
                self.slots.len()
            )));
        }
        if self.plaintext_sha256.len() != 64
            || !self.plaintext_sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(CoreError::InvalidArgument(
                "plaintext_sha256 must be 64 hex characters".into(),
            ));
        }
        Ok(())
    }

    /// The `EnvelopeSizing` this header describes.
    pub fn sizing(&self) -> CoreResult<tg_chunk::range::EnvelopeSizing> {
        tg_chunk::range::EnvelopeSizing::new(u64::from(self.chunk_size), TAG_LEN as u64)
    }
}

/// Nonce prefix bytes from the header.
pub fn nonce_prefix(header: &ObjectHeader) -> CoreResult<[u8; NONCE_PREFIX_LEN]> {
    let bytes = base64_decode(&header.nonce_prefix_b64)?;
    let mut out = [0u8; NONCE_PREFIX_LEN];
    if bytes.len() != NONCE_PREFIX_LEN {
        return Err(CoreError::InvalidArgument("bad nonce prefix".into()));
    }
    out.copy_from_slice(&bytes);
    Ok(out)
}

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn base64_decode(text: &str) -> CoreResult<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| CoreError::InvalidArgument(format!("base64: {e}")))
}

/// SHA-256 of a byte slice, lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
