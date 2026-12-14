# Where this project actually is

Updated 2026-12-14 after run `49217098948`. Every claim below names its evidence. A
claim without evidence is in **Not yet**, not here.

---

## What the app does today

An Android app that stores encrypted files in a Telegram channel. The file is sealed
on the device, cut into parts, posted as messages, and fetched back by message id. The
key never leaves the phone, so Telegram holds ciphertext it cannot read.

`app.tgcloud.drive.agent` (CI debug) · cert `7fae27b7…` · 25.9 MB · minSdk 26 ·
targetSdk 37.

### Working, and proven on a phone

| Capacity | Evidence |
|---|---|
| Sign in, restore the session on launch | D-044, D-047, D-050 (device rows) |
| Choose a channel from the account's own list | D-052, run `49100566654` |
| Upload one file and verify the bytes that come back | D-054, R15: `sha256 cd22ea9a001a` on both sides, 205,458 B |
| Sealed session survives a restart | diagnostics self-test |
| TGCE container, recovery bundle, streaming HTTP | diagnostics self-tests (4 records, 65,536 B, 307,200 B) |

### Working, tested, not yet on a phone

| Capacity | Test evidence |
|---|---|
| Multi-part upload → reassemble → whole-file digest | 352 Rust tests, run `49234153133` |
| A real picked file, sealed and uploaded in batches | 117 Kotlin tests, run `49234153133` |
| The library: many files, each with its own manifest | `DriveLibrary`, `DriveFileRowTest` |
| Download a stored file back and unseal it | `FileUploadFlow.download` |
| Delete: record first, messages second, honest counts | `delete_parts`, R15 |
| Rename without re-uploading | `RenameRuleTest` |
| Seal a file larger than the heap, one chunk at a time | `seal_file` (4 tests), `encrypt_file_streaming` round trip, `SealedSource` |
| Refuse an oversized file before allocating (fallback path only) | `FileSizeLimitTest` |
| Resume without re-hashing the whole file | `source_shape_still_matches` test |
| Per-file channel target (`access_hash` stored) | `FileTargetTest` |
| Install a new build from inside the app | `UpdateInstaller`, `InstallResultReceiver`, `UpdateVerdictTest`, `InstallStatusTextTest` |

### Not yet

| Gap | Why it matters |
|---|---|
| **No phone has run the multi-part round trip.** | The single-part round trip is device-proven; the multi-part one is compiled and tested only. |
| **The updater has never installed a build.** | Three claims need observing: the download, the install keeping the session, and the sentence the app shows afterwards. Three faults that made an install impossible are fixed (D-061): `versionCode` was the literal 1, so every build was "build 1" and every update was refused as already up to date; the run lookup assumed a 14-day-old artifact still existed; and the installer's result was delivered to an intent nothing read. CI now reads the versionCode back out of the APK (`49232816546` → 330). Two further faults made the download itself wrong — run ids read from any `"id"` field, and the artifact id taken from the *first* artifact, which is `logs-rust-check` — so "Update" downloaded CI logs. Both parsers are pure and tested against real response fixtures. |
| **A delete has never removed a real message.** | Batching at 100 ids is tested; the live call is not. |
| A second Telegram account. | Only the account id of one login has ever been adopted. |
| Argon2id KAT. | The passphrase path has no known-answer test. |
| `get_messages_by_id` live. | Fetches go through the posted-document path today. |
| **Large files on a phone.** | The `seal_file` two-pass sealer and `encrypt_file_streaming` exist, `SealedSource` copies a picked document to the cache and seals it chunk by chunk, and the UI routes anything with a declared size through that path (run `49226947723`). No size cap applies to those files any more. **What is not proven: all of it on hardware.** The largest upload ever verified on the phone is 205,458 B. The 64 MiB in-memory fallback still applies to a provider that reports no size, and says so. |

---

## The honest shape of the risk

**Cryptography.** XChaCha20-Poly1305 over chunked records, per-file content keys
wrapped in slots, Argon2id for passphrase slots. The container is tested against
tampering and wrong keys. It has not been reviewed by anyone outside this
repository.

**The signing key** (`ci/signing/ci-agent.p12`, empty password, committed) is a
**public test key** and is accepted as such (D-057). It exists so updates install in
place instead of requiring an uninstall. It must never sign anything real.

**The Telegram session** is sealed with a Keystore key. The seal key is deterministic
per device, so it survives restarts and updates; it does not survive a factory reset,
and a backup restored to another device will not unseal.

**Metadata is not hidden.** Telegram sees the channel, the message times, the rough
sizes, and the part count. The names are inside the sealed container; the part names
on Telegram are `name#00001` and a name is a strong hint. This is a design choice made
for resumability, and it is written here so nobody assumes otherwise.

---

## How to verify any of this yourself

```bash
# What the code claims:
gh run view <run-id> --json jobs

# What the tests claim:
git show origin/ci-feedback:reports/<run-id>.md | grep -E "TOTAL|stable signing"

# What the phone claims:
docs/F11_DEVICE_STEPS.md — each section is a check that can fail
```

The device steps are written as failure modes, not as a demo script. If a section
passes, the phone agrees with the CI; if it fails, the failure is the useful part.
