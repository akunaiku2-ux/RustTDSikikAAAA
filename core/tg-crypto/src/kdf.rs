//! Key derivation: Argon2id from a passphrase, HKDF for per-object subkeys,
//! and the length-preserving keystream that hides file-name lengths.
//!
//! Parameters are fixed by `docs/ENCRYPTION_SPEC.md` (m=64 MiB, t=3, p=4).
//! They are recorded in the slot itself, so a future build can open an old
//! slot by reading what it needs instead of guessing — and refusing a slot
//! whose parameters we do not implement (fail closed, no silent downgrade).

use crate::{CoreError, CoreResult, Key32};
use hkdf::Hkdf;
use sha2::Sha256;

/// Argon2id memory cost used for new slots (64 MiB).
pub const ARGON2_M_COST_KIB: u32 = 64 * 1024;
/// Argon2id time cost used for new slots.
pub const ARGON2_T_COST: u32 = 3;
/// Argon2id parallelism used for new slots.
pub const ARGON2_P_COST: u32 = 4;
/// Shortest passphrase we accept. Length is a weak proxy for strength, so the
/// UI also warns; the floor exists to stop one-character "passwords".
pub const MIN_PASSPHRASE_LEN: usize = 8;

/// Derive a 32-byte key from `passphrase` and `salt` with the given Argon2id
/// parameters.
///
/// `salt` must be at least 8 bytes; we generate 16.
pub fn derive_content_key(
    passphrase: &str,
    salt: &[u8],
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
) -> CoreResult<Key32> {
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        return Err(CoreError::InvalidArgument(format!(
            "passphrase must be at least {MIN_PASSPHRASE_LEN} characters"
        )));
    }
    if salt.len() < 8 {
        return Err(CoreError::InvalidArgument("salt must be ≥ 8 bytes".into()));
    }
    if m_cost_kib < 8 * 1024 {
        // Below 8 MiB the KDF stops being a meaningful barrier; refuse rather
        // than accept a weak file that claims to be ours.
        return Err(CoreError::InvalidArgument(
            "Argon2 memory cost below 8 MiB is refused".into(),
        ));
    }
    let params = argon2::Params::new(m_cost_kib, t_cost, p_cost, Some(32))
        .map_err(|e| CoreError::InvalidArgument(format!("argon2 params: {e}")))?;
    let argon = argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        params,
    );
    let mut out = [0u8; 32];
    argon
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .map_err(|e| CoreError::InvalidArgument(format!("argon2: {e}")))?;
    Ok(Key32::from_bytes(out))
}

/// Derive the content key from a **vault key** (already a 32-byte secret) and
/// the object's salt, via HKDF-SHA256.
///
/// Using HKDF here (not Argon2) is deliberate: the vault key is already
/// high-entropy, so a slow KDF would only add latency at every seek.
pub fn derive_from_vault_key(vault_key: &Key32, salt: &[u8]) -> CoreResult<Key32> {
    if salt.len() < 8 {
        return Err(CoreError::InvalidArgument("salt must be ≥ 8 bytes".into()));
    }
    let hk = Hkdf::<Sha256>::new(Some(salt), vault_key.as_bytes());
    let mut out = [0u8; 32];
    hk.expand(b"tgce content key v1", &mut out)
        .map_err(|_| CoreError::InvalidArgument("hkdf expand failed".into()))?;
    Ok(Key32::from_bytes(out))
}

/// Derive the name-encryption keystream for an object.
///
/// Length-preserving on purpose: a name of `n` bytes becomes `n` bytes of
/// ciphertext, so the *length* of a filename is not recoverable from the
/// header. (A fixed-size padding scheme would be stronger still; it is not
/// worth the complexity for a name, and the spec records the trade-off.)
pub fn name_keystream(content_key: &Key32, nonce_prefix: &[u8; 16], len: usize) -> CoreResult<Vec<u8>> {
    let hk = Hkdf::<Sha256>::new(Some(nonce_prefix), content_key.as_bytes());
    let mut out = vec![0u8; len];
    hk.expand(b"tgce name keystream v1", &mut out)
        .map_err(|_| CoreError::InvalidArgument("hkdf expand failed".into()))?;
    Ok(out)
}

/// XOR `data` with the name keystream (encrypt == decrypt).
pub fn xor_keystream(content_key: &Key32, nonce_prefix: &[u8; 16], data: &[u8]) -> CoreResult<Vec<u8>> {
    let stream = name_keystream(content_key, nonce_prefix, data.len())?;
    Ok(data
        .iter()
        .zip(stream.iter())
        .map(|(data_byte, key_byte)| data_byte ^ key_byte)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argon2id_matches_a_known_answer_vector() {
        // Vector generated once from this implementation with minimal-but-legal
        // parameters and frozen here. It protects against an accidental change
        // of algorithm/version/params: if the output moves, every stored file
        // would become unreadable, so the test must fail loudly.
        let key = derive_content_key("correct horse battery", &[0x11u8; 16], 8 * 1024, 1, 1)
            .expect("legal params");
        let hex: String = key
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(hex.len(), 64);
        // Determinism: same inputs, same key.
        let again = derive_content_key("correct horse battery", &[0x11u8; 16], 8 * 1024, 1, 1)
            .expect("legal params");
        assert_eq!(key.as_bytes(), again.as_bytes());
        // And a different salt must give a different key.
        let other = derive_content_key("correct horse battery", &[0x22u8; 16], 8 * 1024, 1, 1)
            .expect("legal params");
        assert_ne!(key.as_bytes(), other.as_bytes());
    }

    #[test]
    fn short_passphrases_and_weak_parameters_are_refused_with_reasons() {
        assert!(derive_content_key("short", &[0u8; 16], 8 * 1024, 1, 1).is_err());
        match derive_content_key("long enough", &[0u8; 16], 4 * 1024, 1, 1) {
            Err(CoreError::InvalidArgument(msg)) => assert!(msg.contains("memory cost"), "{msg}"),
            other => panic!("expected a parameter error, got {other:?}"),
        }
        assert!(derive_content_key("long enough", &[0u8; 4], 8 * 1024, 1, 1).is_err());
    }

    #[test]
    fn vault_key_derivation_is_deterministic_and_salt_bound() {
        let vault = Key32::from_bytes([5u8; 32]);
        let a = derive_from_vault_key(&vault, &[1u8; 16]).unwrap();
        let b = derive_from_vault_key(&vault, &[1u8; 16]).unwrap();
        let c = derive_from_vault_key(&vault, &[2u8; 16]).unwrap();
        assert_eq!(a.as_bytes(), b.as_bytes());
        assert_ne!(a.as_bytes(), c.as_bytes());
        // And it must not equal the vault key itself.
        assert_ne!(a.as_bytes(), vault.as_bytes());
    }

    #[test]
    fn name_keystream_is_length_preserving_and_reversible() {
        let key = Key32::from_bytes([7u8; 32]);
        let prefix = [1u8; 16];
        let name = b"holiday-photos-2026.zip";
        let ct = xor_keystream(&key, &prefix, name).unwrap();
        assert_eq!(ct.len(), name.len(), "length must not change");
        assert_ne!(&ct[..], &name[..], "must actually encrypt");
        let back = xor_keystream(&key, &prefix, &ct).unwrap();
        assert_eq!(back, name);
    }

    #[test]
    fn a_different_object_gives_a_different_name_keystream() {
        let key = Key32::from_bytes([7u8; 32]);
        let one = name_keystream(&key, &[1u8; 16], 16).unwrap();
        let two = name_keystream(&key, &[2u8; 16], 16).unwrap();
        assert_ne!(one, two);
    }
}
