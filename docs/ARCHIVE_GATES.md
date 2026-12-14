# Archive — the F0–F9 gate record

> **This is history, not status.** It was the live status page up to F7 and is kept
> because each gate's run id, commit, and artifact size is the only record of how a
> phase was closed. The current state of the project is in [STATUS.md](STATUS.md);
> the decisions behind it are in [DECISION_LOG.md](DECISION_LOG.md).
>
> _Frozen as of 2026-12-11 (session 1), when it still read "F7 in progress"._

## ✅ GERBANG F0 — LULUS (with evidence)

| Field | Value |
|---|---|
| Run URL | https://github.com/akunaiku2-ux/RustTDSikikAAAA/actions/runs/48893521958 |
| Run ID | `48893521958` |
| Commit | `cce9fed21a8f6d57091223b77a1b92c164cad983` |
| Conclusion | **success** (6/6 jobs) |
| Artifact | `tg-cloud-debug-arm64` — 19,922,804 bytes, id 16577984662 |
| Other artifacts | `ci-report`, `logs-*` (5 jobs), `android-reports` |

Job results `[HASIL-CI]`:
`bootstrap locks + format` success · `rust fmt + clippy + test (host)` success ·
`cargo-deny + audit` success · `android debug apk (arm64-v8a)` success ·
`apk verify (abi / 16 kb / signature / size)` success · `ci report + feedback branch` success

Measured `[HASIL-CI]`:
- APK (debug skeleton): **20,756,961 bytes** (~19.8 MiB), budget 40 MiB
- `lib/arm64-v8a/libtg_ffi.so` packed: 18,857,984 bytes (unstripped debug .so)
- `.so` from cargo-ndk release step: 612,256 bytes before AGP packaging path

## Phase history

### F0 — Bootstrap repo + CI · **CLOSED**
Fixed en route (each verified by a run):
1. `48890562740` fmt failure → added auto-format job.
2. `48890873322` ci-feedback push bug (`ci-report.md` relative path after `cd`)
   → absolute `$GITHUB_WORKSPACE/ci-report.md`.
3. `48891087033` deny.toml schema v1 vs v2 mismatch + hidden `.ci-logs`
   artifact path → fixed both.
4. `48892063411` `version = 2` wrongly placed in `[bans]`/`[sources]`
   → removed; added error-line annotations.
5. `48892508372` `wildcards = "deny"` tripped on local path deps
   → added `version = "0.1.0"` to path deps + `allow-wildcard-paths`.
6. `48892843217` `checkDebugAarMetadata` failed (16 AARs require compileSdk 37)
   → compileSdk/targetSdk 37.
7. `48893521958` **all green**.

### F1 — REA · **CLOSED**
Run `48894474872` · commit `a03f4cf` · **success** · tag `gate-f1`.
`docs/rea/` complete for all five repos + SYNTHESIS + COVERAGE + LICENSE-NOTES.

### F2 — Architecture spikes · **CLOSED**
Run `48895807972` · commit `54968f19` · **success** · tag `gate-f2`.

Measured `[HASIL-CI]`:
- grammers 0.12.0 full stack compiles for `aarch64-linux-android` and links to
  **483,296 bytes** (release, opt-level=z, lto=thin, strip).
- uniffi bridge alone: 613,032 bytes.
- grammers stack cold compile: 29.6 s.
- Decision `D-011`: grammers chosen; `D-012`: own `Session` over rusqlite (no
  libsql); `D-014`: rusqlite 0.44 bundled; `D-017`: 3 unmaintained crates in the
  uniffi *build-time* tree, recorded as warnings.
- Upstream risk recorded: `Lonami/grammers` GitHub repo archived 2026-02-10,
  development on Codeberg; mitigations = vendoring + `TgClient` trait boundary.

## Open issues / risks

1. Raw Actions job logs are served from `*.blob.core.windows.net`, which the
   agent sandbox cannot reach. Workaround shipped and proven: CI writes
   `reports/<run_id>.md` to the `ci-feedback` branch + `::error` annotations.
   Recorded in `docs/AGENT_CAPABILITIES.md`.
2. Debug APK is 19.8 MiB because debug builds skip R8 and
   `material-icons-extended` is bundled. Release budget will be enforced in
   `release.yml` (60 MiB) and tightened after R8 is proven.
3. `libtg_ffi.so` is not stripped by AGP (`Unable to strip ... libtg_ffi.so`);
   the 612 KiB release .so is the real figure — packaging uses the debug path
   here. To be re-measured for release builds in F8.

### F3 — Rust core · **IN PROGRESS** (foundation landed)

