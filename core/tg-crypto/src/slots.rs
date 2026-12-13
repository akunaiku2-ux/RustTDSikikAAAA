//! Key slots: how several secrets can open the same object.
//!
//! A slot stores the object's **content key** wrapped (AES-256-GCM) by a
//! *key-encryption key* derived from one of:
//!
//! * the vault key (HKDF-SHA256 with the slot salt), or
//! * a passphrase (Argon2id with the slot salt and recorded parameters).
//!
//! The content key itself is random per object. That indirection is what makes
//! "re-share after changing your passphrase" a header rewrite instead of a
//! re-upload, and it keeps the per-record fast path free of Argon2.
//!
//! Wrapped slot layout (fixed 89 bytes, hex-encoded in the header so it stays
//! JSON-friendly):
//!
//! ```text
//! kind u8 | m_cost u32 LE | t_cost u32 LE | p_cost u32 LE
//!        | salt(16) | nonce(12) | wrapped_key(32) | tag(16)
//! ```
//!
//! AAD for the wrap is `"tgce-slot|v1" || kind`. Any edit to the slot — kind,
//! KDF parameters or salt — makes unwrapping fail rather than silently
//! deriving a different key.

use crate::{base64_decode, base64_encode, CoreError, CoreResult, Key32};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};

/// Bytes of a serialised slot (before hex encoding).
pub const WRAPPED_SLOT_LEN: usize = 1 + 4 + 4 + 4 + 16 + 12 + 32 + 16;
/// Slot salt length.
pub const SLOT_SALT_LEN: usize = 16;

/// Which secret opens this slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    /// Opened by the account's vault key (HKDF).
    Vault,
    /// Opened by a passphrase (Argon2id).
    Passphrase,
}

impl SlotKind {
    fn code(self) -> u8 {
        match self {
            SlotKind::Vault => 1,
            SlotKind::Passphrase => 2,
        }
    }

    fn from_code(code: u8) -> CoreResult<Self> {
        match code {
            1 => Ok(SlotKind::Vault),
            2 => Ok(SlotKind::Passphrase),
            other => Err(CoreError::InvalidArgument(format!(
                "unknown slot kind {other}; refusing to guess"
            ))),
        }
    }
}

/// A wrapped content key, as stored in the header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedSlot {
    pub kind: SlotKind,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt_b64: String,
    /// Full [`WRAPPED_SLOT_LEN`]-byte slot, hex. Kept opaque so a reader does
    /// not depend on field order beyond this type.
    pub blob_hex: String,
}

/// The raw secret a slot is wrapped with.
///
/// `Debug` is hand-written: an accidental `{:?}` must not print a passphrase
/// into logs or a crash report.
pub enum KeyMaterial {
    Vault(Key32),
    Passphrase(String),
}

impl std::fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyMaterial::Vault(_) => f.write_str("KeyMaterial::Vault(<redacted>)"),
            KeyMaterial::Passphrase(_) => f.write_str("KeyMaterial::Passphrase(<redacted>)"),
        }
    }
}

// NOTE: no `Drop` impl. Overwriting a `String` through `as_bytes_mut` requires
// `unsafe`, and this crate forbids it. The passphrase is instead held for the
// duration of one call and never stored; `Debug` is redacted so it cannot leak
// through formatting.

