//! Authenticated sealing of small secrets — today, the grammers session
//! snapshot; later, the same primitive for other key material.
//!
//! Frame format (all lengths fixed, so parsing cannot be ambiguous):
//!
//! ```text
//! "TGSS" (4) | version u8 (1) | nonce (24) | XChaCha20-Poly1305 ciphertext+tag
//! ```
//!
//! * AEAD: XChaCha20-Poly1305 (`chacha20poly1305` 0.10, audited by NCC Group).
//! * AAD binds the context. For sessions we pass [`session_aad`]
//!   (`"tg-session:<account-id>"`), so a sealed blob copied into another
//!   account's row fails to open instead of silently impersonating a login.
//! * The nonce is random per sealing operation and stored in the frame; the
//!   key never leaves the process and is zeroized on drop.
//! * Errors never echo key material, plaintext, or ciphertext.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use tg_core_types::{CoreError, CoreResult};
use zeroize::Zeroize;

/// Magic identifying our sealed-frame format.
pub const SEAL_MAGIC: [u8; 4] = *b"TGSS";
/// Current frame version. Any bump invalidates old frames on purpose.
pub const SEAL_VERSION: u8 = 1;
/// Key size for XChaCha20-Poly1305.
pub const KEY_LEN: usize = 32;
/// Nonce size for the extended nonce variant.
pub const NONCE_LEN: usize = 24;
/// Poly1305 tag size.
pub const TAG_LEN: usize = 16;
/// Bytes before the ciphertext: magic + version + nonce.
pub const HEADER_LEN: usize = 4 + 1 + NONCE_LEN;
/// Refuse to seal absurdly large plaintexts (a session snapshot is ~KBs).
pub const MAX_PLAINTEXT_BYTES: usize = 1 << 20;

/// 256-bit symmetric key used to seal session snapshots.
///
/// `Debug` prints only the length, and the bytes are zeroized on drop, so the
/// key cannot leak through a log line or a formatter.
pub struct SealKey([u8; KEY_LEN]);

impl SealKey {
    /// Wrap existing key bytes (e.g. unwrapped from the Android Keystore).
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    /// Generate a fresh random key from the OS CSPRNG.
    pub fn generate() -> Self {
        let mut bytes = [0u8; KEY_LEN];
        getrandom::fill(&mut bytes).expect("OS CSPRNG failed");
        Self(bytes)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new_from_slice(&self.0).expect("key length is a compile-time constant")
    }
}

impl Drop for SealKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SealKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SealKey(<{} bytes>)", KEY_LEN)
    }
}

/// AAD for session snapshots: binds a blob to one account.
pub fn session_aad(account_id: &str) -> Vec<u8> {
    let mut aad = Vec::with_capacity(11 + account_id.len());
    aad.extend_from_slice(b"tg-session:");
    aad.extend_from_slice(account_id.as_bytes());
    aad
}

/// Seal `plaintext` into a self-describing frame.
pub fn seal_frame(key: &SealKey, aad: &[u8], plaintext: &[u8]) -> CoreResult<Vec<u8>> {
    if plaintext.len() > MAX_PLAINTEXT_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "refusing to seal {} bytes (max {MAX_PLAINTEXT_BYTES})",
            plaintext.len()
        )));
    }
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce_bytes).expect("OS CSPRNG failed");

    let ciphertext = key
        .cipher()
        .encrypt(
            XNonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CoreError::Integrity("sealing failed".into()))?;

    let mut frame = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    frame.extend_from_slice(&SEAL_MAGIC);
    frame.push(SEAL_VERSION);
    frame.extend_from_slice(&nonce_bytes);
    frame.extend_from_slice(&ciphertext);
    Ok(frame)
}