Run `48898782171` · commit `00810597f61e792f7c53aba28bfb95ca87322628` · **success** · **40 tests green**
(`tg-chunk` 15, `tg-telegram` 11, `tg-transfer` 11, others 3+2+2+1+1+1+1).

Landed and verified `[HASIL-CI]`:
1. **Transfer state machine** (`tg-transfer`): explicit `JobState`
   (Waiting/Running/Paused/Cooldown/NetworkWaiting/VaultLocked/Failed/Done),
   `Clock` injection, `Progress` validation, and **verified resume**
   (`decide_resume`: fingerprint + prefix hash + expiry + racy-source guard).
2. **Range → chunk/part mapping** (`tg-chunk::range`): chunk-aligned ciphertext
   mapping that makes **seek in encrypted streams** possible, plus envelope
   maths (`plaintext_capacity`) so a 1.9 GB part still fits after encryption.
   Property-tested: ranges tile exactly; cipher ranges always cover the request.
3. **Sealed session store** (`tg-telegram::session_store`): per-account
   SQLite persistence of an opaque (already encrypted) session blob, `Debug`
   provably never prints bytes, atomic overwrite, isolated accounts.

**Session persistence (increment 2)** — run `48903967361`/`48904612966`,
`tg-telegram` **67 tests** (`[HASIL-CI]`):
4. **AEAD sealing** (`seal`): `TGSS` frame, XChaCha20-Poly1305, account-bound
   AAD, fresh nonce per frame, zeroizing key that never renders bytes,
   tamper/truncation/wrong-key all fail closed (10 tests).
5. **Session snapshot** (`snapshot`): versioned JSON over grammers' own types;
   a newer version is refused, not guessed; peer keys validated (10 tests).
6. **`grammers::Session` bridge** (`session_bridge`): cheap cached reads,
   100 ms write coalescing, failed writes retried, `Drop` flushes; tested with
   a real recorder and with 8 concurrent threads (11 tests).
7. **Invocation mapping** (`invocation`): `FLOOD_WAIT` uses the server's
   `value` field, transport 404 → re-auth, 429 → rate limit, unknown 4xx →
   permanent (14 tests).
8. **End-to-end vault** (`vault`): snapshot → seal → SQLite → reopen, proven
   to store ciphertext only and to refuse a blob moved to another account
   (11 tests).

Also fixed a real reproducibility hole during this increment (D-020): the
committed `Cargo.lock` was stale — it omitted `tg-spike` and all 8
`grammers-*` crates. Lock is now 286 packages and CI hard-fails if that
regresses.

**Index sync (increment 3)** — run `48907403928` `[HASIL-CI]` success,
`tg-index` **30 tests** (11 HLC + 17 oplog + 2 integration):
9. **HLC** (`tg-index::hlc`): `(ms, counter, device)` total order; survives
   frozen/backwards clocks (property test over 5,000 random jumps), counter
   exhaustion borrows the next millisecond, range exhaustion errors instead of
   wrapping.
10. **Oplog + LWW state** (`tg-index::oplog`): validated ops (untrusted wire
    input rejected: unknown fields, field/kind mismatch, bad tombstone value,
    nil file id), field-level last-writer-wins, tombstones, conflict reports,
    incremental cursor (`missing`). Property-tested for idempotency and
    order-independent convergence (shuffled replay + 120-op storm on 3 devices).

Real bugs found by these tests and fixed (D-022): a late `create` was being
reported as a conflict on every fresh device; a delete "shadowed" older
renames; two fixtures used the nil UUID and a clock that started before the op
it raced with.

**Live client adapter (increment 4)** — run `48910399106` `[HASIL-CI]` 6/6,
`tg-telegram` 78 tests (+11 in `live`):
11. **`live` adapter**: `upload_stream` → `send_message(..document(..))`,
    `iter_download` with chunk/skip planning, `delete_messages` batched to 100.
12. **Pure planning half, unit tested**: exact range plans (aligned, unaligned,
    clamped at EOF, past-EOF, zero-length), batching that never exceeds the
    server limit and loses no id, and pre-flight rejection of zero-byte/empty
    name/>2 GiB parts.
13. **Measured, not estimated** (D-024): linking the adapter into the shipped
    bridge raised `libtg_ffi.so` from 633,840 B to **844,424 B**
    (**+206 KiB**) and the APK by the same amount.

Known gap (D-024): `grammers-client` does not re-export the transport error
type, so a 404 seen as `Transport` is classified transient, not auth.

F3 core is now complete. Remaining wiring (oplog persistence into `tg-store`,
upload engine) moves into F4 alongside the UniFFI/Kotlin surface.

### F4 — UniFFI bridge + Kotlin surface · **IN PROGRESS** (API + status landed)

Run `48921492178` · **success** · gates `gate-f4-api`, `gate-f4-android`.