/// Wrap `content_key` for `material` under a freshly generated salt.
pub fn wrap_content_key(content_key: &Key32, material: &KeyMaterial) -> CoreResult<WrappedSlot> {
    let mut salt = [0u8; SLOT_SALT_LEN];
    let mut nonce_bytes = [0u8; 12];
    {
        getrandom::fill(&mut salt).expect("OS CSPRNG failed");
        getrandom::fill(&mut nonce_bytes).expect("OS CSPRNG failed");
    }
    let (kind, kek, m, t, p) = derive_kek(material, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(kek.as_bytes())
        .map_err(|_| CoreError::InvalidArgument("aes key length".into()))?;
    let aad = slot_aad(kind);
    let nonce = aes_gcm::Nonce::try_from(&nonce_bytes[..])
        .map_err(|_| CoreError::InvalidArgument("aes-gcm nonce length".into()))?;
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: content_key.as_bytes(),
                aad: &aad,
            },
        )
        .map_err(|_| CoreError::InvalidArgument("slot encryption failed".into()))?;
    if sealed.len() != 32 + 16 {
        return Err(CoreError::InvalidArgument(
            "unexpected wrapped-key length".into(),
        ));
    }

    let mut blob = Vec::with_capacity(WRAPPED_SLOT_LEN);
    blob.push(kind.code());
    blob.extend_from_slice(&m.to_le_bytes());
    blob.extend_from_slice(&t.to_le_bytes());
    blob.extend_from_slice(&p.to_le_bytes());
    blob.extend_from_slice(&salt);
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&sealed);
    debug_assert_eq!(blob.len(), WRAPPED_SLOT_LEN);

    Ok(WrappedSlot {
        kind,
        m_cost_kib: m,
        t_cost: t,
        p_cost: p,
        salt_b64: base64_encode(&salt),
        blob_hex: hex_encode(&blob),
    })
}

/// Wrap with explicit passphrase KDF parameters.
///
/// Only the tests need this; the app always uses [`wrap_content_key`] so a
/// weak slot cannot be created by accident.
#[cfg(test)]
fn wrap_with_params(
    content_key: &Key32,
    material: &KeyMaterial,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> CoreResult<WrappedSlot> {
    let KeyMaterial::Passphrase(pass) = material else {
        return wrap_content_key(content_key, material);
    };
    let mut salt = [0u8; SLOT_SALT_LEN];
    let mut nonce_bytes = [0u8; 12];
    {
        getrandom::fill(&mut salt).expect("OS CSPRNG failed");
        getrandom::fill(&mut nonce_bytes).expect("OS CSPRNG failed");
    }
    let kek = crate::kdf::derive_content_key(pass, &salt, m_cost_kib, t_cost, p_cost)?;
    let cipher = Aes256Gcm::new_from_slice(kek.as_bytes())
        .map_err(|_| CoreError::InvalidArgument("aes key length".into()))?;
    let nonce = aes_gcm::Nonce::try_from(&nonce_bytes[..])
        .map_err(|_| CoreError::InvalidArgument("aes-gcm nonce length".into()))?;
    let sealed = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: content_key.as_bytes(),
                aad: &slot_aad(SlotKind::Passphrase),
            },
        )
        .map_err(|_| CoreError::InvalidArgument("slot encryption failed".into()))?;
    let mut blob = Vec::with_capacity(WRAPPED_SLOT_LEN);
    blob.push(SlotKind::Passphrase.code());
    blob.extend_from_slice(&m_cost_kib.to_le_bytes());
    blob.extend_from_slice(&t_cost.to_le_bytes());
    blob.extend_from_slice(&p_cost.to_le_bytes());
    blob.extend_from_slice(&salt);
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&sealed);
    Ok(WrappedSlot {
        kind: SlotKind::Passphrase,
        m_cost_kib,
        t_cost,
        p_cost,
        salt_b64: base64_encode(&salt),
        blob_hex: hex_encode(&blob),
    })
}

