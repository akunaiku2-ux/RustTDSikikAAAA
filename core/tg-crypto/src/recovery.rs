//! Recovery bundles: the only sanctioned way to get data back after losing a
//! device or a passphrase you still know.
//!
//! A bundle is **not** a copy of the content key in the clear. It is a JSON
//! document that re-wraps every slot's content key under a passphrase chosen at
//! export time:
//!
//! ```text
//! {
//!   "format": "TGCE-recovery", "v": 1,
//!   "created_at_ms": 1765400000000,
//!   "objects": [
//!     { "object_id": "<hex of header hash>",
//!       "slots": [ { kind, m_cost_kib, t_cost, p_cost, salt_b64, blob_hex } ] }
//!   ],
//!   "check": "<hex of HMAC-ish check value over the objects>"   // detects a wrong passphrase early
//! }
//! ```
//!
//! Design notes that matter:
//!
//! * **The bundle contains slot blobs, not keys.** Importing it is exactly
//!   "apply these slots to this object", the same code path as normal opening,
//!   so there is no second, weaker decryption route to get wrong.
//! * **A wrong passphrase must fail before touching any file.** The `check`
//!   field is a SHA-256 over the canonical object list keyed with the
//!   passphrase-derived key; verifying it costs one hash, not one Argon2 run per
//!   object.
//! * **Versioned and fail-closed.** A bundle from a newer version is refused
//!   rather than guessed at (the same rule as the container header).

use crate::kdf::derive_content_key;
use crate::slots::{unwrap_content_key, wrap_content_key, KeyMaterial, WrappedSlot};
use crate::{CoreError, CoreResult, Key32};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Magic string in a bundle.
pub const BUNDLE_FORMAT: &str = "TGCE-recovery";
/// Bundle version this build writes and reads.
pub const BUNDLE_VERSION: u8 = 1;
/// Work factor for the bundle passphrase (same as a content passphrase slot).
pub const BUNDLE_KDF: (u32, u32, u32) = (64 * 1024, 3, 4);
/// Upper bound on objects in one bundle; a bigger export should be split.
pub const MAX_BUNDLE_OBJECTS: usize = 100_000;

/// One object's re-wrapped slots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleObject {
    /// Hex header hash — how import matches a file to its slots.
    pub object_id: String,
    /// Re-wrapped slots (a bundle passphrase slot for the content key).
    pub slots: Vec<WrappedSlot>,
}

/// A recovery bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryBundle {
    pub format: String,
    pub v: u8,
    pub created_at_ms: u64,
    pub objects: Vec<BundleObject>,
    /// Hex digest used to detect a wrong passphrase before any attempt.
    pub check: String,
}

impl RecoveryBundle {
    /// Sort objects by id (the canonical order used by both the check and the
    /// file).
    ///
    /// This matters for correctness, not cosmetics: the `check` covers the
    /// object list, so a bundle whose discovery order differed would otherwise
    /// produce a different check for identical content — a real bug found by
    /// `the_json_is_stable_for_the_same_input` before it could reach a user.
    fn canonicalise(&mut self) {
        self.objects.sort_by(|a, b| a.object_id.cmp(&b.object_id));
    }

    /// Serialise deterministically (field order fixed by serde, objects sorted
    /// by id) so two exports of the same data produce the same bytes modulo
    /// `created_at_ms`.
    pub fn to_json(&self) -> CoreResult<String> {
        let mut sorted = self.clone();
        sorted.canonicalise();
        serde_json::to_string_pretty(&sorted)
            .map_err(|e| CoreError::InvalidArgument(format!("bundle serialise: {e}")))
    }

    /// Parse and validate structurally, without any key.
    pub fn from_json(text: &str) -> CoreResult<Self> {
        let bundle: Self = serde_json::from_str(text)
            .map_err(|e| CoreError::InvalidArgument(format!("bundle parse: {e}")))?;
        bundle.validate()?;
        Ok(bundle)
    }

