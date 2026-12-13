# Encryption Specification

**Status: IMPLEMENTED FOR FILES (F6), NOT YET WIRED INTO UPLOAD/DOWNLOAD.**
The container, key slots, KDF and bridge calls exist and are covered by 30
Rust tests; the Android Keystore supplies the seal key. What is *not* true yet:
the transfer engine still moves plaintext, because upload/download are F7.
Nothing in the app claims otherwise — the home screen self-test says
"TGCE: … range matches plaintext", not "your files are encrypted".

Evidence (labels are the project's honesty convention):

| Claim | Label | Where |
|---|---|---|
| Container seals/opens, ranges decrypt to the exact plaintext slice | `[HASIL-CI]` | run 48937422950, `tg-crypto` 30 tests, 48-case proptest |
| Wrong secret / any bit flip fails closed | `[HASIL-CI]` | `container::any_single_bit_flip_…`, `slots::editing_any_byte_…` |
| Keystore key derivation reaches Rust as 32 bytes | `[BELUM-DIVERIFIKASI]` | on-device only; `DEVICE_TEST_PLAN.md` row 2 |
| Argon2id output matches a reference implementation | `[BELUM-DIVERIFIKASI]` | no KAT yet — see "Test vectors" below |
| Upload path encrypts files | **No** | F7 work |

## Goals

1. Confidentiality of file contents, names and MIME types (optional per item).
2. **Random-access** decryption so Range streaming/seek still works.
3. Key slots so a vault key, a per-file passphrase, or both can open an object.
4. A recovery bundle that can restore access after reinstall.
5. Fail closed: operations that cannot handle encrypted objects fail loudly,
   never write a plaintext copy silently.

## Primitives

| Purpose | Choice |
|---|---|
| AEAD | XChaCha20-Poly1305 (RustCrypto `chacha20poly1305`), 24-byte nonce |
| KDF from passphrase | Argon2id (m=64 MiB, t=3, p=4) → 32-byte key |
| Subkey derivation | HKDF-SHA256 with a per-object salt |
| Randomness | OS CSPRNG (`/dev/urandom` on Android) |
| Key wrapping on device | Android Keystore (Kotlin side) wraps the vault key |

## Object layout (TGCE version 1, as implemented)

```
blob   = header_len u32 (little-endian) | header_json | record_0 | … | record_n-1
record = ciphertext || tag(16)
header = { format:"TGCE", v:1, chunk_size, nonce_prefix_b64(16B), tag_len:16,
           plaintext_size, plaintext_sha256(hex64),
           name:{prot:"sealed", cipher_b64} | {prot:"plain", name},
           mime?, slots:[1..8] }

slot   (89 bytes, hex in the header) =
       kind u8 | m_cost u32 | t_cost u32 | p_cost u32 | salt(16) | nonce(12)
       | wrapped_key(32) | tag(16)
```

Two differences from the first draft of this document, both deliberate:

* **No `magic` field in the bytes.** The magic lives *inside* the JSON header,
  and the 4-byte length prefix is the first thing a reader validates. A file
  that starts with something else fails at step one; adding a second magic on
  the wire would be a redundant check without a new failure mode.
* **Slots are hex-encoded fixed-size blobs,** not a `{kdf, salt, …}` object per
  slot. A fixed layout makes "flip one byte" tests exhaustive (89 byte
  positions, all covered) instead of relying on a parser rejecting malformed
  JSON for unspecified reasons.

- **Nonce derivation:** `nonce = nonce_prefix(16) || counter(8, big-endian)`
  where `counter = chunk_index`. Never reused for a different key; the prefix is
  random per object and stored in the header.
- **Chunk size:** 64 KiB–16 MiB, default 1 MiB. Each chunk is an independent
  AEAD record with AAD = `magic|ver|header_hash|chunk_index`.
- **Random access:** to read bytes `[a,b)` compute the chunk indexes, fetch only
  those Telegram ranges, decrypt only those records. This is what makes
  encrypted streaming possible (a gap in the reference desktop app).
- **Key slots:** each slot = `{kdf, salt, wrapped_key, aad}` where `wrapped_key`
  is the content key wrapped by (a) the vault key, (b) a passphrase-derived key,
  or (c) both. 1–8 slots.
- **Name/MIME protection:** optional; if on, the manifest stores ciphertext and
  the UI shows a generated label until unlocked.
- **Recovery bundle:** JSON `{v, kdf params, slots, vault_key_wrapped_by_
  passphrase, created_at}` exported as a file the user stores safely. Import
  restores slot access. Printed warning: losing all passphrases/bundle = data
  unrecoverable.

## Threat model (honest)

| Attacker | Protected? |
|---|---|
| Telegram (transport/storage) reading content | Yes (content is ciphertext) |
| Telegram seeing metadata (size, timing, channel, account) | **No** — stated in UI |
| Someone with your unlocked phone | Only with app lock + vault auto-lock |
| Someone who obtains your passphrase | No (by definition) |
| A bug in this code | Test vectors + fuzz + property tests, **not** an audit |

## Test vectors — status per item

| Requirement | Status |
|---|---|
| Argon2id known-answer vector | **Missing.** The test proves determinism and salt-binding, not interoperability with a reference. Needs a frozen digest from `argon2` CLI or RFC 9106 §5. If our parameters ever move, stored files become unreadable and only a KAT catches that before a user does. |
| HKDF-SHA256 vector | Covered indirectly (deterministic + salt-bound). RFC 5869 vectors not yet pinned. |
| AEAD round-trip at 0 / 1 / chunk−1 / chunk / chunk+1 | **Done** `[HASIL-CI]` — `chunk_size_boundaries_round_trip_exactly` |
| Nonce uniqueness over 10⁶ indexes | **Not done as a test.** The construction makes reuse impossible: the prefix is 16 random bytes per object and the last 8 bytes are the record index, so two records of one object cannot share a nonce. A 10⁶-iteration test would mostly test `to_be_bytes`. Recorded as a gap rather than pretended. |
| Truncation/corruption fails closed | **Done** `[HASIL-CI]` — full blob truncation, single-bit flips, header edits |
| Slot combinations (vault / pass / both / wrong) | **Done** `[HASIL-CI]` |
| Random `[a,b)` seek equals the plaintext slice | **Done** `[HASIL-CI]` — proptest, 48 cases per run over up to 200 KB |
| Header edit breaks records instead of desynchronising | **Done** `[HASIL-CI]` — mutating `chunk_size` in the JSON makes every record fail its AAD |

## Where the code lives

| File | Responsibility |
|---|---|
| `core/tg-crypto/src/lib.rs` | header type, validation, `Key32`, base64/hex helpers |
| `core/tg-crypto/src/container.rs` | per-record AEAD, AAD, closed-form offsets |
| `core/tg-crypto/src/kdf.rs` | Argon2id, HKDF, name keystream |
| `core/tg-crypto/src/slots.rs` | wrapping/unwrapping the content key |
| `core/tg-crypto/src/object.rs` | `seal`, `open_range`, `open_all`, `DecryptCursor` |
| `core/tg-crypto/src/recovery.rs` | bundle export / inspect / recover |
| `core/tg-ffi/src/encryption.rs` | the Kotlin-facing calls (`encryptFile`, `decryptRangeToFile`, …) |
| `android/core-bridge/.../KeystoreKeys.kt` | HMAC-derived 32-byte seal key inside the Keystore |

## Recovery bundles (implemented)

`core/tg-crypto/src/recovery.rs`, exposed as `exportRecoveryForFile` /
`inspectRecoveryBundle` / `recoverFileWithBundle`.

```json
{ "format": "TGCE-recovery", "v": 1, "created_at_ms": …,
  "objects": [ { "object_id": "<sha256 of header>", "slots": [ … ] } ],
  "check": "<sha256 keyed with the bundle passphrase over the canonical list>" }
```

* **Not a key dump.** A bundle re-wraps each object's content key under the
  bundle passphrase (Argon2id slot). Import is the same unwrap path as normal
  opening — there is no second, weaker decryption route.
* **Wrong passphrase fails before any file is touched** (`check` is verified
  first), so a typo costs one hash, not one Argon2 run per object.
* **Order-independent.** Objects are canonicalised before both the check and
  the file are produced. A test caught this: without it, the same content
  exported in a different discovery order produced a different `check`, so a
  bundle could fail to verify against itself.
* **Recovered keys bypass slot lookup.** `open_range_with_key` exists because
  the freshly recovered content key is not accepted by any of the object's
  slots; sending it back through `open_range` failed, which the end-to-end
  recovery test caught before release.

Evidence `[HASIL-CI]`: run 48940269297 — 8 `recovery` tests, 4 bridge tests
including "recover a file after the original key is gone", plus an on-device
drill (button "Test recovery bundle").

## Open questions this document does not answer

* **Upload integration.** `encrypt_file` exists; the transfer path does not
  call it yet. Until it does, this document describes a container, not the
  product's storage.
* **Bundle storage.** The bundle is a JSON string the UI hands back; *where*
  the user keeps it (share sheet, SD card, printout) and whether it is
  additionally wrapped with the local Keystore AES key is a UI decision that is
  only partly made — `KeystoreKeys.encryptLocal` exists but the screen does not
  call it yet.
* **Keystore key rotation.** The alias is versioned (`…v1`); a real rotation
  story (re-wrap slots under a new device key) is unwritten.
* **Auth-bound keys.** The seal key needs no user authentication today, which
  means an unlocked phone can read the session. Making it auth-bound is a
  product decision (prompt on every launch?), recorded in D-031.

## Not implemented deliberately

- No compatibility with TDENC2 (licence unverified; prompt §26 requires user
  approval). Our format is independent.