Landed `[HASIL-CI]`:
1. **Real bridge API** (`core/tg-ffi/src/api.rs`, D-026): typed records
   (`CoreStatus`, `RangePlanDto`, `ClassificationDto`, `AppConfigDto`) and typed
   errors (`BridgeException`); the F3 probes are gone (D-025 closed).
2. **Bindings generated from the shipped cdylib** (D-027): a pinned
   `uniffi-bindgen` workspace binary, `scripts/gen-kotlin-bindings.sh`, and CI
   steps in both the debug and release workflows. Generated Kotlin is gitignored
   and rebuilt on every run; CI asserts its package name and library name.
3. **CoreBridge + HomeScreen**: the app now loads `libtg_ffi.so` and displays
   the core's own report — version, ABI, `stored_sessions`, or an explicit
   "unavailable" line. A bridge/ABI mismatch is shown loudly, never hidden.
4. **JVM tests** (`CoreStatusTextTest`) run in CI under `:app:testDebugUnitTest`.

5. **Real session count** (F4.5, D-028): `core_status_at(db_path)` reads the
   count from the app's SQLite database; the Activity supplies the path and the
   UI shows the true number. Database failures are typed, never a silent zero.
   Run `48923984666` 6/6 green; gate `gate-f4-sessions`; APK **22,240,667 B**.

**Still open in F4:** upload job control and Compose screens beyond home.

### F5 — Login · **IN PROGRESS** (core + validation landed)

Run `48926280206` · gates `gate-f5-login-core`, `gate-f5-login-ui`.

Landed `[HASIL-CI]`:
1. **Login core** (`tg-telegram::login`, D-029): phone/code/password validation,
   ordered `LoginSession` over grammers 0.12 (`request_login_code` → `sign_in` →
   `check_password`), typed failures; 6 new tests (`tg-telegram` **84 total**).
2. **Bridge validation** (`check_phone`, `check_login_code`): `InputCheck`
   records so Compose never re-implements the rules; rejected input is never
   echoed back.
3. **Login screen** (`ui/LoginScreen.kt`): phone → code → 2FA with JVM-tested
   state machine (5 tests). The screen states plainly that the network step is
   not wired yet.

4. **Session runtime in Rust** (D-030): `SessionHandle` owns a tokio runtime,
   the `DbSession` and the login driver; the bridge exports synchronous calls
   (`open_session_at`, `request_login_code`, `submit_login_code`,
   `submit_password`, `flush_session`, `shutdown`) that Kotlin runs on
   `Dispatchers.IO`. `SessionKeys` never prints its secret halves.
   Run `48931353414` 6/6 green; APK **23,748,483 B** (+1.48 MB for the
   grammers pool + tokio threads).
5. **Vault probe on the home screen**: a button performs a real
   seal → store → load round trip in the app's own database, so a device test
   can prove the storage path without any Telegram account.
6. **6 new Rust tests + 4 JVM contract tests** (seal round trip, wrong key
   reported as "not unsealed", closed-handle behaviour, key-length contract).

**Not yet done (F5 remainder):** restrict `open_session_at`'s unlock path to the
runtime-owned `LoginSession` and drop the now-dead sign-in branch, and run
`docs/DEVICE_TEST_PLAN.md` row 1. The Keystore wrap listed here was completed
in F6 (D-032). Nothing here
has touched live Telegram: every network claim stays `[BELUM-DIVERIFIKASI]`
until `docs/DEVICE_TEST_PLAN.md` row 1 is run on a device. No Telegram network call has been made yet; every
device-level claim remains `[BELUM-DIVERIFIKASI]`.

### F6 — Encryption container · **IN PROGRESS** (container + Keystore landed)

Run **`48937422950` · 6/6 success** · commit `f5d1b80` · gates
`gate-f6-crypto`.

Measured `[HASIL-CI]`:
- Rust tests **235** (from 183): `tg-crypto` **39** new, `tg-ffi` **25 → 38**
  (+13 in the new `encryption` module). 183 + 39 + 13 = 235, which is what
  `test-summary.log` reports in run 48940269297. That log was added in this
  phase because the published report used to keep only the last 200 lines of
  each job log, so per-crate counts were unverifiable.
- Kotlin JVM tests **19** (from 14): `KeystoreContractTest` 5 new.
  Evidence: `android-debug :: kotlin-test-summary.log` (JUnit XML parsed by
  `ci/kotlin_test_summary.py`, also added in this phase).
- APK **24,042,755 B** (from 23,748,483; +294,272 B for chacha20poly1305,
  aes-gcm, argon2, hkdf and the new screen). Budget 40 MiB.