/// Unwrap the content key with `material`.
///
/// Every failure is `Integrity` or `InvalidArgument`; there is no "try anyway"
/// path, and a wrong passphrase cannot return a wrong key (GCM tag).
pub fn unwrap_content_key(slot: &WrappedSlot, material: &KeyMaterial) -> CoreResult<Key32> {
    let blob = hex_decode(&slot.blob_hex)?;
    if blob.len() != WRAPPED_SLOT_LEN {
        return Err(CoreError::InvalidArgument(format!(
            "slot blob is {} bytes, expected {WRAPPED_SLOT_LEN}",
            blob.len()
        )));
    }
    let kind = SlotKind::from_code(blob[0])?;
    if kind != slot.kind {
        return Err(CoreError::InvalidArgument(
            "slot kind disagrees with the header".into(),
        ));
    }
    let m_cost = u32::from_le_bytes([blob[1], blob[2], blob[3], blob[4]]);
    let t_cost = u32::from_le_bytes([blob[5], blob[6], blob[7], blob[8]]);
    let p_cost = u32::from_le_bytes([blob[9], blob[10], blob[11], blob[12]]);
    let salt = &blob[13..29];
    let nonce_bytes = &blob[29..41];
    let sealed = &blob[41..];
    // The blob is authoritative and the header copy must agree with it: two
    // places to edit is one more chance for a tamperer to be caught.
    if (m_cost, t_cost, p_cost) != (slot.m_cost_kib, slot.t_cost, slot.p_cost) {
        return Err(CoreError::InvalidArgument(
            "slot KDF parameters disagree with the header".into(),
        ));
    }
    if base64_decode(&slot.salt_b64)? != salt {
        return Err(CoreError::InvalidArgument("slot salt mismatch".into()));
    }

    let kek = match (kind, material) {
        (SlotKind::Vault, KeyMaterial::Vault(vault)) => {
            crate::kdf::derive_from_vault_key(vault, salt)?
        }
        (SlotKind::Passphrase, KeyMaterial::Passphrase(pass)) => {
            crate::kdf::derive_content_key(pass, salt, m_cost, t_cost, p_cost)?
        }
        _ => {
            return Err(CoreError::InvalidArgument(
                "wrong kind of secret for this slot".into(),
            ))
        }
    };

    let cipher = Aes256Gcm::new_from_slice(kek.as_bytes())
        .map_err(|_| CoreError::InvalidArgument("aes key length".into()))?;
    let nonce = aes_gcm::Nonce::try_from(nonce_bytes)
        .map_err(|_| CoreError::InvalidArgument("aes-gcm nonce length".into()))?;
    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: sealed,
                aad: &slot_aad(kind),
            },
        )
        .map_err(|_| CoreError::Integrity("slot failed authentication (wrong secret?)".into()))?;
    if plaintext.len() != 32 {
        return Err(CoreError::Integrity("wrapped key is not 32 bytes".into()));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(&plaintext);
    Ok(Key32::from_bytes(out))
}

fn derive_kek(material: &KeyMaterial, salt: &[u8]) -> CoreResult<(SlotKind, Key32, u32, u32, u32)> {
    match material {
        KeyMaterial::Vault(vault) => Ok((
            SlotKind::Vault,
            crate::kdf::derive_from_vault_key(vault, salt)?,
            crate::kdf::ARGON2_M_COST_KIB,
            crate::kdf::ARGON2_T_COST,
            crate::kdf::ARGON2_P_COST,
        )),
        KeyMaterial::Passphrase(pass) => Ok((
            SlotKind::Passphrase,
            crate::kdf::derive_content_key(
                pass,
                salt,
                crate::kdf::ARGON2_M_COST_KIB,
                crate::kdf::ARGON2_T_COST,
                crate::kdf::ARGON2_P_COST,
            )?,
            crate::kdf::ARGON2_M_COST_KIB,
            crate::kdf::ARGON2_T_COST,
            crate::kdf::ARGON2_P_COST,
        )),
    }
}