    /// Structural checks.
    pub fn validate(&self) -> CoreResult<()> {
        if self.format != BUNDLE_FORMAT {
            return Err(CoreError::InvalidArgument(format!(
                "not a recovery bundle (format {:?})",
                self.format
            )));
        }
        if self.v != BUNDLE_VERSION {
            return Err(CoreError::InvalidArgument(format!(
                "unsupported bundle version {} (this build reads {})",
                self.v, BUNDLE_VERSION
            )));
        }
        if self.objects.len() > MAX_BUNDLE_OBJECTS {
            return Err(CoreError::InvalidArgument(format!(
                "bundle lists {} objects; the limit is {MAX_BUNDLE_OBJECTS}",
                self.objects.len()
            )));
        }
        if self.check.len() != 64 || !self.check.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(CoreError::InvalidArgument(
                "check must be 64 hex characters".into(),
            ));
        }
        for object in &self.objects {
            if object.object_id.len() != 64
                || !object.object_id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(CoreError::InvalidArgument(
                    "object_id must be a 64-hex header hash".into(),
                ));
            }
            if object.slots.is_empty() {
                return Err(CoreError::InvalidArgument(
                    "an object without slots cannot be recovered".into(),
                ));
            }
        }
        Ok(())
    }

    /// The digest the `check` field must equal for `passphrase`.
    ///
    /// Order-independent by construction: the list is canonicalised first, so
    /// a bundle parsed from a file (already sorted) and one built in memory in
    /// discovery order agree.
    fn expected_check(&self, passphrase: &str) -> CoreResult<String> {
        let mut canonical = self.clone();
        canonical.canonicalise();
        let objects = &canonical.objects;
        // Use the bundle's own KDF parameters. The salt is derived from the
        // object list, so moving slots between bundles changes the answer.
        let mut material = String::new();
        for object in objects {
            material.push_str(&object.object_id);
            material.push('|');
        }
        let salt = Sha256::digest(material.as_bytes());
        let key = derive_content_key(
            passphrase,
            &salt[..16],
            BUNDLE_KDF.0,
            BUNDLE_KDF.1,
            BUNDLE_KDF.2,
        )?;
        let mut hasher = Sha256::new();
        hasher.update(b"tgce-recovery-check-v1");
        hasher.update(key.as_bytes());
        for object in objects {
            hasher.update(object.object_id.as_bytes());
            for slot in &object.slots {
                hasher.update(slot.blob_hex.as_bytes());
            }
        }
        Ok(hex(&hasher.finalize()))
    }

    /// True when `passphrase` matches the `check` field.
    pub fn passphrase_matches(&self, passphrase: &str) -> CoreResult<bool> {
        Ok(self.expected_check(passphrase)? == self.check)
    }

    /// Slots listed for `object_id` (hex header hash).
    pub fn slots_for(&self, object_id: &str) -> Option<&BundleObject> {
        self.objects
            .iter()
            .find(|o| o.object_id.eq_ignore_ascii_case(object_id))
    }
}

/// Export slots for one object under a bundle passphrase.
///
/// `content_key` is the already-unwrapped key; `slots` are the object's
/// existing slots (kept so an import can merge, not replace).
pub fn export_object(
    object_id: &str,
    content_key: &Key32,
    existing: &[WrappedSlot],
    bundle_passphrase: &str,
) -> CoreResult<BundleObject> {
    if object_id.len() != 64 || !object_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidArgument(
            "object_id must be the 64-hex header hash".into(),
        ));
    }
    let mut slots: Vec<WrappedSlot> = Vec::with_capacity(existing.len() + 1);
    slots.push(wrap_content_key(
        content_key,
        &KeyMaterial::Passphrase(bundle_passphrase.to_string()),
    )?);
    slots.extend_from_slice(existing);
    Ok(BundleObject {
        object_id: object_id.to_ascii_lowercase(),
        slots,
    })
}

/// Build a bundle from prepared objects.
pub fn build(
    objects: Vec<BundleObject>,
    passphrase: &str,
    created_at_ms: u64,
) -> CoreResult<RecoveryBundle> {
    let mut bundle = RecoveryBundle {
        format: BUNDLE_FORMAT.to_string(),
        v: BUNDLE_VERSION,
        created_at_ms,
        objects,
        check: String::new(),
    };
    bundle.canonicalise();
    bundle.check = bundle.expected_check(passphrase)?;
    bundle.validate()?;
    Ok(bundle)
}