- `tg-crypto` compile+test time: ~27 s in debug on the CI runner (Argon2 tests
  are the bulk of it, which is why the slot tests use 8 MiB parameters instead
  of 64 MiB).

Landed `[HASIL-CI]`:
1. **TGCE v1 container** (`core/tg-crypto`, D-031): `header_len u32` +
   compact-JSON header + one XChaCha20-Poly1305 record per chunk, nonce
   `prefix(16)||index(8 BE)`, AAD binds the *header hash* and the index. 7 tests
   in `container` (index binding, header binding, every-bit-flip, truncation,
   prefix mismatch, closed-form offsets, empty file).
2. **Key slots** (`slots`): a random content key per object, wrapped per secret
   with AES-256-GCM; slot = 89 bytes hex (`kind|params|salt|nonce|wrap|tag`).
   Vault slots use HKDF-SHA256, passphrase slots Argon2id (m=64 MiB, t=3, p=4).
   Any single-byte edit of a slot fails closed (89 positions tested).
3. **Recovery bundles** (`recovery`, exposed through the bridge): export slots
   under a bundle passphrase, verify the passphrase before decryption, recover a
   content key and prove it by decrypting. 8 tests, including an end-to-end
   "original key is gone" case. Two real bugs were caught by these tests and
   fixed: a check computed over unsorted objects, and a recovery path that
   re-ran slot lookup with a key no slot accepts.
4. **Random access** (`object`): `seal`, `open_range`, `open_all`,
   `DecryptCursor`. A 48-case proptest asserts a random `[a,b)` decrypts to the
   exact plaintext slice, and a 64 KiB cursor reassembles a 300 KB object
   (digest-verified). `cipher_len` reports the **exact** record window, not the
   reserved one, so a caller never fetches bytes past EOF.
5. **Bridge surface** (`tg-ffi::encryption`): `encryptFile`, `encryptBytes`,
   `decryptRangeToFile`, `decryptFileInfo`, `inspectSealed`, `decryptName`,
   `fileSha256`, plus the three recovery calls. Paths, not buffers (D-033);
   writes are atomic (`*.tgce-tmp` → rename); >256 MiB refused before
   allocating. 13 tests.
6. **Android Keystore seal key** (`KeystoreKeys`, D-032): HMAC-SHA256 key inside
   `AndroidKeyStore` → `HMAC(key, "tgcloud/session-seal/v1")` = the 32 bytes Rust
   expects. The hard-coded placeholder key is **gone** from `MainActivity`.
   JVM tests assert the no-Keystore path returns null (no fallback constant).
7. **Three on-screen self-tests**, all real work, no mock: "Test encrypted
   session storage" (Keystore key seals/opens the session row), "Test file
   encryption (TGCE)" (200 KB sealed, 512-byte range read back at offset
   100,000 and compared, showing record count and ciphertext bytes fetched),
   and "Test recovery bundle" (seal → export → recover with the bundle
   passphrase only → compare). Run 48940269297 6/6 green.

**Not done in F6 (explicit):**
- Upload/download still move **plaintext**. Wiring `encrypt_file` into the
  transfer path is F7; until then the app does not claim files are encrypted.
- The recovery bundle is **not yet encrypted at rest** by the app: the Rust
  bundle holds re-wrapped slots, but `KeystoreKeys.encryptLocal` is not called
  by the screen. Anyone holding the file plus the bundle passphrase can recover
  keys, which is the documented model — but the UI must say it.
- **Argon2id known-answer vector is missing** — determinism and salt-binding
  are tested, interoperability with a reference implementation is not
  (`[BELUM-DIVERIFIKASI]`, `docs/ENCRYPTION_SPEC.md`).
- Nonce uniqueness over 10⁶ indexes not tested (the construction makes reuse
  impossible by design; recorded rather than pretended).
- Telegram recovery/loss bundle (`TGCE recovery bundle`) not started.
- Keystore path itself is **only** JVM-tested for the *failure* branch:
  `[BELUM-DIVERIFIKASI]` on a real device (`DEVICE_TEST_PLAN.md` row 2).

### D-053 — the picker works, and it exposed a resurrection bug

**The channel list is real** `[PERANGKAT]` — 10 channels fetched from Telegram on
the phone, the first network call here other than sign-in.

The same session showed `2 session(s)` and rows `6137268747, local-default`:
`SessionVault::writer()` captured the account id **once**, so after D-048 moved
the session to the real id, every later flush wrote the placeholder row back.
Fixed by sharing the id (`Arc<Mutex<String>>`) instead of copying it.

Proof the test bites: the bug was reintroduced on purpose (`ae52464`) and CI went
red, then the fix restored (`3503a27`) and CI went green. Run `49104510578`,
6/6, Rust **341**, Kotlin **38**.