fn slot_aad(kind: SlotKind) -> Vec<u8> {
    let mut aad = b"tgce-slot|v1".to_vec();
    aad.push(kind.code());
    aad
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn hex_decode(text: &str) -> CoreResult<Vec<u8>> {
    if text.len() % 2 != 0 {
        return Err(CoreError::InvalidArgument(
            "hex string has odd length".into(),
        ));
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks(2) {
        let hi = hex_val(pair[0])?;
        let lo = hex_val(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_val(byte: u8) -> CoreResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(CoreError::InvalidArgument("invalid hex digit".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content() -> Key32 {
        Key32::from_bytes([0x42u8; 32])
    }

    #[test]
    fn a_vault_slot_round_trips() {
        let vault = Key32::from_bytes([1u8; 32]);
        let slot = wrap_content_key(&content(), &KeyMaterial::Vault(vault.clone())).unwrap();
        let opened = unwrap_content_key(&slot, &KeyMaterial::Vault(vault)).unwrap();
        assert_eq!(opened.as_bytes(), content().as_bytes());
    }

    #[test]
    fn a_passphrase_slot_round_trips_with_cheap_parameters() {
        // The production work factor (64 MiB) would make this test slow; the
        // *format* is under test here, and `derive_content_key` covers the
        // production parameters separately.
        let material = KeyMaterial::Passphrase("a long enough passphrase".into());
        let slot = wrap_with_params(&content(), &material, 8 * 1024, 1, 1).unwrap();
        assert_eq!(slot.m_cost_kib, 8 * 1024);
        let opened = unwrap_content_key(
            &slot,
            &KeyMaterial::Passphrase("a long enough passphrase".into()),
        )
        .unwrap();
        assert_eq!(opened.as_bytes(), content().as_bytes());

        // A wrong passphrase fails; it must not return a different key.
        assert!(unwrap_content_key(
            &slot,
            &KeyMaterial::Passphrase("a different passphrase".into())
        )
        .is_err());
    }

    #[test]
    fn the_wrong_passphrase_or_vault_key_fails_closed() {
        let vault = Key32::from_bytes([1u8; 32]);
        let slot = wrap_content_key(&content(), &KeyMaterial::Vault(vault)).unwrap();

        let wrong_vault = Key32::from_bytes([2u8; 32]);
        match unwrap_content_key(&slot, &KeyMaterial::Vault(wrong_vault)) {
            Err(CoreError::Integrity(_)) => {}
            other => panic!("expected Integrity, got {other:?}"),
        }
        // The wrong *kind* is a typed argument error, not a decryption attempt.
        match unwrap_content_key(&slot, &KeyMaterial::Passphrase("nope nope nope".into())) {
            Err(CoreError::InvalidArgument(_)) => {}
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn editing_any_byte_of_a_slot_fails_closed() {
        let vault = Key32::from_bytes([3u8; 32]);
        let slot = wrap_content_key(&content(), &KeyMaterial::Vault(vault.clone())).unwrap();
        let blob = hex_decode(&slot.blob_hex).unwrap();
        for (byte, original) in blob.iter().enumerate() {
            let mut broken = blob.clone();
            broken[byte] = original ^ 0x01;
            let tampered = WrappedSlot {
                blob_hex: hex_encode(&broken),
                ..slot.clone()
            };
            assert!(
                unwrap_content_key(&tampered, &KeyMaterial::Vault(vault.clone())).is_err(),
                "flip at byte {byte} must be detected"
            );
        }
    }

    #[test]
    fn unknown_slot_kinds_are_refused_rather_than_guessed() {
        let vault = Key32::from_bytes([4u8; 32]);
        let slot = wrap_content_key(&content(), &KeyMaterial::Vault(vault.clone())).unwrap();
        let mut blob = hex_decode(&slot.blob_hex).unwrap();
        blob[0] = 9;
        let tampered = WrappedSlot {
            blob_hex: hex_encode(&blob),
            ..slot
        };
        match unwrap_content_key(&tampered, &KeyMaterial::Vault(vault)) {
            Err(CoreError::InvalidArgument(msg)) => assert!(msg.contains("unknown slot kind")),
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn key_material_debug_never_prints_the_passphrase() {
        let material = KeyMaterial::Passphrase("hunter2-secret".into());
        let text = format!("{material:?}");
        assert!(!text.contains("hunter2"), "{text}");
        assert!(text.contains("redacted"));
    }
}