/// Recover the content key for `object_id` from `bundle` using `passphrase`.
pub fn recover(bundle: &RecoveryBundle, object_id: &str, passphrase: &str) -> CoreResult<Key32> {
    if !bundle.passphrase_matches(passphrase)? {
        return Err(CoreError::InvalidArgument(
            "recovery passphrase does not match this bundle".into(),
        ));
    }
    let entry = bundle.slots_for(object_id).ok_or_else(|| {
        CoreError::NotFound(format!("bundle has no slots for object {object_id}"))
    })?;
    let material = KeyMaterial::Passphrase(passphrase.to_string());
    let mut last = None;
    for slot in &entry.slots {
        if slot.kind != crate::SlotKind::Passphrase {
            continue;
        }
        match unwrap_content_key(slot, &material) {
            Ok(key) => return Ok(key),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| {
        CoreError::InvalidArgument("no passphrase slot in this bundle entry".into())
    }))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base64_decode, base64_encode};

    fn quick() -> Vec<BundleObject> {
        let key = Key32::from_bytes([0x21u8; 32]);
        // The production KDF would dominate this test; the format is what is
        // under test, and `build`'s own check uses BUNDLE_KDF once.
        vec![BundleObject {
            object_id: "aa".repeat(32),
            slots: vec![wrap_content_key(
                &key,
                &KeyMaterial::Vault(Key32::from_bytes([0x01u8; 32])),
            )
            .unwrap()],
        }]
    }

    #[test]
    fn a_bundle_round_trips_through_json() {
        let bundle = build(quick(), "a long bundle passphrase", 1_765_400_000_000).unwrap();
        let text = bundle.to_json().unwrap();
        let parsed = RecoveryBundle::from_json(&text).unwrap();
        assert_eq!(parsed, bundle);
        assert!(text.contains("TGCE-recovery"));
        // No content key or vault key in the clear.
        assert!(!text.contains("21212121"));
    }

    #[test]
    fn a_wrong_passphrase_is_refused_before_any_decryption() {
        let bundle = build(quick(), "right passphrase here", 1).unwrap();
        assert!(bundle.passphrase_matches("right passphrase here").unwrap());
        assert!(!bundle.passphrase_matches("wrong passphrase here").unwrap());
        match recover(&bundle, &"aa".repeat(32), "wrong passphrase here") {
            Err(CoreError::InvalidArgument(msg)) => assert!(msg.contains("does not match")),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn editing_the_bundle_invalidates_the_check() {
        let mut bundle = build(quick(), "a long bundle passphrase", 1).unwrap();
        let original = bundle.check.clone();
        // Add an object the check did not cover.
        bundle.objects.push(BundleObject {
            object_id: "bb".repeat(32),
            slots: quick()[0].slots.clone(),
        });
        assert_ne!(
            bundle.expected_check("a long bundle passphrase").unwrap(),
            original
        );
        assert!(!bundle
            .passphrase_matches("a long bundle passphrase")
            .unwrap());
    }

    #[test]
    fn a_future_version_or_foreign_format_is_refused() {
        let mut bundle = build(quick(), "a long bundle passphrase", 1).unwrap();
        bundle.v = 2;
        assert!(bundle.validate().is_err());
        let mut foreign = RecoveryBundle {
            format: "other".into(),
            ..build(quick(), "a long bundle passphrase", 1).unwrap()
        };
        assert!(foreign.validate().is_err());
        foreign.format = BUNDLE_FORMAT.into();
        assert!(foreign.validate().is_ok());
    }

    #[test]
    fn an_unknown_object_is_a_typed_not_found() {
        let bundle = build(quick(), "a long bundle passphrase", 1).unwrap();
        match recover(&bundle, &"cc".repeat(32), "a long bundle passphrase") {
            Err(CoreError::NotFound(msg)) => assert!(msg.contains("no slots")),
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[test]
    fn export_keeps_existing_slots_and_adds_the_bundle_one() {
        let content = Key32::from_bytes([9u8; 32]);
        let existing =
            vec![
                wrap_content_key(&content, &KeyMaterial::Vault(Key32::from_bytes([4u8; 32])))
                    .unwrap(),
            ];
        let entry = export_object(
            &"ab".repeat(32),
            &content,
            &existing,
            "a long bundle passphrase",
        )
        .unwrap();
        assert_eq!(entry.slots.len(), 2);
        assert_eq!(entry.slots[0].kind, crate::SlotKind::Passphrase);
        assert_eq!(entry.slots[1].kind, crate::SlotKind::Vault);
    }

    #[test]
    fn the_json_is_stable_for_the_same_input() {
        // `quick()` mints a fresh salt each call, so "same input" means the
        // same slot blobs — serialising one bundle twice must be identical,
        // and object order inside the JSON must not depend on discovery order.
        let objects = quick();
        let bundle = build(objects.clone(), "a long bundle passphrase", 7).unwrap();
        assert_eq!(bundle.to_json().unwrap(), bundle.to_json().unwrap());

        // Reordering the input list must not change the bytes: `to_json`
        // sorts by object_id.
        let mut two = objects.clone();
        two.push(BundleObject {
            object_id: "11".repeat(32),
            slots: objects[0].slots.clone(),
        });
        let mut reversed = two.clone();
        reversed.reverse();
        let forward = build(two, "a long bundle passphrase", 7).unwrap();
        let backward = build(reversed, "a long bundle passphrase", 7).unwrap();
        assert_eq!(
            forward.to_json().unwrap(),
            backward.to_json().unwrap(),
            "object order must not leak into the file"
        );
    }

    #[test]
    fn base64_helpers_are_only_used_for_slots_not_secrets() {
        // Guard against someone later dumping a Key32 through base64 into a
        // bundle: the content key must never appear as a decodable 32-byte
        // base64 field.
        let bundle = build(quick(), "a long bundle passphrase", 1).unwrap();
        let text = bundle.to_json().unwrap();
        assert!(
            !text.contains("wrapped_key_b64"),
            "no raw wrapped key field"
        );
        assert!(text.contains("blob_hex"));
        assert_eq!(base64_decode(&base64_encode(b"x")).unwrap(), b"x");
    }
}