**On the phone:** use *Remove stored session rows* (two taps, it names the rows)
to delete the `local-default` debris — keep `6137268747`.

### F10 — The round trip exists, and it measures bytes

`SessionHandle::verify_upload_round_trip` seals nothing itself: it takes the
sealed file, drives the parts to Telegram, reads the posted document back with
`iter_download`, hashes the received bytes and compares them with the digest the
caller computed over the file on disk. It returns both digests, both byte counts
and the message id, so the screen can show a measurement instead of a verdict.

Diagnostics has one new button, "Test upload + download (live)". It needs a chosen
channel (the picker) and a live session; without either it says so in one sentence
rather than failing silently.

**Unverified on purpose:** nobody has pressed it yet. Until the phone shows matching
digests, "the upload works" remains unsaid. Run `49108290324` — 6/6 green,
Rust **341**, Kotlin **38 → 47**.

### F10 — The channel picker is wired

Signed in → **Choose upload channel** → the list Telegram returns, as buttons.
The choice is held in memory (`CoreBridge.uploadTarget`) because an `access_hash`
is bound to the session that obtained it; persisting it would break confusingly
after a re-login.

Three states, not two: `NotAsked` / `Failed(reason)` / `Loaded(list)`. A screen
branching only on `isEmpty()` cannot tell "no channels" from "Telegram refused" —
the same ambiguity as `0 session(s)` in D-040.

Run `49100566654` · 6/6 · Rust **340** · Kotlin **38**.
**The list has still never been fetched from Telegram.**

### F10 — An upload target can now be chosen

A `PostTarget` needs `(channel_id, access_hash)` and **neither can be invented**:
Telegram issues both. Nothing here could obtain them, so no live upload was
possible at all — the F8c upload path was complete but unreachable.

Added: `SessionHandle::list_channels()` → `Vec<ChannelChoice{channel_id,
access_hash, title}>`, read-only, channels only, bounded to 200 dialogs.

Run `49093305918` · 6/6 · Rust **340** · Kotlin **33**.
**Not on the device yet:** the list has never been fetched from Telegram.

### Cold start restores the session `[PERANGKAT]`

App closed completely (removed from the background stack) and reopened:

```
Signed in — Account 6137268747 is connected.
```

No code, no number, no password. The sealed row was read, unsealed with the
Keystore key, and the client came up authorized. This closes the last unknown
about *local* session handling.

**Fixed in the same run:** the signed-in screen still showed a greyed
**Continue** — the form's field was hidden but its button was not. Run
`49089994661`, Rust **340**, Kotlin **33**.

**What is still unproven: everything that touches the network.** No byte has been
sent to or fetched from Telegram yet.

### The real account id, confirmed on the device `[PERANGKAT]`

```
Stored session rows: 6137268747      (was: local-default)
```

All five self-tests still pass after the re-seal — a re-seal that corrupted the
session would otherwise stay hidden until the next login.

**Gap closed:** the launch path used to adopt a stored id only when exactly one
non-placeholder id existed. A device holding both `local-default` **and** a real
id (the state between D-046 and D-048) fell through it and opened the debris.
The choice is now a pure function, `SessionChoice` — `Fresh` / `Open(id)` /
`Refuse(reason)` — with six tests, so it refuses rather than guesses.

Run `49088798389` · 6/6 · Rust **340** · Kotlin **33** (+6).

### The session now takes the real account id

A session used to be stored as `local-default` because the id is chosen *before*
login. The obvious fix — rename the row — **cannot work**: the account id is the
AAD of the sealed frame, so moved bytes fail authentication (a test proves it).
The fix re-seals the live snapshot under the real id, then drops the old row
(`SessionVault::restash` → `SessionHandle::adopt_account_id`).

At launch, if exactly one stored id is not the placeholder, it is adopted back, so
a restored session is found instead of re-created.

Run `49086694357` · 6/6 · Rust **340** (+5) · Kotlin **27**.
**Not on the device yet:** the phone's row is still `local-default` and becomes
the real id on the next sign-in with this build.

### Live sign-in works on a real account `[PERANGKAT]`

```
Signed in — Account 6137268747 is connected.
Rust core: ready — 0.1.0 · arm64 · bridge v1 · 1 session(s) · native: loaded
```

A real account, a real login, a sealed session on disk. This is the first device
evidence of the live path (D-044).

**Fixed in the same run** (run `49084522016`):

| Defect | Fix |
|---|---|
| cleanup label called a live session "debris" | wording now says removing one signs that account out |
| one tap deleted a session | two taps; the second label is `Confirm: delete N session(s)` |
| every cold start demanded a login again | `LoginScreen` restores the stored session on launch |