/// Open a frame produced by [`seal_frame`]. Returns zeroizing plaintext.
pub fn open_frame(
    key: &SealKey,
    aad: &[u8],
    frame: &[u8],
) -> CoreResult<zeroize::Zeroizing<Vec<u8>>> {
    if frame.len() < HEADER_LEN + TAG_LEN {
        return Err(CoreError::InvalidArgument(
            "sealed frame is too short".into(),
        ));
    }
    if frame[..4] != SEAL_MAGIC {
        return Err(CoreError::InvalidArgument("bad sealed magic".into()));
    }
    let version = frame[4];
    if version != SEAL_VERSION {
        return Err(CoreError::InvalidArgument(format!(
            "unsupported sealed frame version {version}"
        )));
    }
    let nonce = XNonce::from_slice(&frame[5..5 + NONCE_LEN]);
    let plaintext = key
        .cipher()
        .decrypt(
            nonce,
            Payload {
                msg: &frame[HEADER_LEN..],
                aad,
            },
        )
        .map_err(|_| CoreError::Integrity("sealed frame failed authentication".into()))?;
    Ok(zeroize::Zeroizing::new(plaintext))
}

/// Length of a valid frame carrying `plaintext_len` bytes (diagnostics/tests).
pub fn frame_len(plaintext_len: usize) -> usize {
    HEADER_LEN + plaintext_len + TAG_LEN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = SealKey::generate();
        let plaintext = b"hello session";
        let frame = seal_frame(&key, b"aad", plaintext).unwrap();
        assert_eq!(frame.len(), frame_len(plaintext.len()));
        assert_eq!(&frame[..4], b"TGSS");
        let opened = open_frame(&key, b"aad", &frame).unwrap();
        assert_eq!(&opened[..], b"hello session");
    }

    #[test]
    fn frame_contains_no_plaintext() {
        let key = SealKey::generate();
        let secret = b"203.0.113.7:443 access-hash-12345";
        let frame = seal_frame(&key, b"aad", secret).unwrap();
        assert!(
            !frame.windows(9).any(|w| w == b"203.0.113"),
            "plaintext must not appear in the sealed frame"
        );
    }

    #[test]
    fn aad_mismatch_fails_closed() {
        let key = SealKey::generate();
        let frame = seal_frame(&key, &session_aad("account-a"), b"payload").unwrap();
        assert!(open_frame(&key, &session_aad("account-b"), &frame).is_err());
    }

    #[test]
    fn wrong_key_fails_closed() {
        let frame = seal_frame(&SealKey::from_bytes([1u8; KEY_LEN]), b"aad", b"x").unwrap();
        let other = SealKey::from_bytes([2u8; KEY_LEN]);
        assert!(open_frame(&other, b"aad", &frame).is_err());
    }

    #[test]
    fn tampering_any_byte_fails_closed() {
        let key = SealKey::generate();
        let frame = seal_frame(&key, b"aad", b"payload").unwrap();
        for idx in [0usize, 4, 5, HEADER_LEN, frame.len() - 1] {
            let mut bad = frame.clone();
            bad[idx] ^= 0xff;
            assert!(
                open_frame(&key, b"aad", &bad).is_err(),
                "byte {idx} tampering must be detected"
            );
        }
    }

    #[test]
    fn truncated_frame_fails_closed() {
        let key = SealKey::generate();
        let frame = seal_frame(&key, b"aad", b"payload").unwrap();
        assert!(open_frame(&key, b"aad", &frame[..HEADER_LEN + TAG_LEN - 1]).is_err());
        assert!(open_frame(&key, b"aad", &[]).is_err());
    }

    #[test]
    fn nonce_is_fresh_per_frame() {
        let key = SealKey::generate();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let frame = seal_frame(&key, b"aad", b"same").unwrap();
            let nonce = frame[5..5 + NONCE_LEN].to_vec();
            assert!(seen.insert(nonce), "nonce repeated within 64 frames");
        }
    }

    #[test]
    fn key_debug_never_prints_bytes() {
        let rendered = format!("{:?}", SealKey::from_bytes([0xab; KEY_LEN]));
        assert_eq!(rendered, "SealKey(<32 bytes>)");
        assert!(!rendered.contains("ab"));
    }

    #[test]
    fn oversized_plaintext_is_rejected() {
        let key = SealKey::generate();
        let big = vec![0u8; MAX_PLAINTEXT_BYTES + 1];
        assert!(seal_frame(&key, b"aad", &big).is_err());
    }

    #[test]
    fn generated_keys_differ() {
        let a = SealKey::generate();
        let b = SealKey::generate();
        let frame = seal_frame(&a, b"aad", b"payload").unwrap();
        assert!(open_frame(&b, b"aad", &frame).is_err());
    }
}
