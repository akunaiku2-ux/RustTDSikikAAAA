# Encryption Specification (design; implementation F6)

**Status: DESIGN ONLY.** No encryption code is shipped yet. Until F6 lands and
the test vectors exist, the app stores plaintext in your Telegram channel.
This is stated honestly in the app and in `README.md`.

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

## Object layout (our own format, version 1)

```
magic "TGCE" | ver u8 | flags u16 | header_len u32 | header(cbor/json)
| record_0 | record_1 | ... | record_n (final record carries total length + tag)
header = { v, alg, chunk_size, nonce_prefix(16B random), slots[1..8],
           name_ct?, mime_ct?, plaintext_size, file_sha256_ct? }
```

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

## Test vectors (required before F6 ships)

- Known-answer vectors for Argon2id and HKDF params.
- AEAD round-trip per chunk size boundary (0, 1, chunk-1, chunk, chunk+1).
- Nonce uniqueness property test over 10⁶ indexes.
- Truncation/corruption of any record must fail closed (no partial plaintext
  published).
- Slot combinations: vault-only, pass-only, both; wrong passphrase fails.
- Seek/range decryption property test: random `[a,b)` ranges match the plaintext
  slice.

## Not implemented deliberately

- No compatibility with TDENC2 (licence unverified; prompt §26 requires user
  approval). Our format is independent.