**Known design flaw, not fixed:** the stored row's id is `local-default`, not the
Telegram account id — `open_session_at` takes the id before login, when it is not
known yet. A second account would collide. Fixing it needs a migration (D-047).

### D-040 confirmed — and it deleted a real session

Device evidence, two screenshots, ordered by the clock:

| Time | Count | Event |
|---|---|---|
| 14:39 | **1 session(s)** | `Removed 1 row(s)` — the cleanup button works |
| 14:40 | **0 session(s)** | the row is gone; the count is honest |

**The cleanup button is confirmed working** (`forgetSession` → `Removed 1`), so
D-040 is closed on the device. But the row it removed was a **real signed-in
session**: a live sign-in writes exactly one row, and the button's label
("not a real login") was written when that was still true. It is not true since
D-044. **The session must be created again by signing in on the phone.**

Also re-confirmed on the device: TGCE 4 records / 200,650 B sealed / 65,552 B for
a 512 B range; recovery 65,536 B; HTTP mp4 307,200 B with two matching ranges;
decrypt 96 records / 6,291,456 B matching. Ports differ per run (40863, 42063) —
ephemeral, as designed.

### F9 — Real sign-in wired to the screen, and an installable APK

**Where to get it:** Actions → the newest green run → artifact
`tg-cloud-debug-arm64`. **Install it directly** — no uninstall needed: the build
carries `applicationIdSuffix = ".agent"` so its package is
`app.tgcloud.drive.agent` (proven from the APK with `aapt2`), which installs
*beside* the old app. Uninstalling the old app would delete the Telegram
session, which is why side-by-side is the default.

*Why not overwrite in place:* each GitHub runner signs with a **fresh** debug
keystore, so the certificate changes per run (`e728e25e…` → `012aa8db…` →
`53836035…`) and Android refuses the update. Committing a keystore would mean
committing a signing key to a public repository. D-045.

### F9 — Real sign-in wired to the screen

The login screen performs the real flow now: `checkPhone` → `ensureSession` →
`requestLoginCode` → `submitLoginCode` → (`submitPassword`). The old sentence
"needs the live connection" is gone because the connection is wired.

**Credentials are a build input, never repository content.** `api_hash` is a
credential and this repository is public:

| | |
|---|---|
| Source | `BuildConfig.TG_API_ID` / `TG_API_HASH` from environment at build time |
| Defaults | `0` / `""` — no real value, no fallback |
| CI | repository secrets `TG_API_ID`, `TG_API_HASH` |
| Without them | the screen **refuses** with one sentence and makes **no** network call |
| Password | cleared on every terminal outcome, never kept in UI state |
| Errors | results, not exceptions; the raw RPC name never reaches the user |

Run **`49072108833`** · 6/6 · Rust **335** · Kotlin **26** (was 23) · APK
**24,632,618 B**.

**To actually sign in**, two repository secrets must exist (a human action —
the values are credentials and must not pass through chat):

```bash
gh secret set TG_API_ID   --repo akunaiku2-ux/RustTDSikikAAAA   # numeric id
gh secret set TG_API_HASH --repo akunaiku2-ux/RustTDSikikAAAA   # 32 hex chars
```

Then a CI run produces an APK that can log in. **Nothing in this phase has
contacted Telegram**: with no secrets, the tested behaviour is the refusal.

### F8c — The live upload path

`SessionHandle::upload_file` is the first code here that can send bytes to
Telegram. It **reuses** `tg_transfer::upload` rather than re-implementing it, so
the part boundaries, retry policy and source verification that F8a tested with a
fake are the same code that would run against the network.

| Contract | Detail |
|---|---|
| Manifest in, manifest out | `""` starts fresh; a previous manifest resumes |
| Resume verified | `source_still_matches` before any byte is sent |
| Bounded batches | `max_parts` per call, so a 3,800-part file can pause |
| Errors keep ids | a failure returns the manifest's true status, not a reset |
| Retryable ≠ fatal | `fatal` is explicit; a flood wait is never marked failed |

Run **`49067613627`** · Rust **335** · `tg_ffi` **49** · Kotlin **23** · APK
**24,632,618 B**.

**Not proven on a device.** This has never run against a real account: login is
still unfinished, so there is nothing to send *as*. The honest summary is **the
upload code exists and is tested; nothing has been uploaded.**

### F8b — Whole-file decrypt (the download side)

Before this phase a large file could be **uploaded** in parts and **streamed**
over HTTP, but there was no way to write it back to disk: the only whole-file
path read the entire blob into memory with a hard 256 MiB cap. For the files
this project exists for, "you can get it back" was false.

`tg_crypto::decrypt_file` streams window by window:

| Property | How | Test |
|---|---|---|
| Bounded memory | one 4 MiB window at a time | a 64 MB file decrypts |
| Atomic output | write `<out>.part`, rename on success | failure leaves no output |
| Verified output | plaintext hashed while written, mismatch **deletes** | digest mismatch |
| Suspends on any window size | 1 B … 1 MB windows give identical bytes | 4 window sizes |
| Truncation is an error | short ciphertext never yields a short file | truncated blob |

Exposed as `sealed_facts` (no key) and `decrypt_file_to_path`, plus a **Test
whole-file decrypt** button that seals 6 MB — more than one window — and compares
the bytes.

Run **`49024582672`** · `tg_crypto` **58** tests (was 47) · Rust **331**; run
**`49025251530`** 6/6 with the device button · APK **23,651,274 B**.

**Not wired:** nothing downloads from Telegram yet. The sealed file on disk is
the input; fetching it needs a live session.

### F8a — Resumable uploader (the missing orchestrator)

`tg_transfer::upload` connects the three pieces that existed separately: the
TGCE container may seal a file, the manifest (D-036) may describe its parts, and
`TgClientAsync` may upload one — but nothing drove them in order and survived an
interruption.

| Piece | Behaviour | Tests |
|---|---|---|
| `plan_upload` | two-pass read → whole + per-part digests, normalised manifest | 3 |
| `drive` | uploads pending parts, marks only on a message id, never skips | 7 |
| `drive_to_completion` | sleeps flood waits (capped), bounded transient retries, immediate stop on permanent/auth | 3 |
| `source_still_matches` | refuses to resume a file that changed | 1 |
| resume round trip | manifest → JSON → back → continues at the right index | 2 |
| boundaries | zero-byte file, 100% cap, already-complete makes no calls | 3 |

**A real bug found:** `mark_uploaded` silently overwrote an existing message id,
and a test asserted that as correct. Overwriting orphans the message that
actually holds the bytes and hides a double upload. Now idempotent for the same
id, a typed error for a different one (D-041).

Run **`49012552507`** · 6/6 success · Rust **320** · `tg_transfer` **41** · Kotlin
**23** · APK 23,635,914 B.

**Not wired yet:** `SessionHandle::upload_file` — the live path that builds a
`GrammersClient` and needs a real login. Until that exists, nothing here talks to
Telegram, which is why every branch above is testable in CI.

### F7.3 — Third device run: all four self-tests pass; a probe wrote a fake session

**`[HASIL-PERANGKAT]`** 2026-12-13: the core loads and every self-test works on
the phone. Recorded results (screenshot, run of tag `device-fix-2`):

| Self-test | Result on device |
|---|---|
| Sealed session storage | `OK (Keystore key)` |
| File encryption (TGCE) | `4 records, 200650 B sealed, 65552 B read for 512 B — matches` |
| Recovery bundle | `1 object, 65536 B recovered — matches original` |
| Range streaming (HTTP) | `video/mp4, port 46283, 307200 B, two ranges match` |

This is the first **`[HASIL-PERANGKAT]`** evidence that TGCE encryption, the
Keystore seal key, recovery bundles and HTTP range streaming all work on real
Android hardware, not just in CI.

**One thing on that screen was wrong:** `1 session(s)` before any login. The
"Test encrypted session storage" button wrote a default snapshot into the app's
**real** database (**D-040**). Fixed: the probe uses a scratch database and
deletes it; new `stored_account_ids` / `forget_session` exports let a device
remove the junk row; regression tests assert a probe leaves the user's database
untouched.

Run **`49009304221`** · 6/6 success (bootstrap job skipped: rerun dispatches as
`workflow_dispatch`) · Rust **301** · Kotlin **23** · APK **23,635,914 B**.

### F7.2 — Second device run: JNA packaged as the desktop jar

**`[HASIL-PERANGKAT]`** 2026-12-13: D-038's build no longer crashed on
**Continue** — it showed *"Rust core is not loaded"* instead — but
**Diagnostics & self-tests** force-closed.

Two bugs, one root cause (**D-039**). `jna` was resolved as the **desktop JAR**,
so the APK contained `com/sun/jna/{darwin,win32,aix}/…` and **no
`lib/arm64-v8a/libjnidispatch.so`**. `System.loadLibrary("tg_ffi")` succeeded;
the first generated call then failed with `UnsatisfiedLinkError` — an `Error`.
`checkPhone` caught `Throwable` (red message, no crash); `coreStatus` caught only
`Exception` (process death).

Fixed: `jna@aar`; all 16 bridge call sites catch `Throwable` and record the
class name; `nativeLoaded` drops on a link error; `guardedStep` protects every
self-test; the raw `loadError` is shown on screen; and **apk-verify now hard-fails
if `libjnidispatch.so` is missing or desktop JNA natives are present**.

Run **`49005150278`** · **6/6 success** · APK **23,609,930 B** · Kotlin **23**
tests (4 new). Device verification still `[BELUM-DIVERIFIKASI]`.

### F7.1 — First real-device run: one crash found and fixed

**`[HASIL-PERANGKAT]`** 2026-12-11: CI debug APK installed on the user's phone.
It opened, accepted typed input, and **force-closed on the first "Continue"**.
No logcat was available, so nothing beyond "it crashed" was known.

Cause and fix are recorded in **D-038**: the first tap loaded the native library
on the UI thread inside a Compose click handler. Fixed by loading in
`Application.onCreate`, making the login step `suspend` on `Dispatchers.IO`,
catching `Throwable` at the bridge functions, adding a crash-to-file handler
with an on-screen viewer, and adding a **Diagnostics & self-tests** button so
the working screens are reachable without a completed login.

Run **`49001476171`** · **6/6 success** · APK **24,144,795 B**.
Verification of the fix is `[BELUM-DIVERIFIKASI]` until the same device test is
repeated.

### F7 — Streaming + big-file transfer · **IN PROGRESS**

Run **`48946596896` · 6/6 success** · commit `792f29e`.

Measured `[HASIL-CI]`:
- Rust tests **299** (from 235): `tg-stream` **40** new (was 1),
  `tg-crypto` **+8** (`seek`), `tg-ffi` **+6** (`streaming`),
  `tg-transfer` **+11** (`manifest`). `test-summary.log`, run 48946596896.
- Kotlin JVM tests **19** (unchanged).
- APK **24,144,771 B** (from 24,042,755; **+102,016 B** for the HTTP server,
  range parser and stream token). Still far inside the 40 MiB budget.

Landed `[HASIL-CI]`:
1. **Seekable range decryption** (`tg-crypto::seek`): `decrypt_range` over any
   `Read + Seek`. A 1 KiB read out of a 4 MiB object pulls the header and at
   most two 64 KiB records — asserted by a counting reader, not assumed. The
   AAD is computed from the **header bytes as stored**, not from a
   re-serialisation; a test rewrites the JSON with different whitespace and
   proves the file is rejected.
2. **HTTP `Range` parser** (`tg-stream::range`): 11 tests over the awkward
   cases — suffix ranges, clamped ends, an inverted range, `u64::MAX`,
   multi-range ignored rather than half-served, garbage tolerated. Three
   outcomes only: `200`, `206`, or `416` with the true size so a player can
   recover from a stale seek.
3. **Loopback server** (`tg-stream::{http,server,token}`): hand-written
   HTTP/1.1, `GET`/`HEAD`, one request per connection, 8 KiB header cap.
   Binds `127.0.0.1:0` and every path carries a 32-byte random **capability
   token** compared in constant time — loopback alone is reachable by every app
   on the device, so a token is the boundary, not the interface.
4. **`StreamHandle` over the bridge**: `openStream(sealedPath, name, keys)` →
   URL + port + content type, `shutdown()` idempotent. Bind happens before the
   call returns, so a failure is a typed error rather than a URL that 400s.
5. **Part manifests** (`tg-transfer::manifest`): content-addressed parts —
   `sha256` per part plus a whole-file digest, contiguous-coverage validation,
   `pending`/`uploaded_bytes`/`mark_uploaded`, and `source_matches` so a resume
   cannot splice two different files. 11 tests including the exact-multiple,
   one-byte and zero-byte boundaries.
6. **On-device streaming self-test**: seal 300 KB → serve → two real HTTP range
   requests through `HttpURLConnection` → compare bytes.

**Not done in F7 (explicit):**
- The uploader still does not *call* the manifest or `encrypt_file`; the
  transfer engine is the next piece. Nothing claims files are encrypted yet.
- No media-player integration (`MediaPlayer`/VLC intent) — the URL exists and
  works, but no screen opens a player with it.
- No HTTP keep-alive, no cache between ranges: every seek re-opens the file and
  re-parses the header. Correct, measured, and slower than it needs to be.
- `Range` with multiple ranges is ignored (full `200`), which is legal but
  means a client asking for several ranges gets more bytes than it wanted.

## Next steps

1. F7 remainder: wire `encrypt_file` + the part manifest into an uploader that
   can resume, and open the streaming URL in an actual player.
2. Then the operator surface (queue screen, pause/resume/cancel) on top of
   `tg-transfer`'s state machine.
3. F5/F6 device verification (`DEVICE_TEST_PLAN.md` rows 1, 19–22) — everything
   device-level is still `[BELUM-DIVERIFIKASI]`.
4. F5 remainder (optional cleanup): `open_session_at` still opens a vault-key
   path that sign-in does not use.
