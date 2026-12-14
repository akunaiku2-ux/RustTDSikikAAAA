# DECISION LOG — TG Cloud

Format: `D-<id>` · date · decision · alternatives · evidence · consequences.
Anything that changes a locked prompt default gets an entry here.

---

## D-001 · Project license = Apache-2.0
**Date:** 2026-12-11 · **Status:** active
Initial commit shipped an MIT `LICENSE`. The prompt default is Apache-2.0.
**Decision:** replace with Apache-2.0 (patent grant, matches reference
TeleDrive's license family, friendlier than MIT for this project).
`cargo-deny` allow-list includes MPL-2.0 for tooling deps (uniffi is MPL-2.0;
it is linked into the shipped binary, which MPL permits with attribution —
NOTICE lists it). **Evidence:** core/deny.toml license allow-list.

## D-002 · Toolchain pins
**Date:** 2026-12-11 · **Status:** active
- Rust `1.92` (`rust-toolchain.toml`), chosen as current stable line verified
  via the reference project Telegram-Drive (`Cargo.toml` rust 1.92 at pinned
  SHA) and considered current; raise only via Dependabot-style PR + CI.
- Gradle `9.7.0` — verified as a real Gradle release (`gradle/gradle` tag
  `v9.7.0`, published 2026-08-06) and used by the reference project TeleDrive's
  wrapper. Executed without a committed wrapper jar via
  `gradle/actions/setup-gradle` `gradle-version` input (no binaries committed;
  the action verifies the distribution against its published SHA-256).
- JDK 21 (Temurin) for Gradle; Java 17 source/target compatibility.
- AGP `9.4.1`, Compose BOM `2026.09.00`, material3 `1.5.0-alpha22`
  (Expressive components), kotlin compose plugin `2.4.20`, all verified from
  TeleDrive `gradle/libs.versions.toml` @ `ce2692ed` [TERVERIFIKASI-KODE].
- **AGP 9 note:** the Kotlin Android plugin is not applied in modules; AGP 9
  has built-in Kotlin support. If CI proves otherwise the fix is to add
  `org.jetbrains.kotlin.android` (falls back to the classic setup).

## D-003 · All third-party actions pinned to full commit SHA
**Date:** 2026-12-11 · **Status:** active
Verified via GitHub API (tag → commit SHA):

| Action | Tag | Commit |
|---|---|---|
| actions/checkout | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| actions/setup-java | v6.3.0 | `d1374f8ac74474200d16ef8ecee22c7ae7a51880` |
| actions/upload-artifact | v7.0.2 | `cf430e030ddbb5b0abf93d22962f4752f3646cd9` |
| actions/download-artifact | v8.0.2 | `9000827ccba6bdab643e8b6fd33ac0654aef8333` |
| dtolnay/rust-toolchain | v1 | `d915a31d3cb64096b97269d1c7dd6373c82e7d31` |
| Swatinem/rust-cache | v2.9.3 | `2201cc584a476d1b508be977bbe4b7d1c7a52e9c` |
| gradle/actions/setup-gradle | v6.4.1 | `7296c772c13d12d9871528814b51fb2143c138ef` |
| taiki-e/install-action | v2.90.11 | `073e1fd0bc889c9aee68dbaaa927cde1b5653a83` |

`gradle/actions` v6.5.0 was published 2026-12-11 (same day) — rejected by the
"≥14 days old" rule, pinned v6.4.1 instead. `taiki-e/install-action` v2.91.0
was published the same day for the same reason.

## D-004 · Crate dependency choices (provisional, spike-verified in F2)
**Date:** 2026-12-11 · **Status:** provisional
`serde/serde_json`, `thiserror`, `tracing`, `tokio` (tiny worker count),
`uuid`, `sha2`, `base64`, `rand`, `rusqlite` **0.44 bundled**, `proptest`,
`uniffi` **0.28.3** (MPL-2.0, `tokio` feature), `async-trait` 0.1.
Crypto crates (`chacha20poly1305`, `argon2`, `hkdf`, `zeroize`) are declared
but only wired in F6 after the encryption spec is written. Versions were
selected conservatively; the authoritative resolution happens when
`bootstrap-locks` writes `core/Cargo.lock` (first CI run) — then all builds use
`--locked`. `cargo-deny` is the license/advisory gate.

## D-005 · No Gradle wrapper jar in git
**Date:** 2026-12-11 · **Status:** active
Committing `gradle-wrapper.jar` (a binary) conflicts with the no-binaries rule.
**Chosen:** `gradle/actions/setup-gradle` with `gradle-version: 9.7.0`; the
action downloads the distribution and verifies its SHA-256
[verified from action source: `docs/setup-gradle.md` §"Build with a specific
Gradle version"]. Local developers may run `gradle wrapper` themselves — not a
build requirement (docs/BUILD.md).

## D-006 · minSdk 26, package `app.tgcloud.drive`, app name TG Cloud
**Date:** 2026-12-11 · **Status:** active (prompt defaults)
Rationale: TDLib/grammers and Media3 are comfortable at 26; reference TeleDrive
also uses minSdk 26 [TERVERIFIKASI-KODE: `android/build.gradle.kts` @ `ce2692ed`].
compileSdk/targetSdk 36 as running on the Ubuntu 24.04 runner image
(android-36 platform present [DARI-DOKUMENTASI: actions/runner-images
Ubuntu2404-Readme.md, read 2026-12-11]).

## D-007 · Release signing without committed keystore
**Date:** 2026-12-11 · **Status:** active
`release.yml` decodes `ANDROID_KEYSTORE_B64` only if present, exports env for
the Gradle step only, deletes it in an `always()` step, and labels the asset
`-NOT-FOR-UPDATE` when the secret is absent. Matches prompt §3.9.

## D-008 · CI lockfile strategy
**Date:** 2026-12-11 · **Status:** active
`bootstrap-locks` job (push to agent/arena/dev only, `contents: write`) runs
`cargo generate-lockfile` when `core/Cargo.lock` is missing and commits it as
`github-actions[bot]` with `[skip ci]`. All other jobs `--locked` when the file
exists. This avoids inventing a lockfile by hand (prompt §7.2).

## D-009 · F0 fakes vs real clients
**Date:** 2026-12-11 · **Status:** active
`tg-botpool` ships production scheduling logic with a `Clock` trait and a
`VirtualClock` for tests (FLOOD_WAIT honored exactly, never selecting cooling
bots, AIMD, circuit breaker). This is real code, not a stub. Telegram wire
client remains a trait until F3 (grammers vs TDLib decided in F2 spike).

## D-010 · License status of reference repos (compliance gate)
**Date:** 2026-12-11 · **Status:** active
- `Mahmud0808/TeleDrive` — Apache-2.0 (LICENSE present, 11350 bytes at pinned
  commit) → code may be studied; we still write our own implementation and
  attribute where ideas are adopted.
- `daveragos/telegrive`, `AKS-Labs/CloudGallery` — GPL-3.0 → **clean-room only**
  (behaviour documentation, no code copying).
- `tgdrive/teldrive`, `caamer20/Telegram-Drive` — no root license file found via
  API at the pinned commits → treat as **do-not-copy** until the license text is
  actually read. TDENC2 compatibility is **not** adopted; our own format.
- Consequence: all REA notes paraphrase behaviour; short quoted fragments only
  with `path:line` and license context (prompt §1.10).

---

## F2 SPIKE RESULTS — measured, not estimated

**Spike code:** `core/tg-spike` (a `publish = false` binary crate, never a
dependency of `tg-ffi`, therefore never shipped).
**Run:** https://github.com/akunaiku2-ux/RustTDSikikAAAA/actions/runs/48895807972
**Commit:** `54968f19d7cec5b1a59ed5b3293c567c496d7766` · **Conclusion:** success · job
`android debug apk (arm64-v8a)`.

### D-011 · Telegram client = **grammers 0.12.0** (DEFAULT LOCKED)

**Evidence `[HASIL-CI]` (aarch64-linux-android, NDK 29, release, opt-level=z,
lto=thin, strip=true):**

| Measurement | Value |
|---|---|
| Spike binary (full grammers stack linked: client, mtsender, session, mtproto, crypto, tl-types) | **483,296 bytes** |
| Shipped `libtg_ffi.so` in the same run (uniffi bridge only) | 613,032 bytes |
| Compile time for the grammers stack | 29.6 s (cold, release) |
| API surface proven to compile | `Client::new`, `SenderPool::new`, `MemorySession` |

The whole MTProto stack is **under 0.5 MB** on arm64 — decisively cheaper than
bundling TDLib, whose prebuilt aarch64 `libtdjson.so` is measured in tens of MB
and which requires a C++ build (telegrive had to ship a custom CI script for
it). Since we only need *storage operations* (upload parts, download ranges,
send/delete messages, manage channels), grammers' high-level API covers 100 % of
our surface as verified in the 0.12.0 docs:

- `Client::iter_download(&Downloadable)` — byte-range download iteration,
- `Client::upload_stream(&mut S, size, name)` / `upload_file(path)` — streamed
  upload with known size,
- `Client::send_message(peer, InputMessage)` — post a document to a channel,
- `Client::delete_messages(peer, &[i32])` — batch delete (≤100),
- `Client::iter_messages(peer)`, `get_messages_by_id`, `pin_message`,
  `get_pinned_message`, `iter_dialogs`,
- `Client::request_login_code(phone, api_hash)` / `sign_in` / `bot_sign_in` /
  `is_authorized` — user login **and** bot login (needed for the bot pool).

**Risk accepted and mitigated:** the upstream GitHub repo
`Lonami/grammers` is **archived** (2026-02-10) and development moved to
Codeberg (`codeberg.org/Lonami/grammers`); crates.io still ships 0.12.0
(published 2026-11-08, 236k+ downloads on the crate family). Mitigations:
1. **vendor at a pinned version** — `Cargo.lock` + `cargo vendor` in F3 so a
   future disappearance of the crate cannot break the build;
2. the `TgClient` trait in `tg-telegram` is the only place grammers types
   appear, so a swap to TDLib remains a one-crate change (Plan B);
3. `cargo deny` continues to monitor advisories for the whole tree.

**Plan B (recorded, not chosen):** TDLib via `tdlib-rs`/`td-json`, prebuilt
binaries only with **verified checksums**, size budget re-measured, and the
`TgClient` trait unchanged. Trigger for Plan B: a blocking grammers bug, a
Telegram layer incompatibility, or upstream abandonment making the vendored
tree unusable (e.g. a required TL layer).

### D-012 · Session storage = **our own `Session` impl on rusqlite**

`grammers-session 0.12.0`'s `SqliteSession` pulls **libsql** (its
`sqlite-storage` feature → `dep:libsql` + `dep:tokio`), which would add a second
SQLite implementation next to our `rusqlite` **bundled** store. Verified
`[TERVERIFIKASI-KODE]` from crates.io metadata for 0.12.0.

**Decision:** depend on `grammers-session` with
`default-features = false` (which is exactly what `grammers-client 0.12.0` does
itself — verified in its dependency list) and implement the `Session` trait over
our own SQLite connection, storing the session blob **encrypted**
(Keystore-wrapped key on the Kotlin side; see `docs/ENCRYPTION_SPEC.md`).

Consequences: one SQLite, one WAL, one backup story; session survives restarts;
no libsql build for Android. Cost: we must implement `Session` (dc options,
auth keys, peer cache, update state) — a contained, testable piece of work with
the trait's own contract as the spec.

### D-013 · Async runtime = tokio multi-thread, `worker_threads = 2..4`

Confirmed viable: grammers requires tokio (`rt`, `macros`); uniffi's `tokio`
feature drives async FFI on the same runtime. Keeping the pool small (2–4)
bounds battery/RAM on device (to be measured there, not here).

### D-014 · DB = **rusqlite 0.44 bundled** (spike outcome)

Chosen over `sqlx` because: (a) bundled SQLite compiles to aarch64 with the NDK
without a system SQLite, (b) no async/send complexity in a mobile app where the
DB is small and local, (c) one connection guarded by a dedicated blocking task,
(d) already green in CI (`tg-store` migrations test). `sqlx` would add
`sqlx-core` + `sqlx-macros` + a second async layer for no benefit here.
`[HASIL-CI]` the crate compiles for aarch64 in the same run that built the APK.

### D-015 · HTTP loopback = `axum`/`hyper` on 127.0.0.1 (F3)

Not part of the spike measurement: it is pure-Rust and small; it will be sized
when `tg-stream` lands. Default recorded in `docs/ARCHITECTURE.md`.

### D-016 · Torrent engine = `librqbit` (trial in F6)

Deferred: not measurable without code. Acceptance criteria when trialled:
compiles for aarch64, APK size delta < 5 MB, licence compatible (checked at that
time), and a clean shutdown path. If it fails, the fallback is “no torrent
support” documented in `docs/LIMITATIONS.md` rather than a size blow-out.

### D-017 · New supply-chain finding: 3 unmaintained crates in the uniffi tree

`cargo audit` in run `48895582148` reported **warnings** (not vulnerabilities):
`basic-toml 0.1.10` (RUSTSEC-2026-0374), `bincode 1.3.3` (RUSTSEC-2025-0141),
`paste 1.0.15` (RUSTSEC-2024-0436) — all pulled in by `uniffi_bindgen`
(build-time scaffolding), not by our runtime path.

Decision: keep `uniffi 0.28.3` for now (build-time only), record the finding
here, and re-evaluate at F4 when bindings are actually generated. If any of
these crates ends up in the **shipped** `.so` (verifiable with `cargo tree -e
features -i bincode` on the release build), upgrade uniffi or drop the
`uniffi_bindgen` feature. `cargo audit` failures remain non-blocking warnings
until F7, and that policy is written down rather than implied.

### D-018 · Session persistence design: own snapshot format, grammers types re-used

Implemented in `tg-telegram` (`seal`, `snapshot`, `session_bridge`, `vault`),
run `48903967361` / `48904612966`, `[HASIL-CI]` 67 tests in `tg-telegram`.

**Format (ours, not grammers'):** the stored row is a self-describing frame
`"TGSS" | ver u8 | nonce(24) | XChaCha20-Poly1305 ciphertext+tag`, with
AAD = `"tg-session:<account-id>"`. The plaintext is a versioned JSON
`SessionSnapshot { v, home_dc, dc_options, peers, updates_state }`.

Why our own frame instead of grammers' SQLite schema (5 tables):
- one row per account is atomic to write and atomic to replace — no torn
  multi-table state after a crash;
- the AAD binds a blob to an account, so a copied row cannot impersonate a
  login (tested: `another_account_cannot_open_the_blob`);
- a schema change in grammers cannot silently reinterpret our stored data.

Why the *types* are still grammers' (`grammers-session` feature `serde`,
verified present for `DcOption`/`PeerInfo`/`UpdatesState`/`PeerId`): a
hand-copied mirror would drift, and drift in an auth key or update state is
data loss.

**Write policy:** hot reads are served from an in-memory mirror (the trait
requires them to be cheap); mutations write back the whole snapshot with a
100 ms coalescing window, a failed write stays dirty and is retried, and
`Drop` flushes so shutdown never loses update state.

**Honest limitation:** the seal key is supplied by the caller today. Until the
Keystore wiring lands (F4) a caller could pass a weak key; that is recorded in
the module docs rather than implied to be safe.

### D-019 · Invocation error mapping is unit-tested against grammers' real shape

`InvocationError` is mapped (`tg-telegram::invocation`) and **never** leaks
past the `TgClient` boundary. Two grammers details that are easy to get wrong,
both now pinned by tests:
- `RpcError` **strips digits from the name** and puts them in `value`
  (`FLOOD_WAIT_31` → `name="FLOOD_WAIT"`, `value=Some(31)`). Parsing the raw
  string would lose the wait and retry too early.
- `transport 404` = no valid auth key → `Auth` (re-login), `429` = too many
  connections → `RateLimit` with a 60 s floor. Treating both as plain IO
  retries is what causes multi-hour flood loops.

Unclassified `4xx` defaults to `Permanent`: looping a malformed request is
worse than surfacing it once. Only `Transient` and `RateLimit` consume a retry
budget.

### D-020 · Reproducibility gap found and closed: the committed lock was stale

`[HASIL-CI]` the committed `core/Cargo.lock` had 209 packages and **zero**
`grammers`/`tg-spike` entries: `bootstrap-locks` only ran
`cargo generate-lockfile` when the file was *absent*, so the lock was never
refreshed after `tg-spike` was added. Every run resolved dependencies from the
environment instead of the repository — the builds were green but not
reproducible from the commit.

Fix: `bootstrap-locks` now always regenerates; `rust-check` warns when a
workspace crate is missing from the committed lock and hard-fails if
regeneration cannot produce it. After the fix the lock holds **286 packages**
including `tg-spike` and the 8 `grammers-*` crates.

### D-021 · New unmaintained crate: `chrono 0.4.46` (RUSTSEC-2026-0543)

Appeared in run `48901815770` (absent in `48898782171`). It is **not** in the
committed lock, i.e. it is resolved from the environment, which is exactly the
class of drift D-020 was about — the advisory is therefore recorded as
*conditionally* ours: it is real for the environments where CI resolves it and
must be re-checked once the refreshed lock is authoritative.
Status: non-blocking warning until F7, same policy as D-017, and it must be
re-verified with `cargo tree -i chrono` on a lock-only build before F7 exit.

### D-022 · Index sync: HLC + field-level LWW, and what a "conflict" actually is

Implemented in `tg-index` (`hlc`, `oplog`), `[HASIL-CI]` run `48907403928`
(6/6 jobs, `tg-index` = 30 tests: 11 HLC, 17 oplog, 2 integration).

**Clock:** `(ms: u48, counter: u16, device: u64)` — total order is
`(ms, counter, device)`. `tick()` follows physical time while it advances and
falls back to the counter when it does not (frozen clock, NTP jump backwards,
timezone change); a full counter borrows the next millisecond instead of
stalling. `observe()` keeps the local clock strictly ahead of anything seen,
which is what preserves causality across devices. Property-tested: 5,000
random wall-clock jumps (including backwards) never produce a non-monotonic
stamp; range exhaustion is an error, never a wrap.

**State:** per-field LWW. Two devices renaming *different* fields of one file
must both survive; only same-field cross-device writes are conflict candidates.

**What counts as a conflict (learned the hard way — 5 tests failed first):**
1. Overwriting a value established by `create` is **not** a conflict, it is
   ordinary editing.
2. A `create` that arrives **late** is not a conflict either: it only fills
   fields that are still empty, so it cannot clobber a rename that happened
   earlier in HLC order. (The first implementation reported it and produced a
   bogus conflict on every fresh device.)
3. A delete shadows only fields it is actually **newer** than; a delete cannot
   "shadow" a rename that won after it.
4. Delete-wins discards concurrent edits — that is the spec's choice — so the
   discarded value is reported with its stamp and value, never just dropped.

**Honest limitation (documented in the module, not hidden):** the *state* is
order-independent and idempotent (property-tested over shuffled replays and a
120-op storm from 3 devices), but the *conflict list* is best-effort and can
differ between devices depending on what each actually saw. Two devices can
converge to identical files while reporting different counts.

**Rejected:** `chrono`/`jiff` timestamps for ordering. A phone clock is not a
consensus mechanism; HLC is ~120 lines and testable, and the property tests
above are the evidence.

### D-023 · Where `tg-index` stops on purpose

`tg-index` is pure: no SQLite, no network, no clock of its own. Persistence
(the log rows in `tg-store`), fsck against the channel, and the merge UI are
deliberately **not** here yet. This keeps the merge rules testable on any host
and keeps `tg-store` free of sync logic. Next F3 steps listed in
`docs/STATUS.md`.

### D-024 · Live grammers adapter landed and *measured* in the APK

`[HASIL-CI]` run `48910399106` (6/6 jobs, APK verify passed). `tg-telegram` now
depends on `grammers-client 0.12` and `tg-ffi` depends on `tg-telegram`, so the
adapter is genuinely linked into the shipped `.so` — not dead code that the
linker drops.

**Measured cost of shipping the real MTProto stack (aarch64, release, lto=thin,
opt-level=z, strip):**

| Artifact | Before | After | Delta |
|---|---|---|---|
| `libtg_ffi.so` | 633,840 B | **844,424 B** | **+210,584 B (+206 KiB)** |
| APK | 20,778,545 B | **20,989,129 B** | +210,584 B |
| F2 spike (grammers alone) | 483,296 B | — | — |

So the whole live client costs **206 KiB** on top of the bridge. That is the
number D-011 promised to deliver and it is now measured end-to-end rather than
estimated.

**What the adapter does:** `upload_stream` → `send_message(..document(..))`
returns the real message id; `iter_download` with `chunk_size`/`skip_chunks`
for exact ranges; `delete_messages` split into batches of 100.

**Design choices with reasons:**
* Our own `RemoteDocument` implements `Downloadable` instead of reconstructing
  a grammers `Document` from a message. The trait only needs an
  `InputFileLocation`; reconstructing grammers internals would have meant
  guessing constructors, which is exactly the failure mode I hit earlier in
  this session.
* The async surface is a separate `TgClientAsync` trait. `TgClient` is
  synchronous and cannot express these calls, and calling `block_on` inside a
  Tokio worker would deadlock on device. The async trait is what transfer code
  should use from now on; `TgClient` remains for synchronous fakes.
* Transport `BadStatus(404|429)` is classified correctly in the pure
  classifier, but `grammers-client` does not re-export
  `sender::transport::Error`, so the enum-level bridge maps `Transport` to
  plain I/O. Honest gap: a 404 arriving as `Transport` is treated as
  transient until we either use the type through `grammers-mtsender` directly
  or grammers re-exports it. Recorded, not hidden.

**Still unproven:** no live Telegram connection was ever made from CI (no
account, no API id). Every network path above is exercised only for
*compilation* and for its pure planning half.

### D-025 · TEMPORARY bridge probes must be removed before F4

To force the linker to keep the adapter, `tg-ffi` gained two exported
functions: `probe_range_plan` and `probe_classify_message`. They are labeled
TEMPORARY in the source. They must be replaced by the real F4 API surface
(session status, upload job control) or deleted before F4 exits; leaving them
would put dead surface in the shipped Kotlin bindings.

### D-026 · F4 API surface replaces the F3 probes (closes D-025)

`core/tg-ffi/src/api.rs` is now the entire Kotlin-visible contract. The two
TEMPORARY probes are gone; their computation survives under real names
(`range_plan`, `classify_telegram_error`). The surface is deliberately small
and testable without a device:

| Export | Kind | Returns |
|---|---|---|
| `ping` | async | `u32` bridge ABI |
| `core_status` | async | `CoreStatus { bridge_version, core_version, arm64, stored_sessions }` |
| `range_plan(offset, length, file_size)` | async | `RangePlanDto` |
| `classify_telegram_error(code, name, value)` | async | `ClassificationDto` |
| `default_config_json` | async | JSON of non-secret defaults |
| `parse_config_json(json)` | sync | `AppConfigDto` or `InvalidConfiguration` |
| `validate_part(name, size)` | sync | `()` or `InvalidArgument` |

Rules encoded in the module and enforced by tests:
* **No secret ever crosses the bridge in a return value** — `CoreStatus` carries
  a session *count*, never bytes.
* **No panics cross the bridge** — every fallible call returns a typed
  `BridgeException` with a `reason`.
* `stored_sessions` is `0` until the store is wired (F4.5), rather than a
  plausible-looking fake.

Three implementation traps were hit and are now documented in code comments:
1. UniFFI 0.28.3 generates `override val message` for field-carrying error
   variants → the payload field **must not** be called `message`; ours is
   `reason`.
2. `#[export(async_runtime = "tokio")]` on a **synchronous** `fn` is a compile
   error ("Function not async"); the two sync exports carry a bare `#[export]`.
3. Exports must exist **once** in the crate: a leftover copy in `lib.rs` fails
   the whole build with "symbol `UNIFFI_META_TG_FFI_FUNC_*` is already defined".

### D-027 · Kotlin bindings are generated from the shipped cdylib, in CI

The app compiles against bindings that did not exist in the repository before
F4. Decision: **generate, never hand-write, never commit**.

* `core/tg-uniffi-bindgen` is a workspace binary crate pinned to the same
  `uniffi` version as `tg-ffi` (`workspace = true`). A version skew would pass
  compilation and fail at runtime with "UniFFI API checksum mismatch".
* `scripts/gen-kotlin-bindings.sh` builds a **host** cdylib and runs
  `uniffi-bindgen generate --library` in library mode, so the bindings describe
  the metadata actually compiled into the scaffolding. The arm64-v8a .so that
  ships exposes identical symbols.
* Output lands in `android/core-bridge/.../bridge/ffi/tg_ffi.kt` and is
  **gitignored**: CI regenerates it before Gradle runs (debug and release
  workflows both call the script). The script asserts the package name and
  `cdylib_name = "tg_ffi"`, which is what `CoreBridge` loads.
* `uniffi.toml` fixes `package_name = "app.tgcloud.drive.bridge.ffi"`, so the
  generated package is stable and reviewable.

**Kotlin-side pitfalls that compile silently but misbehave** (now guarded by
fully-qualified calls + comments in `CoreBridge.kt`):
* A member function shadows a same-named top-level import, so
  `coreStatus()` inside `CoreBridge.coreStatus()` would recurse forever. All
  FFI calls are written as `app.tgcloud.drive.bridge.ffi.<fn>(...)`.
* UniFFI renames an error `XxxError` to `XxxException` on the Kotlin side, and
  maps Rust `u32` to `UInt` — both caught by real compiles, not by review.

Evidence: run `48921492178` — 6/6 jobs green, APK **21,072,243 B**, bindgen
produced `tg_ffi.kt` (59,274 B) and `:app:testDebugUnitTest` ran the JVM tests
for the status line (`CoreStatusTextTest`).

### D-028 · The session count is read from the real database, and errors stay visible

`core_status_at(db_path)` (F4.5) reports how many accounts have a sealed
session in the app database. Design points that were decided here:

* **Kotlin chooses the path, Rust does not guess one.** `CoreBridge.initialize`
  passes `context.filesDir/tgcloud.db`, so the file lives where Android's
  backup/clear-data rules apply. `core_status()` (no path) still exists and
  reports `0`; it is not given a silent default location.
* **"0 sessions" and "database unreadable" are different answers.** Opening a
  missing/unwritable database returns `BridgeException.Storage`; an empty path
  returns `InvalidArgument`. The UI never prints a zero it did not read.
* Only a **count** is returned: no session bytes, account ids or keys.
* `tg-ffi` now depends on `tg-store` (and `rusqlite` for the `Connection` type
  in a signature), so the shipped `.so` links the bundled SQLite.

Measured: APK **21,072,243 → 22,240,667 B** (+1,168,424 B ≈ **+1.11 MiB**) —
still 17.7 MB below the 40 MiB debug budget. Run `48923984666` 6/6 green;
tests `stored_session_count_is_real_and_zero_on_a_fresh_database` and
`a_bad_database_path_is_an_error_not_a_zero_count` cover both halves, including
a real row written through `SessionStore::put` and re-read through the bridge.

Kotlin trap recorded: UniFFI generates `BridgeException` as a **sealed value
class object**, so `catch (e: BridgeException)` does not compile; the wrapper
catches `Exception` (the generated `@Throws` already narrows the contract).

### D-029 · Login flow: rules in Rust, steps in Kotlin, and no fake progress

F5 starts with the login path (phone → code → 2FA). The split is the same one
used everywhere else: **decisions in Rust, rendering in Kotlin**.

`core/tg-telegram/src/login.rs`
* `validate_phone` normalises to E.164 (`+<digits>`, 6–15 digits). It accepts
  the shapes people actually paste (spaces, dashes, brackets) and **consumes**
  the ITU `00` prefix, so `0062…` and `+62…` are the same number. It refuses a
  national number instead of guessing a country code — a wrong guess would send
  someone else's code to a stranger's phone.
* `normalize_code` trims formatting but only accepts 5–7 digits, so a pasted
  phone number fails before a network round trip.
* `validate_password` rejects only the empty string (a UI bug); it does not
  judge password strength, because Telegram accepts whatever the user set.
* `LoginSession` enforces step order by construction: `submit_code` without a
  prior `request_code` is a typed `LoginFailure`, never a panic. After a failed
  2FA attempt the **fresh** `PasswordToken` is kept, because Telegram rotates
  the SRP salts and the old token can never succeed.
* Every failure maps onto the existing `ErrorKind` vocabulary
  (`transient|rate-limit|permanent|auth`), so retry policy is unchanged.

Bridge (`core/tg-ffi/src/api.rs`): `check_phone` and `check_login_code` return
an `InputCheck { ok, normalized, reason }`. A rejected value returns
`normalized = ""` and a reason that **never echoes the input** (tested), so the
UI cannot accidentally present unvalidated text as if it were canonical.

Kotlin (`ui/LoginScreen.kt`): a plain `LoginUi` data class + `advanceLogin`
function, unit-tested on the JVM. **Deliberate limitation, surfaced in the UI
text itself:** the network steps (`request_login_code`, `sign_in`,
`check_password`) are compiled and type-checked against grammers 0.12 but are
not yet driven from Kotlin, so the screen says "needs the live connection (not
wired yet)" rather than faking a "code sent". A fake success here would be the
single most misleading thing this app could show.

grammers 0.12 facts established by reading the pinned docs (not guessed):
`SignInError`, `LoginToken` and `PasswordToken` live in
`grammers_client::client`, not the crate root; `InvocationError::Dropped` and
`::Authentication` are tuple variants; `PasswordToken::hint()` is the only
safe field to display.

Evidence: run `48926280206` — 6/6 green, `tg-telegram` **84 tests** (login +6),
APK **22,265,371 B**; `:app:testDebugUnitTest` runs the 10 JVM tests.

### D-030 · The session runtime lives in Rust; the bridge is synchronous

The live client must stay wired for the whole app session, which means
something has to keep polling `SenderPoolRunner`. Two options were evaluated:

| Option | Verdict |
|---|---|
| Export an async function that drives the runner | **Rejected.** UniFFI requires exported futures to be `Send + 'static`; its `tokio` integration wraps them in `async_compat::Compat`, which only resolves when the polling thread is a tokio thread. Kotlin's dispatcher is not. The failure would be a device-only hang with no CI signal. |
| Rust owns a `tokio::runtime` and exports **sync** functions | **Chosen.** Kotlin calls from `Dispatchers.IO`; the UI thread never blocks; CI can compile and test everything. |

Consequences that are now encoded, not remembered:
* `SessionHandle` (UniFFI object) owns the runtime, the `DbSession` and the
  login driver. The runtime is built **before** the runner is spawned and is
  never dropped early — dropping it kills the runner and every later call
  blocks forever. There is a comment at that exact line because it is the
  easiest mistake in the file.
* Teardown is `shutdown()`, not `close()`: UniFFI generates its own `close()`
  for every object, and a second one is a Kotlin "conflicting overloads"
  error. `shutdown` is idempotent and flushes pending session writes first.
* Calls after `shutdown` return `InvalidArgument { "session is closed" }`, never
  a panic.
* `SessionKeys { api_id, api_hash, seal_key }` is the only secret input. Its
  `Debug` prints the id and key **length** only (tested), and nothing ever
  returns it.
* The account id comes from `user.raw.id()` — the `User` that
  `sign_in`/`check_password` already return. No extra network round trip, and
  an authorisation that yields no id is an **error**: an empty key would merge
  two accounts into one database row.
* No `Drop` impl on `SessionKeys`: UniFFI lifts records through `Clone` and
  rejects manual-`Drop` types in that position. The bytes are short-lived
  (copied into the vault's `SealKey`), which is the property that matters.

Object types bring generated code the crate did not need before: the cleaner
requires `androidx.annotation` (added to `core-bridge`). This only appears once
the bridge exposes an object — a plain function API never triggers it.

**Proven by CI, not by a phone:** the vault round trip (`seal → store →
load → compare`) runs against a real SQLite file in `tg-ffi` tests, and a
**wrong key reported as `unsealed: false`, not as "no session"** — the
distinction that keeps a corrupt row from looking like a fresh install.
Device-only work remains the Keystore wrap itself (`docs/ENCRYPTION_SPEC.md`),
which is wired in F6.

## D-031 · Content key wrapped per slot, never derived from the passphrase
**Date:** 2026-12-11 · **Status:** active · **Phase:** F6

**Decision:** each sealed object gets a **random 32-byte content key**. Every
secret (vault key, passphrase) enters through a *slot* that wraps that key:

```text
slot KEK = HKDF-SHA256(vault_key, salt)            # cheap, vault slot
         | Argon2id(passphrase, salt, 64MiB/3/4)   # slow, passphrase slot
wrapped  = AES-256-GCM(KEK, content_key, aad="tgce-slot|v1"||kind)
record   = XChaCha20-Poly1305(content_key, prefix||index, aad=header-bound)
```

**Why not derive the content key straight from the passphrase?** Then every
object would need an Argon2id run (64 MiB, ~0.3 s on a mid-range phone) at
every read, including every 64 KiB window of a streaming read. Adding a
passphrase later would also mean re-encrypting the file. With slot wrapping,
adding or dropping a secret is a header rewrite, and the per-record path is a
single AEAD call.

**Consequences, accepted:**
* The header must carry the KDF parameters, so they are attacker-visible and
  attacker-editable. Both the header copy and the blob copy are checked against
  each other, and the GCM tag covers the salt and kind; a changed parameter
  therefore fails rather than quietly lowering the work factor.
* AES-GCM for wrapping and XChaCha20 for records means two AEADs in the
  dependency tree. `aes-gcm` needs the `aes` cargo feature explicitly —
  `default-features = false` alone yields `AesGcm` without the AES backend and
  fails at compile time with "no `Aes256Gcm` in the root". Cost of that
  mistake: one red CI run.
* 89-byte slots add ~120 hex characters per slot to a JSON header. Irrelevant
  next to a 1 MiB record, but it does make the header human-readable — a
  deliberate trade (debuggability) that the spec records.

## D-032 · Seal key = HMAC(Keystore key, fixed label), not a wrapped random key
**Date:** 2026-12-11 · **Status:** active · **Phase:** F6

**Decision:** `KeystoreKeys` generates an `HmacSHA256` key inside
`AndroidKeyStore` and derives the 32-byte Rust seal key as
`HMAC(key, "tgcloud/session-seal/v1")`.

**Alternatives rejected:**
* *Generate 32 random bytes in Kotlin and wrap them with a Keystore AES key.*
  Requires storing the wrapped blob somewhere (a file or SharedPreferences)
  and handling "blob exists but key was invalidated" — a second failure mode
  for no benefit.
* *Reuse a constant or a build-time key.* This is what the placeholder button
  did; it means every install shares one secret. Removed.
* *StrongBox-only.* Many devices lack it; `KeyGenParameterSpec` would throw and
  the app could not store a session at all. Default TEE, with the label
  versioned so a later rotation is possible.

**Consequences:** the key is device-bound — copying the database to another
phone does **not** restore the session (correct, and stated in the device test
plan). Logout-with-purge calls `KeystoreKeys.delete()`, which makes every
sealed row unreadable; plain logout keeps the key. The JVM test asserts the
*absence* of a key on a device without a Keystore (`keyOrNull() == null`), so a
future "fallback constant" regression fails CI rather than shipping.

**Deliberately not done:** the key is not auth-bound (`setUserAuthenticationRequired`).
Restoring a session happens at app start, before a biometric prompt could be
shown. Making it auth-bound changes the product's launch behaviour and needs an
explicit decision, not a quiet implementation detail.

## D-033 · In-memory encryption stops at 256 MiB; the FFI takes paths
**Date:** 2026-12-11 · **Status:** active · **Phase:** F6

**Decision:** `encryptFile` / `decryptRangeToFile` take **file paths**.
`encryptBytes` exists for tests and small buffers and refuses > 256 MiB.

**Why:** a part may be 1.9 GB. Passing that as a `Vec<u8>` through UniFFI means
at least two full copies (Rust side, then Kotlin `ByteArray`) and a real risk of
OOM on a 3 GB phone. Paths keep peak memory at chunk size; the streaming reader
(F7) will reuse `DecryptCursor` instead of holding the whole object.

**Consequences:** the app needs a writable scratch directory, so
`CoreBridge.initialize` now records `cacheDir` and the UI self-test refuses to
run when it is unset (rather than inventing `/tmp`, which does not exist on
Android). Writes go through a `.tgce-tmp` sibling and a rename, so a crash
cannot leave a truncated blob under the real name — a truncated TGCE header
still parses, which would otherwise be a subtle data-loss bug.

## D-034 · Recovery bundles re-wrap slots; they are not key escrow
**Date:** 2026-12-11 · **Status:** active · **Phase:** F6

**Decision:** a recovery bundle is a JSON file listing, per object, the
object's slots plus one extra slot wrapped under a **bundle passphrase**. It
never contains a content key in the clear, and the app has no server-side copy.

**Why this shape:**
* Re-using the slot machinery means recovery is the *same* code path as opening
  a file. A bespoke "decrypt everything from a bundle" routine would be a
  second implementation of the security-critical part, and the one thing we can
  be sure of is that two implementations drift.
* The `check` field is a keyed digest over the canonical object list. It lets a
  wrong passphrase fail after one hash instead of after one Argon2 run per
  object, which on a 10 000-file drive is the difference between "instant" and
  "minutes".
* Objects are sorted before the check is computed **and** before the file is
  written. Without that, two exports of identical content could disagree with
  their own `check` depending on discovery order. A test now pins it.

**Consequences accepted:**
* Anyone with the file *and* the passphrase can recover every listed object.
  This is inherent to a portable recovery artifact and must be stated in the UI.
  The app does not yet wrap the file with `KeystoreKeys.encryptLocal`; when it
  does, the file alone is no longer enough on another device.
* A bundle is a snapshot: files sealed after export are not covered. No
  incremental-append design yet.
* Recovering a key bypasses slot lookup (`open_range_with_key`), because the
  recovered key is not a secret any slot accepts. That function is tested with
  a wrong key too, so it is not a bypass of authentication.

## D-035 · Loopback streaming server: hand-written HTTP + capability token
**Date:** 2026-12-11 · **Status:** active · **Phase:** F7

**Decision:** `tg-stream` implements the HTTP subset a media player needs
(`GET`/`HEAD`, single `Range`, `Connection: close`) by hand, binds
`127.0.0.1:0`, and guards every path with `/v1/s/<token>/<name>` where
`<token>` is 32 random bytes per app session.

**Why not `hyper`/`axum`:** the feature is ~100 lines of parsing and a few
`Content-Range` headers. Those crates add a large tree to the shipped `.so`
(measured: this whole crate costs **+102,016 B** of APK), and every dependency
in a security-sensitive bridge has to be audited. The trade-off is that *we*
own the protocol details, so the parser and the response writer are pure
functions with 26 tests between them, and the socket layer is the only part
that needs a real port (one test).

**Why a token and not just loopback:** on Android, `127.0.0.1` is reachable by
*every* app on the device. Binding to loopback localises the listener but does
not authorise callers. The token is a capability: a URL that leaks grants
access only while that server lives, so servers are short-lived and per-session.

**Consequences accepted:**
* No keep-alive: each range is a new connection and re-opens the file. Measured
  cost is one `open` + one header parse per seek; a player seeking 10 times
  pays it 10 times. A cache belongs behind the same `read_range` seam later.
* Multi-range requests are ignored (full `200`). Legal, but a client asking for
  three ranges gets the whole file.
* `Content-Disposition` is sanitised by *dropping* quotes/backslashes/control
  characters, which can change a displayed name. Cosmetic only: the app knows
  the real name and passes it separately.

## D-036 · Part manifests are content-addressed, not position-addressed
**Date:** 2026-12-11 · **Status:** active · **Phase:** F7

**Decision:** every part carries `sha256(plaintext bytes)` and the file carries
a whole-file digest; validation requires contiguous coverage of exactly
`total_bytes`.

**Why:** resume is the failure mode that costs users real money (re-uploading
gigabytes) and real data (splicing two versions of an edited file). A
position-only manifest cannot tell "part 7 of the old file" from "part 7 of the
new one". With digests, `source_matches` answers the question before any bytes
move, and a mismatch means start over rather than produce a corrupt file that
looks complete.

**Consequences:**
* Planning reads the whole source once to hash it. For a 12 GB file that is one
  extra pass over the data. It is I/O-bound and happens once per upload, which
  is cheaper than the alternative (a corrupt upload the user discovers later).
* A manifest is versioned (`TGPM` v1) and refuses a newer version, same rule as
  the container header.
* Zero-byte files get one zero-length part rather than an empty part list, so
  the uploader has no special case.

## D-037 · Range decryption hashes the header as stored, never a re-serialisation
**Date:** 2026-12-11 · **Status:** active · **Phase:** F7

**Decision:** `tg_crypto::seek::OpenedHeader` keeps the **raw JSON bytes** and
the AAD is computed from them.

Recomputing `sha256(serde_json::to_vec(&header))` looks equivalent and is not: a
file whose stored header has different whitespace would authenticate against
the canonical form while the bytes on disk are different. That is a signature
check that validates a document nobody read. A test rewrites the header with
extra spaces and asserts the records now fail.

**Cost:** the header bytes are held in memory (≤ 64 KiB) for as long as the
server is open. Acceptable, and it is the same bytes that would be read anyway.

## D-038 · First real-device crash: native load happened inside a click handler
**Date:** 2026-12-11 · **Status:** active · **Phase:** F7 · **Label:** `[HASIL-PERANGKAT]`

**What happened.** The user installed the CI debug APK on a real phone, opened
it, typed a phone number and pressed **Continue**. The app force-closed
immediately. No logcat, no message — nothing.

**What was wrong.** `LoginScreen` called `CoreBridge.checkPhone(...)` directly
from the Compose click lambda. `CoreBridge.checkPhone` calls
`ensureLoaded()`, which calls `System.loadLibrary("tg_ffi")`. So the **first
frame after a tap** paid for loading a ~19 MB JNA-backed native library, on the
UI thread, inside a click handler. Every previous test ran on the JVM where
`nativeLoaded == false` and the call returns `null` immediately — the slow path
was never exercised by a single automated test.

**Fix, in the order that matters:**
1. `TgCloudApplication` loads the library in `onCreate`, before the first frame,
   so no *screen* ever pays for it.
2. `advanceLogin` is now `suspend` and hops to `Dispatchers.IO` for every bridge
   call; the button disables itself while it runs.
3. `CoreBridge.checkPhone` / `checkLoginCode` catch `Throwable` and record
   `loadError` instead of letting a native failure kill the process.
4. `CrashLog` writes the last uncaught exception to a file and the Home screen
   shows it with a "Copy" button — so the *next* crash needs no `adb`.
5. The login screen now has a **"Diagnostics & self-tests"** button. Hiding the
   only working screens behind a login step that cannot complete made a
   half-built app look like a broken one.

**What this says about the test strategy.** 299 Rust tests and 19 JVM tests all
passed while the app could not survive its first tap. The gap was not logic, it
was `Dispatchers` — exactly the class of bug a JVM test cannot see and a device
can. `[BELUM-DIVERIFIKASI]` was the honest label, and it was right.

**Still unproven:** whether *this* build fixes it. That needs the same device
test again; nothing in CI can confirm it.

## D-039 · Second device report: JNA was the desktop JAR, and an `Error` escaped the guards
**Date:** 2026-12-11 · **Status:** active · **Phase:** F7 · **Label:** `[HASIL-PERANGKAT]`

**What happened (screenshot, 2026-12-13 00:31).** The D-038 build no longer
force-closed on **Continue** — it showed the red message *"Rust core is not
loaded, so the number cannot be checked."* Instead, **Diagnostics & self-tests**
force-closed. So D-038 fixed the threading crash and exposed a second, older bug
underneath it.

**Root cause, proven from the APK itself.** The apk-verify report for run
`49003004325` lists what the APK contained:

```
lib/arm64-v8a/libtg_ffi.so            ✓ present
lib/arm64-v8a/libjnidispatch.so       ✗ ABSENT
com/sun/jna/darwin-aarch64/libjnidispatch.jnilib
com/sun/jna/win32-x86-64/jnidispatch.dll
com/sun/jna/aix-ppc/libjnidispatch.a
```

`net.java.dev.jna:jna:5.19.1` was declared **without `@aar`**, so Gradle
resolved the **desktop JAR**, which ships dispatch libraries for macOS, Windows
and AIX — not Android. UniFFI's generated Kotlin finds the Rust library through
JNA, so the second half of the load had nothing to load.

**Why the two symptoms differed.** `System.loadLibrary("tg_ffi")` genuinely
succeeds (`libtg_ffi.so` is in the APK), so `nativeLoaded` became `true`. JNA's
failure only appears on the *first generated call*, as
`UnsatisfiedLinkError` — which is an **`Error`**, not an `Exception`.

* `CoreBridge.checkPhone` already caught `Throwable` (added for D-038) → **red
  message, no crash.** That is the screenshot.
* `CoreBridge.coreStatus` caught only `Exception` → the `Error` escaped the
  `LaunchedEffect` in `HomeScreen` → **force close.** That is the second symptom.

**Fix:**
1. `implementation("net.java.dev.jna:jna:5.19.1@aar")` — the AAR carries
   `lib/arm64-v8a/libjnidispatch.so` and the Android Java code.
2. Every bridge entry point catches `Throwable` (16 of 16 ffi call sites),
   records the **class name** as well as the message, and drops `nativeLoaded`
   on a link error so the status line cannot claim "loaded" while failing.
3. `guardedStep` wraps each diagnostics self-test: a diagnostics screen that can
   kill the process fails at its only job.
4. **CI now fails if the APK lacks `libtg_ffi.so` or `libjnidispatch.so`, or if
   it contains desktop JNA dispatch libraries.** This is the check that would
   have caught the bug before it ever reached a phone.
5. The raw `loadError` is rendered on the diagnostics screen, so the next
   failure is readable without `adb`.

**Verified:** run `49005150278` — APK now contains
`lib/arm64-v8a/libjnidispatch.so` (1,802,224 B) and **no** `com/sun/jna/darwin|win32|aix`
entries; APK 23,609,930 B (was 24,144,795, −534,865: desktop natives out,
one Android dispatch in). Kotlin tests 19 → **23**, including four that assert a
`guardedStep` survives `UnsatisfiedLinkError`, a *messageless* `Error`, and
`OutOfMemoryError`.

**Still unproven:** that the app now loads the core on the user's phone.
`[BELUM-DIVERIFIKASI]` until that device runs it.

## D-040 · A diagnostics probe wrote the session it was measuring
**Date:** 2026-12-13 · **Status:** active · **Phase:** F7 · **Label:** `[HASIL-PERANGKAT]`

**Context.** Second device run of the D-039 build. **Everything loaded** — the
status line read `Rust core: ready — 0.1.0 · arm64 · bridge v1 · 1 session(s) ·
native: loaded`, and all four self-tests passed on the phone:

| Self-test | Device result |
|---|---|
| Sealed session storage | `sealed session round-trip: OK (Keystore key)` |
| File encryption (TGCE) | `4 record(s), 200650 B sealed, 65552 B read for a 512 B range — range matches plaintext` |
| Recovery bundle | `1 object(s) in bundle, 65536 B recovered — matches original` |
| Range streaming (HTTP) | `video/mp4 · port 46283 · 307200 B plaintext · two ranges match (seek works)` |

**The bug in that status line: `1 session(s)`.** No login had ever happened.

**Root cause.** `tg_ffi::session::seal_round_trip` — the function behind the
"Test encrypted session storage" button — built a `SessionVault` on the **real
database path** the app passed it, and `store`d a
`SessionSnapshot::from_default_session_data()` there. So pressing a diagnostics
button wrote a session row for `local-default` that could never be opened as a
real login (the probe's keys are discarded). It then reported "OK" because the
round trip it performed on that row *did* work.

**Why no test caught it.** The Rust test asserted exactly what the production
code did — probe a path, then check a row appeared there. The test encoded the
bug as the expected behaviour. No test asked *"does the count the UI shows
change when nothing was logged in?"*, and on the JVM `CoreBridge.checkPhone`
returns null without ever reaching this code.

**Fix:**
1. `seal_round_trip` writes to a **scratch database** next to the real one
   (`vault-probe-<account>.<ms>.db`), always deletes it plus its `-wal`/`-shm`
   siblings, and never touches the caller's path.
2. Two new exports — `stored_account_ids` (ids only, sorted) and
   `forget_session` (per account, no "purge all") — so a device that already ran
   the broken build can remove the junk row without a factory reset. The
   diagnostics screen lists rows and offers a removal button, one row at a time.
3. Regression tests: *"a probe leaves no rows behind and no scratch files"*
   (asserts the user's database **does not exist** afterwards, and the directory
   is empty, twice in a row), and the round-trip test now asserts **zero rows**
   in the caller's database before checking seal/unseal on a database of its own.
4. `SessionStore::stored_account_ids` + its own test (sorted, delete one,
   deleting a missing id is `false` and not an error).

**Rule this adds:** *a diagnostic must not change the state it measures.* Any
future self-test that writes has to prove, in a test, that it cleans up.

**Verified:** run `49009304221` — Rust **301** tests (was 299), Kotlin **23**,
APK 23,635,914 B, natives `libtg_ffi.so` + `libjnidispatch.so` + framework
`libandroidx.graphics.path.so`.

**Not done:** the login flow itself still stops after the code step — it says so
honestly. **No network call to Telegram exists in this app**: `LoginScreen`
calls only `checkPhone` / `checkLoginCode`, and no code path invokes
`openSession`. A verification code arriving in Telegram therefore did not come
from this build.

## D-041 · The resumable uploader: parts, stops, and one dangerous overwrite
**Date:** 2026-12-13 · **Status:** active · **Phase:** F8a · **Label:** `[HASIL-CI]`

**What landed.** `tg_transfer::upload` — the orchestrator that was missing between
the encrypted container (F6), the part manifest (D-036) and the wire client
(`TgClientAsync`). Until now each piece was tested alone and nothing connected
them.

**Shape.** Three layers, and the split is the design:

1. **`plan_upload`** reads the file twice — once for the whole-file digest, once
   for per-part digests. Two passes, not one: a single incremental pass has to
   hash "forward" and "per-part" at the same time, and a bookkeeping bug there
   produces a manifest that *verifies wrongly* on resume, which is worse than
   reading the file twice. It returns a normalised `PartManifest`.
2. **`drive`** walks `manifest.pending()` in order. It calls the wire per part,
   and only marks the part after a message id comes back. Every failure maps to
   a `StopReason`; the queue is derived from the manifest, so a stopped upload
   resumes at exactly the right part.
3. **`drive_to_completion`** is the loop a background job uses: it sleeps through
   flood waits (capped), retries transient failures against an attempt budget,
   and gives up immediately on permanent/auth/source-changed.

**The bug this found.** `PartManifest::mark_uploaded` **overwrote** an existing
message id without complaint, and a test asserted that as correct ("uploading
twice just updates the id"). That is the worst possible behaviour here: the
message id is the only proof those bytes reached Telegram, so overwriting it
orphans the real message and hides a double upload. Fixed to be idempotent for
the *same* id and a typed error for a different one, with the old test inverted
to assert the safe invariant.

**Stops are decisions, not exceptions.** `StopReason` carries
`Transient`, `FloodWait{retry_after_secs}`, `Permanent`, `Auth`, `MoreParts`,
`SourceChanged`. `is_fatal()` answers the only question a queue screen asks.
Retrying a `PEER_FLOOD` burns the account; retrying `AUTH_KEY_UNREGISTERED`
spams a dead session — both are fatal here, and tests assert the wire is called
**exactly once** for them.

**Source changes are caught before the wire.** Each part is re-read and
digest-checked immediately before upload. A file edited after planning stops the
transfer rather than uploading bytes that can never verify. (A test initially
asserted the wire was called twice; it is called **once** — the check happens
before, so no bandwidth is spent on a part already known to be wrong.)

**Not done, deliberately:** nothing here opens a socket. The uploader depends on
`TgClientAsync`, so every branch — a 37-second flood wait, a mid-file drop, a
tampered part — is exercised in CI with a fake. The live wiring (a
`SessionHandle::upload_file` that builds a `GrammersClient`) is the next step and
the first code in this project that needs a real login.

**Verified:** run `49012552507` (reported as `49012546249`) — Rust **320** tests,
`tg_transfer` **41** (was 22), Kotlin **23**, APK 23,635,914 B, natives complete.

## D-042 · A 1.9 GB file could be uploaded but never opened
**Date:** 2026-12-13 · **Status:** active · **Phase:** F8b · **Label:** `[HASIL-CI]`

**The gap.** After F8a the uploader could push a 1.9 GB file to Telegram in
parts, and the streaming server could serve ranges from it. But the only
whole-file decrypt paths were:

| Function | Problem |
|---|---|
| `decrypt_range_to_file` | reads the **entire** blob into memory (`read_capped`, hard stop at 256 MiB) to decrypt a slice |
| `decrypt_file_info` | reads the entire blob just to return the file name |

So the headline feature — "your big file is safe in Telegram and you can get it
back" — was false for exactly the files that motivated the project. A part
manifest and a range server do not help if nothing can write the plaintext out.

**Fix: `tg_crypto::decrypt_file`.** One pass, window by window:

```text
header parsed ONCE
  └─ for each window of <= 4 MiB plaintext:
       read only the records covering it, decrypt, hash, write
```

Three properties that are the point of the module:

1. **Bounded memory.** Peak allocation is one window plus its records,
   independent of file size. A 64 MB file is a test case; 1.9 GB is arithmetic.
2. **Atomic output.** Plaintext goes to `<out>.part` and is renamed only on
   success; any error deletes it. A cancelled download never leaves a file that
   looks finished.
3. **Verified output.** The plaintext is hashed while it is written and compared
   with the manifest's `whole_sha256`; a mismatch **deletes** the file. A file
   that decrypts into the wrong bytes is the one failure mode that would look
   like success.

**Two bugs found in my own code, both caught by CI:**

* The window loop called `decrypt_range`, which re-reads and re-parses the
  header, **once per window** — accidentally quadratic for small windows, and a
  475-parse cost for a 1.9 GB download. Fixed to `decrypt_range_with_header`
  with the header parsed once. The test that exposed it used a 1-byte window
  over 500 KB, which was itself accidentally quadratic; it now uses a 1-byte
  window over 97 bytes and normal windows over the large file.
* A test sealed a file with a 1 KiB chunk. The container's minimum is 64 KiB, so
  the test asserted something the format forbids. Fixed, and the failure message
  (`chunk_size 1024 outside 65536..=16777216`) is now recorded here because it is
  the kind of boundary detail that is easy to forget.

**Exposed on the bridge:** `sealed_facts` (size/structure, **no key**) and
`decrypt_file_to_path(..., expected_sha256)`, plus a **Test whole-file decrypt**
button that seals 6 MB — deliberately more than one window — decrypts it to
disk, and compares the bytes.

**Verified:** run `49024582672` (reported `49024577741`) — `tg_crypto` **58**
tests (was 47), Rust **331**; run `49025251530` 6/6 green with the device button,
APK 23,651,274 B.

**Still not done:** nothing here downloads from Telegram. The ciphertext file on
disk is the input; fetching it is the next step and the first one that needs a
live session.

## D-043 · The live upload path: `SessionHandle::upload_file`
**Date:** 2026-12-13 · **Status:** active · **Phase:** F8c · **Label:** `[HASIL-CI]`

**What landed.** The first code in this project that can actually send bytes to
Telegram. `SessionHandle::upload_file(UploadRequest) -> UploadProgress` reuses
`tg_transfer::upload` rather than re-implementing it, so the parts, retry policy
and source-verification that F8a tested with a fake are the same code that runs
against the network.

**Why it is synchronous.** `Live` owns a tokio runtime and `block_on` is the
correct call: the caller (Kotlin, on `Dispatchers.IO`) parks one IO thread, and
any attempt to spawn would return a future no `uniffi` caller can await. The
module docs for `session.rs` already argued this for every other call.

**Contract details that matter:**

* **The manifest is both input and output.** `manifest_json` empty starts fresh;
  a previous manifest resumes. It is returned separately
  (`upload_manifest_json`) rather than as a field on `UploadProgress`, because a
  UI that renders a progress bar should not marshal a few thousand parts per
  tick.
* **A resume is verified against the file on disk** (`source_still_matches`)
  before any byte is sent. A manifest for a different file would otherwise
  assemble a download that verifies against nothing.
* **`max_parts` is a real bound**, so a 3,800-part upload can be paused,
  cancelled or reported between batches.
* **Errors do not lose message ids.** A manifest-level failure returns
  `permanent` with the status of the manifest *as it stands*, so the parts that
  did land are still on record.

**Two API bugs found by CI before they shipped:**

1. **Eight positional arguments.** clippy's `too_many_arguments` was right for
   the wrong reason: swapping `sealed_path` and `name` compiles cleanly. Now one
   `UploadRequest` record with named fields — and `part_bytes == 0` means "the
   documented default" rather than "zero-byte parts".
2. **`refused()` hard-coded `fatal: true`.** A refusal is used both for "the
   file changed, stop" and "nothing happened, try again". Claiming the second is
   permanent puts a queue entry in `Failed` forever, and no user action would
   recover it. `fatal` is now a parameter, and a test asserts the flag matches
   the loop's own judgement for every `StopReason` — a mismatch is exactly how a
   queue entry gets stuck.

**Verified:** run `49067613627` (reported `49067609711`) — Rust **335**,
`tg_ffi` **49** (was 44), Kotlin **23**, APK 24,632,618 B (+981 KB: the live path
pulls `tg-transfer` into the bridge), natives complete.

**Still unproven:** this path has never run against a real Telegram account. It
compiles, its planning and refusal logic are tested, and its retry policy is the
one F8a tested — but `[HASIL-PERANGKAT]` requires a login, and login is still
the unfinished step. The honest state is: **the code that would upload exists and
is tested; nothing has been uploaded.**

## D-044 · Wiring real sign-in, and keeping the credential out of the repo
**Date:** 2026-12-13 · **Status:** active · **Phase:** F9 · **Label:** `[HASIL-CI]`

**What changed.** The login screen now performs the real flow:
`checkPhone` → `ensureSession` → `requestLoginCode` → `submitLoginCode` →
(`submitPassword`). Until now the screen validated input locally and then said
"needs the live connection"; that sentence is gone because the connection is
there.

**The credential problem, and the only acceptable answer.** Login needs
`api_id` + `api_hash`. `api_hash` is a credential: anyone holding it can build a
client that speaks as this app. **This repository is public**, so a committed
hash is a published hash. Therefore:

| Layer | Rule |
|---|---|
| Source | `BuildConfig.TG_API_ID` / `TG_API_HASH`, filled by Gradle from environment variables |
| Defaults | `0` and `""` — **no** real value, no fallback anywhere |
| CI | `TG_API_ID` / `TG_API_HASH` from repository secrets |
| Behaviour with none | the screen **refuses**, one sentence, no network call |
| Logging | never printed; `SessionKeys`' `Debug` prints `<redacted>` |

Refusing is the important part. A "continue anyway" path with an empty hash
sends a request Telegram rejects, and the user reads that rejection as their own
mistake. `[HASIL-CI]` covers the refusal path: the JVM tests exercise exactly
that, because CI has no credentials.

**One session, three steps.** `CoreBridge.ensureSession` opens the handle once
and keeps it (`loginSession`), because the login token lives *inside* that
handle. Re-opening per step would discard the pending token and only appear to
work because all handles share one database row.

**Errors are results, not exceptions.** `LoginStepResult` already carried
`error_kind` and `retry_after_secs`; `describeLoginError` turns them into
sentences, and a test asserts the raw RPC identifier
(`AUTH_KEY_UNREGISTERED`) never reaches the user — it is not something a person
can act on.

**The password is cleared on every terminal outcome**, success or failure. It is
never held in UI state after the response.

**Three of my own bugs, all caught by CI before a device saw them:**

1. `KeystoreKeys` imported from `app.tgcloud.drive` — it lives in
   `.bridge` (`D-039`-adjacent: an import that "looks right").
2. `SessionKeys` imported from `app.tgcloud.drive.bridge` — the generated type
   lives in `.bridge.ffi`. **This was the actual build breaker**, and it took
   three runs to find because the log artifact could not be downloaded from the
   sandbox.
3. To stop guessing, CI now prints Kotlin compile errors (with file:line
   context) into the **run summary**. That change is why the cause was found at
   all: "Unresolved reference 'SessionKeys'" with no location is a guessing game,
   and guessing is what wasted two runs.

**Verified:** run `49072108833` (reported `49072103404`) — 6/6 green, Rust
**335**, Kotlin **26** (was 23), APK 24,632,618 B, natives complete.

**Still unproven — and now it is a build configuration, not code:** with no
`TG_API_ID`/`TG_API_HASH` secret set, this APK refuses sign-in by design. The
first real sign-in happens when those secrets exist. Nothing in this change has
contacted Telegram.

## D-045 · Accepting the APK risk, and making the APK installable at all
**Date:** 2026-12-13 · **Status:** active · **Phase:** F9 · **Label:** `[HASIL-CI]`

**Decision (the user's, explicitly):** ship the APK with `api_hash` compiled in.
The artifact is readable by anyone signed into GitHub, and this repository is
public. Measured, not assumed:

| Probe | Result |
|---|---|
| artifact metadata, no token | **HTTP 200** |
| artifact zip, no token | **HTTP 302** → `blob.core.windows.net` |
| bytes reaching an anonymous client | **not proven** (host unreachable from the sandbox) |

So the exposure is real but unquantified, and it is accepted for personal use.
`api_hash` is an application identity, not the account password; the blast
radius is this app's rate limits. **If the APK is ever shared, this decision must
be revisited** — D-046 (typing the hash in the app) is the fix at that point.

**The problem this uncovered, which mattered more.** Measuring the signing
certificate showed it *changes on every run*:

| Run | Certificate SHA-256 |
|---|---|
| `49079485634` | `e728e25e…49532a0` |
| `49079917851` | `012aa8db…7b8210c` |
| `49080998969` | `53836035…67b2c3c` |

Every GitHub runner creates its own debug keystore. Android therefore refuses to
install a new build over the previous one — "App not installed" — and the fix a
user reaches for (uninstall, then install) **deletes the Telegram session**, i.e.
the exact thing this phase was built to create. The APK was not updatable.

**The fix is a package name, not a keystore.** A committed keystore would mean
committing a signing key — a credential in a public repository, the same mistake
in a worse place. Instead the debug build gets `applicationIdSuffix = ".agent"`
applied **in CI only** (so local builds keep the plain id):

```
package: app.tgcloud.drive.agent     ← read from the APK with aapt2
```

It installs *beside* the old app. The old app is uninstalled by the user, if at
all, once the new one is proven on the device. No session is destroyed by an
install.

**Three of my own failures on the way, all recorded because they cost runs:**

1. A Python heredoc inside `run: |` was placed at **column 0**, which ends the
   YAML block scalar. Run `49080395922` produced **zero jobs** — the workflow
   did not parse. Replaced with `sed`; a local indentation checker now guards it.
2. `zipalign -v` prints ~1000 lines, which pushed the certificate and the
   summary table out of the **200-line tail** that `ci-report.md` publishes. The
   evidence existed and was unreadable. Now: `zipalign` without `-v`, and a small
   dedicated `verify-summary.log` so the evidence cannot be buried by its own log.
3. A `grep` probe with no match, under `set -euo pipefail`, failed the whole
   **report** job (run `49076204388`). A probe that finds nothing must not be
   able to blind the monitoring.

**Verified:** run `49080998969` — 6/6 green, `app: credentials apiId=set
apiHashLength=32`, package `app.tgcloud.drive.agent` read from the APK, Rust
**335**, Kotlin **26**, APK **24,632,626 B**.

**Not verified:** installation on a phone, and sign-in. No device claim.

## D-046 · The cleanup button worked. It deleted a real session.
**Date:** 2026-12-13 · **Status:** active · **Label:** `[PERANGKAT]`

**What the device showed, in time order.** Two screenshots were sent out of
order and the first reading of them was wrong. The clock in the status bar is
the tie-breaker:

| Time | Screen | Meaning |
|---|---|---|
| 14:39 (`R3`) | `Rust core: ready — … · **1 session(s)**`, then `Removed 1 row(s).` | a session row existed, and the button deleted it |
| 14:40 (`R2`) | `Rust core: ready — … · **0 session(s)**` | the count is now correct: the row is gone |

So D-040's cleanup button **works** — `Removed 1 row(s)` came from
`CoreBridge.forgetSession`, and the stored-session list was empty afterwards. It
is confirmed on the device by this evidence. `[PERANGKAT]`

**The uncomfortable part: the row it deleted was a real sign-in.** `1 session(s)`
after signing in is exactly the count a *successful* login produces:
`submit_password` → `flush(live)` → `SessionStore::put()` → one row in
`tg_sessions`. The button's label says "a row from the old self-test bug … is not
a real login" — after D-044 wired live sign-in, that sentence stopped being true.
The user pressed it, correctly following the label, and the session was deleted.

**This is the same class of bug as D-040, inverted.** D-040 was "a diagnostic
changes the state it measures". This one is "a diagnostic *labels* a live session
as debris". Both come from the cleanup path being written when the only rows in
that table could be debris.

**Also confirmed by the same screenshots** (they are larger than the previous
device evidence and agree with each other):

```
TGCE: 4 record(s), 200650 B sealed, 65552 B read for a 512 B range — matches
Recovery: 1 object(s), 65536 B recovered — matches
HTTP video/mp4 · port 40863/42063 · 307200 B · two ranges match (seek works)
Decrypt: 96 record(s), 6291456 B written — bytes match plaintext
```

The HTTP port differs between the two runs (40863 → 42063), which is correct:
the loopback server binds an ephemeral port per session.

**Fixes, in priority order:**

1. **Never delete without asking which row.** The button must show the account
   id(s) and require a confirmation naming them, not a single tap.
2. **Do not call a row debris.** The explanatory sentence is replaced by what
   the row is: a stored session. The D-040 cleanup applies to ids the current
   build wrote; anything else is a session.
3. **Sign in first, then clean up** — the order the user did it in was fine; the
   label was what lied.
4. A failed count read must not print `0` (done in run `49083196410`, Kotlin 26 →
   **27**: `aFailedCount_neverLooksLikeZero`). This is defensive, not the cause
   of the `0` in `R2` — that `0` was a true measurement.

**Not yet done:** items 1–3. The user must sign in again to have a session at
all; the row is gone.

## D-047 · Live sign-in is real — and the app forgets it on every launch
**Date:** 2026-12-13 · **Status:** active · **Label:** `[PERANGKAT]`

**First: live sign-in works on a real account.** `[PERANGKAT]`

```
Signed in
Account 6137268747 is connected.
```

That is a real Telegram account id returned by the client after a real login,
with `api_id`/`api_hash` supplied as build inputs (D-044). Everything this phase
was wired for is now demonstrated end to end on the device, not in a test.

The diagnostics screen run immediately after confirms the core side:

```
Rust core: ready — 0.1.0 · arm64 · bridge v1 · 1 session(s) · native: loaded
```

**Three defects, in order of how much they cost the user.**

### 1. The cleanup button still called a live session "debris" (D-046 continued)

`Stored session rows: local-default` + *"A row from the old self-test bug is not
a real login and can be removed."* — shown while a real account was signed in
and its session was live in that very table. The label was written when only
debris could be there. **Fixed**: the wording now says these are stored Telegram
sessions whose removal signs the account out, and `local-default` is the only id
that can be debris.

### 2. One tap deleted a session. Now two, and the second names it

```kotlin
if (!confirmRemove) { accountsNote = "Tap again to delete: ${ids} — each is a stored login."; return@Button }
```
The button label changes to `Confirm: delete N session(s)`. A destructive action
that cannot show what it is about to destroy must not be one tap.

### 3. The app never restored a session, so every cold start demanded a password

`isAuthorized()` returns `false` unless a handle is already in memory, and
nothing called `ensureSession` at launch — only the "Continue" button did. The
sealed session was on disk and unused. **Fixed**: `LoginScreen` now runs a
`LaunchedEffect` that lists stored ids, opens the row this build wrote, checks
`isAuthorized()`, and shows `Signed in` without asking for anything.

### The design flaw this exposes, not yet fixed

**The session's account id is `local-default`, not `6137268747`.** `open_session_at`
takes the account id from the caller *before* login, when it cannot know it, so
the row is stored under a placeholder. Consequences:

- the id in the UI (returned by the client) and the key in `tg_sessions` differ;
- a second account would collide with the first;
- a "remove this row" list shows a placeholder instead of a number.

A correct design renames the row to the real account id after success
(`submit_login_code`/`submit_password` already receive the `user`), or keys the
row by a random local UUID and records the Telegram id separately. **Neither is
done here**; changing the storage key of a live session needs a migration and a
test that the session still opens afterwards.

**Verified:** run `49084522016` — 6/6 green, Rust **335**, Kotlin **27**, package
`app.tgcloud.drive.agent`, APK 24,632,626 B.

**Not verified:** relaunching the app and seeing `Signed in` without a login —
that needs the phone. The code path is tested only in the sense that it compiles
and the build is green.

## D-048 · The account id is not a label — it is the AAD
**Date:** 2026-12-13 · **Status:** active · **Label:** `[HASIL-CI]`

**The problem.** A signed-in session was stored under `local-default` instead of
the Telegram id (`6137268747`). `open_session_at` takes the id from the caller
*before* login, when the real id cannot be known yet. Consequences: the UI shows
a placeholder, and a second account would collide with the first.

**My first fix was wrong, and a test caught it before a device did.**

I wrote `SessionStore::rename(from, to)` — move the row, keep the bytes — after
reading `SessionVault::new(conn, SealKey, account_id)` and concluding the id was
"just a label". It is not:

```rust
// seal.rs
pub fn session_aad(account_id: &str) -> Vec<u8>   // "tg-session:<id>"
let frame = seal_frame(&self.key, &session_aad(&self.account_id), &plaintext)?;
```

The account id is the **associated data** of the sealed frame. Moving the bytes
to another id makes them fail authentication, which is the protection working as
designed: a blob copied into another account's row must not open. The test failed
with exactly that:

```
called `Result::unwrap()` on an `Err` value: Integrity("sealed frame failed authentication")
```

Had I shipped the rename, the session would have been deleted and unreadable —
on the user's phone, after a real login.

**The correct fix: re-seal, then drop the old row.**

`SessionVault::restash(from, to, snapshot, now_ms)` seals the snapshot the live
session already holds under the new AAD, writes it, and only then deletes `from`.
A failure at any step leaves the old row readable. The FFI exposes it as
`SessionHandle::adopt_account_id(db, keys, from, to)`, because only the handle can
reach the live snapshot — a free function would have needed the snapshot to cross
the bridge, which is session bytes and must not.

**Two tests now pin both halves of the truth:**

| Test | Assertion |
|---|---|
| `copying_sealed_bytes_to_another_id_must_fail_authentication` | a "rename" must **fail** — this is why the fix is not a rename |
| `restashing_under_the_real_id_keeps_the_session_readable` | the re-seal path opens under the new id and the placeholder row is gone |

**Also fixed while here:** `SessionStore::rename` deleted entirely; `CoreBridge`
remembers the keys the session was opened with (`pendingKeys`, memory only) so it
can re-seal; `adoptAccountId` is called on both success paths; and at launch, if
exactly one stored id is not the placeholder, that row is adopted back — so a
restored session is found rather than re-created. Two or more ids means a choice
the UI must present, so nothing is guessed.

**Verified:** run `49086694357` — 6/6 green, Rust **335 → 340**, Kotlin **27**,
package `app.tgcloud.drive.agent`.

**Not verified:** adoption on the device. The row on the phone is still
`local-default`; it becomes the real id only on the next sign-in with this build.

## D-049 · The real account id, confirmed on the device
**Date:** 2026-12-13 · **Status:** active · **Label:** `[PERANGKAT]`

**D-048 is proven on hardware, not just in CI:**

```
Rust core: ready — 0.1.0 · arm64 · bridge v1 · 1 session(s) · native: loaded
Stored session rows: 6137268747
```

The row that read `local-default` now carries the real Telegram id. All five
self-tests still pass after the re-seal (TGCE 4 records / 200,650 B sealed /
65,552 B for a 512 B range; recovery 65,536 B; HTTP mp4 307,200 B, port 42887
this run; decrypt 96 records / 6,291,456 B) — which matters, because a re-seal
that corrupted the session would be invisible until the next login.

**A gap the success exposed.** The launch path adopted a stored id only when
*exactly one* non-placeholder id existed. Two situations fell through it:

| Stored | Old behaviour | Why it is wrong |
|---|---|---|
| `local-default` + `6137268747` | open the placeholder | restores debris, hides that a real row exists |
| `6137268747` + `555000111` | open the placeholder | a coin flip over whose messages to show |

Neither is theoretical: the first is exactly the state a device is in between
D-046 and D-048. The decision is now a pure function, `SessionChoice`, so the
dangerous cases are **unit-tested** instead of hoped for:

```kotlin
SessionChoice.decide(stored, placeholder) =
  Fresh | Open(id) | Refuse(reason)
```

Six tests pin it, including that a refusal contains account ids (already public
on the diagnostics screen) and never mentions the seal key or the blob.

**Verified:** run `49088798389` — 6/6 green, Rust **340**, Kotlin **27 → 33**,
`SessionChoiceTest` 6 cases executed.

**Still not verified:** a cold restart showing `Signed in` without a login (the
`LaunchedEffect` restore), and any live Telegram upload/download. Those are the
next device checks.

## D-050 · Cold start restores the session — proven on the device
**Date:** 2026-12-13 · **Status:** active · **Label:** `[PERANGKAT]`

The app was closed completely (gone from the background stack, not paused) and
reopened:

```
Signed in
Account 6137268747 is connected.
```

**No login code, no phone number, no password.** The sealed session was read from
`tg_sessions`, unsealed with the Keystore key, and the client came up authorized.
This is the `LaunchedEffect` restore working on hardware — the part that had only
ever been green in CI.

It also confirms the whole chain underneath it: `storedAccountIds` found
`6137268747` (D-048), `SessionChoice` opened exactly one candidate instead of
refusing (D-049), the AAD bound to the *real* id unsealed correctly after the
re-seal, and `isAuthorized()` agreed with the client rather than in-memory state.

**The defect the success exposed.** The signed-in screen still showed a greyed
**Continue** button. The form's *field* was hidden behind
`when (if (ui.accountId != null) null else ui.step)`, but the submit button sat
outside that check — so a leftover form offered to start a second login over a
working session. Fixed: the button is inside the same `accountId == null` check.

This is the same shape as the other defects in this phase: the screen showed the
right words while its controls still belonged to the previous state.

**Verified:** run `49089994661` — 6/6 green, Rust **340**, Kotlin **33**.

**The remaining unknown is now one thing:** no byte has been sent to or fetched
from Telegram. Every claim about upload, download and the archive layout is still
untested against the real service.

## D-051 · Choosing an upload target: read the crate, do not guess
**Date:** 2026-12-13 · **Status:** active · **Phase:** F10 · **Label:** `[HASIL-CI]`

**The blocker this phase started with.** `SessionHandle::upload_file` was complete
all the way down to grammers, but a `PostTarget` is `(channel_id, access_hash)`
and **neither can be invented** — Telegram issues both. Nothing in the codebase
could obtain them, so no upload could ever have been attempted. `PostTarget::to_peer`
is also hard-wired to `PeerId::channel_unchecked`, so Saved Messages (a user peer)
was not reachable either.

**What was added:** `GrammersClient::list_postable_channels()` +
`SessionHandle::list_channels() -> Vec<ChannelChoice{channel_id, access_hash, title}>`
— read-only, bounded to 200 dialogs, channels only. The UI gets a picker; the
user picks; nothing is guessed.

**How the shapes were established, and the four wrong guesses it took.**

The grammers 0.12 source was not available offline (the GitHub mirror stops at
v0.8.0; 0.12 lives on Codeberg, unreachable here). Guessing produced four
consecutive red builds:

| Guess | Compiler said |
|---|---|
| `dialog.chat()` | no method `chat` on `Dialog` |
| `PeerId::Channel(c)` | no associated item `Channel` on `PeerId` |
| `c.access_hash` is `i64` | it was `Option<i64>` |
| `#[derive(Copy)]` on a struct with `String` | `Copy` cannot be implemented |

The fix was to stop guessing: a CI step now prints the crate source that cargo
already has on the runner —

```sh
grep -nE "pub fn |pub struct Channel" ~/.cargo/registry/src/*/grammers-client-0.12.0/src/peer/dialog.rs
```

— which answered everything at once, and is now a permanent, cheap diagnostic.
The real shapes:

```rust
dialog.peer                     // public field: Peer
Peer::Channel(channel)          // broadcast channels AND megagroups
dialog.peer_ref() -> PeerRef    // already carries the auth
PeerId::bare_id() -> Option<i64>
PeerKind::Channel               // how to tell a channel from a group
PeerAuth::hash() -> i64         // not Option
```

**Two of my own bugs on the way, both self-inflicted:** a `PostableChannel`
definition inserted in the middle of `PostTarget`, leaving its `derive` attached
to the wrong struct (five E0119s), and a duplicate `PostTarget` from the same
edit. Both were found by reading the error, not by luck.

**Verified:** run `49093305918` — 6/6 green, Rust **340**, Kotlin **33**.

**Still not verified:** the picker with real dialogs. `list_postable_channels`
has never run against Telegram; it compiles, and that is all that can be said
until the phone asks for the list.

## D-052 · The channel picker: three states, because two of them look alike
**Date:** 2026-12-13 · **Status:** active · **Phase:** F10 · **Label:** `[HASIL-CI]`

**What was built.** `ChannelPickerScreen` asks `CoreBridge.listChannels()` when it
opens, lists what Telegram returns as buttons, and remembers the choice in
`CoreBridge.uploadTarget`. Reachable from the signed-in screen ("Choose upload
channel").

**The design decision that matters: `NotAsked` / `Failed` / `Loaded` are three
states, not one.**

```kotlin
sealed interface ChannelListState {
    data object NotAsked : ChannelListState
    data class Failed(val reason: String) : ChannelListState
    data class Loaded(val titles: List<String>) : ChannelListState
}
```

A screen that only branches on `isEmpty()` cannot tell "you have no channels"
from "Telegram refused to answer" from "nobody asked yet", and all three would
render the same empty list. This is the same mistake as `0 session(s)` (D-040) in
a new place: a marker that cannot distinguish a measured zero from a failed
measurement.

**Errors are sentences, and the raw RPC name never reaches the user**
(`describeListFailure`, five tests): `FLOOD_WAIT` → "rate-limiting",
`AUTH_KEY_UNREGISTERED` → "sign in again", and the test asserts the identifier
itself is absent from the output.

**The target is memory-only, on purpose.** An `access_hash` is bound to the
session that obtained it; persisting one and reusing it after re-login fails in a
way that looks like a permissions bug. `CoreBridge.uploadTarget` is `@Volatile`
and never written to disk. After signing in again the user re-picks — which is
honest, and is what the next phase will smooth over.

**Verified:** run `49100566654` — 6/6 green, Rust **340**, Kotlin **33 → 38**
(`ChannelPickerTextTest` 5 cases executed).

**Not verified:** the list itself. `list_channels` has still never run against
Telegram. If `iter_dialogs` needs a larger limit, or if megagroups arrive as
`PeerKind::Group` rather than `Channel`, the picker will show "Telegram returned
no channels" — which is why that state names the cause instead of showing a blank
screen.

## D-053 · The writer resurrected the placeholder row
**Date:** 2026-12-13 · **Status:** active · **Label:** `[PERANGKAT]`

**First: the channel list works.** 10 real channels, real names, fetched from
Telegram on the phone. The first network call in this project other than sign-in
succeeded, and `iter_dialogs` behaved as the crate source said it would.

```
Choose a channel
10 channel(s) available:
TeleDrive BK_SAM_A07 · TeleDrive · TGVault_TEST · TGVault_TEST2 · TG Cloud Vault
Sikik_AAAAA · TeleDrive LAP_NABILA · TeleDrive BackUpXiaomek · TeleDrive XIXI
TeleDrive FILM
```

**And then the diagnostics screen showed the damage I had caused:**

```
Rust core: ready — … · 2 session(s) · native: loaded
Stored session rows: 6137268747, local-default
```

`local-default` came back after D-048 had removed it. Cause, read from the code:

```rust
// vault.rs, before the fix
pub fn writer(&self, now_ms: u64) -> Arc<SnapshotWriter> {
    let account_id = self.account_id.clone();   // CAPTURED ONCE
    Arc::new(move |snapshot| { /* writes to that copy forever */ })
}
```

1. `open_session_at(…, "local-default")` → `writer()` captures `"local-default"`.
2. Sign-in returns `6137268747`; `restash` moves the row and deletes the old one.
3. **The writer still holds `"local-default"`.**
4. The next flush — `onStop`, or any `cache_peer` from listing dialogs — writes
   the placeholder row **back**.

So the fix was a fix for *reading*, and the writing path undid it. Worse, the
symptom (`2 session(s)`) was only visible because the count is read from the
database rather than from memory; a marker that copied state would have shown
`1` and been wrong.

**The fix:** `SessionVault::account_id` is `Arc<Mutex<String>>`, `writer()`
shares that cell instead of copying it, and `restash` switches the cell after the
new row is written. Every `store`/`load`/`delete`/`status` reads the current id.

**The test that proves it, and that it bites.** `a_flush_after_adoption_writes_
the_real_id_not_the_placeholder` obtains a writer *before* adoption, adopts, then
flushes — exactly the device sequence. To check the test is not decorative I put
the bug back on purpose (commit `ae52464`) and CI went red; the fix was restored
and CI went green again (`3503a27`). Twelve hours of this project have been lost
to tests that only agreed with the code; this one disagrees when the code is wrong.

**Verified:** run `49104510578` — 6/6 green, Rust **340 → 341**, Kotlin **38**.

**On the phone right now:** two rows exist. `local-default` is the debris this bug
wrote; `6137268747` is the real session. The cleanup button is the correct tool —
and it now names the rows and asks for a second tap (D-047), which is why this
one can be deleted safely.

## D-054 — The first live upload is a byte check, not a status code

**Date:** 2026-12-13 · **Phase:** F10

The whole point of this drive is "the file you get back is the file you put in".
A Telegram upload that returns `Ok` proves one thing: the server accepted the
request. It proves nothing about the bytes — a truncated send, a mixed-up offset,
or a decrypt that reads the wrong window all return `Ok` too. The project rule
since F6 has been that a crypto path is unproven until the bytes are compared;
this is the same rule applied to the live network.

**What was built.** `SessionHandle::verify_upload_round_trip` in `tg-ffi` does the
whole cycle in one call and returns a `RoundTrip` record: both SHA-256 digests,
both byte counts, the message id, and `ok`. `ok` is true **only** when the digest
of the bytes fetched back equals the digest of the sealed file on disk. The digest
is computed in Kotlin over the file and in Rust over the received buffer, by two
independent implementations, so a shared bug does not produce a false match.

**The download half.** The probe (`49106885086`) settled the shape rather than
guessing: `Message::media() -> Option<Media>`, `Media::Document(Document)`, and
`Document` implements `Downloadable`, so `client.iter_download(&document)` walks
the file back with no manual `InputFileLocation` construction. Three probe runs
were spent because the first two grepped the wrong files for a method that lives
in `message/message.rs` — the lesson from D-053 holds: find it, then use it.

**The button.** Diagnostics → "Test upload + download (live)" seals 200 KB of
deterministic bytes, sends them to the channel chosen in the picker, fetches the
document back and prints `sha256 <12 hex> on both sides, message <id>`. A failure
prints both digests so a mismatch is visible as a mismatch and not as a vague
"sorry". Nine Kotlin tests cover the sentences (`UploadFailureTextTest`): every
Telegram identifier is mapped to an action, and a test asserts the raw string
never reaches the screen.

**What this does not prove yet.** No file has been uploaded by this app. The
button exists and CI is green (`49108290324`, Rust 341, Kotlin **47**); the claim
"upload works" waits for the phone to press it and show matching digests in
`TGVault_TEST`.

### The bug this found, before the phone could

Reading the new call against `upload_file` (which is already tested) turned up a
real defect in my own code: `drive(&mut manifest.clone(), …)` — the ids Telegram
returns are recorded **on the manifest passed in**, so the clone meant the upload
succeeded and every message id was dropped on the next line. The fetch-back would
have asked for message `0` and failed with "message 0 is not in this channel".

Nothing in CI would have caught that: the upload path was green, the round trip
had no test, and the failure would have appeared on the phone as a mysterious
download error. It was found by reading the call against the proven one.

Now pinned by `drive_records_message_ids_on_the_manifest_it_is_given`
(`tg-transfer`): plans two parts, drives them against `FakeWire`, asserts both
carry an id **on the manifest the caller passed**. Run `49109568519` — 6/6 green,
Rust **341 → 342**, Kotlin 47.

I am not claiming the test would have caught the clone at the call site — a clone
argument leaves the test perfectly green. What it does is state the contract, so
the next reader of that line knows where to look.

## D-055 — `main` could not build, and F10 could not land until it could

**Date:** 2026-12-13 · **Phase:** F10

PR #1 was merged into `main` while this branch was still working on the upload
verification. `main` then went red, and seven consecutive failures followed —
none of them in the upload code. They were all consequences of a dependency bump
that had been merged without ever compiling:

| What | Why it broke | Fix |
|---|---|---|
| `rand` 0.10 | dropped `RngCore`; `rand::rng().fill_bytes()` compiles on 0.9, not 0.10, so the branch and `main` disagreed about a trait import | take bytes from `getrandom::fill` — the syscall underneath, stable across both |
| `hkdf` 0.12 + `sha2` 0.11 | `hkdf` 0.12 is built on `digest` 0.10, `sha2` 0.11 on `digest` 0.11: `Sha256: OutputSizeUser` unsatisfied | `hkdf 0.13`, the line that matches 0.11 |
| `aes-gcm` 0.11 | `Nonce::from_slice` deprecated; `-D warnings` turns that into an error | `Nonce::try_from`, which is also the honest form (it can fail) |
| `sha2` 0.11 | its output is now `hybrid_array`, which has no `LowerHex` — `format!("{:x}", digest)` stopped compiling | write the digest out byte by byte |
| Compose 1.14 alphas | declare `minCompileSdk 37.2`; plain `compileSdk 37` fails `checkDebugAarMetadata` | `compileSdk { version = release(37) { minorApiLevel = 2 } }` |

**The mistake worth recording.** My first attempt at the merge was `git merge
origin/main`, and it produced conflict markers in **27 files** — which I then
committed. CI returned "0 jobs": a workflow file containing `<<<<<<<` does not
parse, and GitHub silently creates no run. Two more runs were wasted before I
read the YAML instead of the code. The fix was to reset, re-merge, and resolve
`core/Cargo.toml` and `core/Cargo.lock` by hand — the second attempt conflicted
in exactly those two files.

`/tmp/ci.sh` now refuses to commit a rebase in progress or conflict markers in
staged files. It also no longer polls "the newest run on the branch": it waits for
a run whose `headSha` equals the commit it just pushed. Three times this session a
green result was reported for a stale run, and twice a push that created no run at
all was reported as success.

**`compileSdk = 37.2` cannot be written as a decimal.** AGP rejects it with
`Assignment type mismatch: actual type is 'Double', but 'Int?' was expected`, which
says nothing about the block form existing. The official AGP 9 documentation and
the `compileSdk { version = release(37) { minorApiLevel = 2 } }` spec answered it;
a guess would not have.

**Verified:** run `49120485114` — 6/6 green, Rust **342**, Kotlin **47**,
`package: app.tgcloud.drive.agent`, with `main` fully merged into the branch.

## D-056 — The first live upload worked, and the phone exposed two wiring bugs

**Date:** 2026-12-14 · **Phase:** F10 · **Evidence:** device report R15

The round trip ran on the phone, in `TGVault_TEST`:

```
Upload verified: 205458 B sent, 205458 B back, sha256 cd22ea9a001a on both sides, message 18
```

Equal bytes, equal digests, a real message id. This is the first time this app has
uploaded a file to Telegram and read it back, and the check is the bytes — not an
`Ok` from the upload call. `sha256 cd22ea9a001a` was computed twice, once in Kotlin
over the sealed file and once in Rust over the received buffer.

Two things broke in the same session, and both are wiring, not crypto:

**1. Choosing a channel threw the app back to "Signed in".** `showHome` and
`showPicker` were `remember`, not `rememberSaveable`. Android destroys a
backgrounded activity as a matter of routine; the picker's state died with it, the
restored composition fell through to the login screen, and the session was still
open the whole time. Fixed by `rememberSaveable` — and the *choice* now lives in
`UploadTargetStore` (SharedPreferences), because the channel has to outlive the
process too, not only the activity.

**Storing `access_hash` does not break the memory-only rule.** That rule exists
because a hash belongs to a login. `UploadTargetStore` therefore records the
account the hash was fetched under and refuses to restore it for a different one,
and `consume` clears the record on the way out: a target that survived the process
is used once and then re-fetched. A stale hash can cost one failed call that says
"pick the channel again"; it cannot upload to the wrong place.

**2. Closing the app asked for a login code while a session sat in the database.**
`SessionChoice.decide` refused whenever the placeholder row was present alongside a
real id — a rule I wrote in D-049 to avoid "guessing". The phone had exactly that
pair (`6137268747, local-default`), so `ensureSession` returned null and the login
screen appeared. That refusal protected nothing: the placeholder cannot be opened
at all. The rule is now "exactly one *distinct real* id is restored", and the
restore path reports why it failed instead of silently showing sign-in.

Two of the new tests failed first time and both were right: a duplicated id read
as two accounts (`distinct()` added), and the old `placeholderPlusARealAccount`
test still asserted the behaviour that caused this report — that test was rewritten,
with the device evidence in its comment.

**Verified:** run `49147711164` — 6/6 green, Rust **342**, Kotlin **47 → 52**.
**Not yet verified on the phone:** whether the picker now survives a genuine
process death, and whether a cold start reaches the signed-in screen. Both need
the new APK installed and the app backgrounded until Android kills it.

## D-057 — One signing key and a self-update, because "install and uninstall" was the bug

**Date:** 2026-12-14 · **Phase:** F10+ · **Evidence:** device report R15

The user said it plainly: *"saya cape instal copot dan instal copot aplikasi."* That
is a defect report about the delivery mechanism, not a complaint about testing. Every
build was a manual download, and every install required an uninstall, and an
uninstall deletes the app's data — the Telegram session — so every round trip cost a
fresh login.

**Cause, measured not assumed.** Each CI runner generated its own debug keystore, so
three consecutive runs signed with three different certificates
(`ff46cf78`, `fb61e17c`, `d11279f6`). Android refuses to install one over the other.
The `.agent` package suffix had already made old and new builds coexist, which
avoided deletion but not the forced login.

**Fix: a stable key.** `ci/signing/ci-agent.p12` — a test key, RSA 2048, empty
password, self-signed, valid 10 years, certificate SHA-256
`7FAE27B78E192CF3A979B9E8885E27CC03DAA38266DC701044F95799DD2E1812`. CI installs it
and `apk-verify` now **fails** when the built APK's certificate does not match it, so
this cannot regress silently. Verified in run `49152226472`: `stable signing key:
matches (7FAE27B78E192CF3…)`.

**Two things the key must not touch.** It is not the release key: the Gradle config
uses its own `CI_KEYSTORE_FILE` / `CI_KEY_ALIAS` variables, because `KEYSTORE_FILE`
means "the user's release keystore" and sharing the name would have signed a release
with this test key — silently, since both paths only check "is it set". And it is
revisitable: CI prefers `secrets.CI_KEYSTORE_B64` when that secret exists, so moving
the key off the public repository requires no workflow change.

**Accepted cost.** The repository is public, so the key is public, so anyone can sign
an APK Android will accept as an update of `app.tgcloud.drive.agent`. Same class of
accepted risk as D-045, and the same revisit condition: if this build is ever shared,
the key moves to a secret. The alternative — rotating per run — is paid on every
install, and was costing the user real time.

**And the install itself is now in the app.** Diagnostics → *Check for update &
install* fetches the artifact of the newest successful CI run, checks it
([`UpdateInstaller.verdict`], six tests), and hands it to `PackageInstaller`. Refusals
are sentences: not an APK, wrong package, already up to date. Two details that would
otherwise have shipped broken: `HttpURLConnection` does not follow a redirect that
changes host — which is exactly what the GitHub artifact endpoint does — so the hop is
followed by hand, and the bearer token is sent only to `api.github.com` because blob
storage rejects a request carrying both its SAS token and ours.

**Verified:** run `49152226472` — 6/6 green, Rust 342, Kotlin **52 → 58**.
**Not yet verified on the phone:** that the updater actually installs (it needs the
`REQUEST_INSTALL_PACKAGES` grant, which the system asks for once), and that an update
lands on the session intact.

## D-058 — The manifest is written before the first part, and only dropped after the bytes prove it

**Date:** 2026-12-14 · **Phase:** F10+ · **Evidence:** run `49161345561`, gate `gate-multipart`

A multi-part upload has a failure mode a single-part one cannot have. Forty parts go
to forty messages, and the manifest is the only thing that says which message holds
bytes 3,670,016 through 4,194,304. If the manifest is lost the file is not lost — it
is *unreadable*, which is worse, because the bytes are still on Telegram and nothing
points at them.

So the ordering in `FileUploadFlow` is a requirement, not an implementation detail:

1. **Save before the first part.** A manifest written after the upload would be
   useless precisely in the failure it exists for.
2. **Save after every batch,** next to a `flushSession()`. A kill costs one batch of
   four parts, not the file.
3. **Clear only on a matched digest.** Not on "the upload returned Ok", and not on
   "all parts have message ids". An id means Telegram accepted a part; only the
   round trip means the part came back a part.
4. **Read on every app start.** A file uploaded before a restart is the case this
   exists for, so loading it only after an upload would leave the restore path dead.

The file is written through a temp file and a rename, because a half-written JSON
that parses as "no manifest" silently destroys the index it was meant to preserve.

**Second decision in the same commit:** `upload_manifest_json` used to call
`source_still_matches`, which hashes the whole file — on *every* batch. A 100 MB
upload in 25 batches read 2.5 GB of local disk to regenerate data it already had.
The check was not dropped, it moved to where it belongs: `upload_file` verifies the
source against the manifest once before sending, and
`verify_multipart_round_trip` proves the bytes at the end. Re-reading a file to
format the index of that same file was cost without evidence.

**A test that was wrong first.** The first CI run was red because the new test wrote
a 1.5 MB file and asked for 1.5 MB parts, expecting three parts. It compared the
part size with itself. The test now builds a 192 KiB file in 64 KiB parts — three by
arithmetic, not by hope. Kept here because "the test was wrong, the code was right"
is worth as much as the reverse, and the red run is part of the record.

## D-059 — Delete the record first, the messages second

**Date:** 2026-12-14 · **Phase:** F10+ · **Evidence:** run `49215323435`

A drive that can only grow fills its channel with files nobody can remove. Deleting
one has two halves — the local record and the messages in the channel — and only one
of them can fail.

**The order chosen is the one that fails safely.**

| Order | If the second step fails |
|---|---|
| Record, then messages | Messages remain in the channel with no index. A person can delete them by hand. The drive is consistent. |
| Messages, then record | A row remains pointing at messages that no longer exist. The app promises a file it cannot fetch, and nothing inside the app can repair it. |

An orphaned message is a nuisance. A row that lies is a defect. So the nuisance is
chosen deliberately, and `DeleteFlow.Result` reports `removedFromList` and
`partsDeleted` as **separate** facts rather than one boolean — the record going away
is guaranteed, the messages are the part that can fail, and a screen that merged the
two would report "deleted" for a delete that never happened.

**Two taps rather than a dialog.** The parts cannot be recovered: the key is on this
device and the channel copies are the only backup. A button that changes its own
label cannot be dismissed by a misplaced tap, and needs no state that a
recomposition can lose.

**A correction in the same segment.** The library stored `channelId` but not
`access_hash`, so every fetch used the currently selected channel. Upload to A,
switch to B, fetch from A: "file missing", which a user cannot distinguish from real
loss. Rows now carry the whole target, and a test pins that the same channel under
two logins is two different targets — Telegram reissues the hash and the old one
stops working.

## D-060 — 64 MB per file, and exactly what would remove that limit

**Date:** 2026-12-14 · **Phase:** F10+ · **Evidence:** run `49222358634`

The sealing path is in-memory on both sides of the bridge: Kotlin reads the whole
file into a `ByteArray`, Rust copies it into a `Vec`, and the AEAD output is a third
allocation. Peak memory is roughly twice the file size.

Rust already refused anything over 256 MB. **That limit could never fire.** Android's
per-app heap refuses the `ByteArray` long before a 256 MB copy reaches the bridge, so
the real behaviour for a large file was an out-of-memory kill — a crash where the user
expects a message, and one that CI cannot see because CI never uploads from a phone.

**What was done.** The check moved to where it can act: `FileSizeLimit` refuses above
64 MiB, reading the provider's declared size *before* allocating, and checking the
actual length afterwards when a provider reports nothing. The refusal names the file's
size, the limit, and the reason. 64 MiB keeps the peak near 130 MB, which a modest
phone holds with a session open; it is deliberately below what the hardware can do,
because the failure mode of a generous number is someone else's crash.

**What would remove it, measured rather than guessed.** The header carries
`plaintext_size` and `plaintext_sha256`, so the container cannot be written in one
forward pass: both values must be known before the first record is emitted. A
streaming seal is therefore **two passes over the file**, not one —

1. hash the plaintext (sequential read, no allocation proportional to size),
2. emit header, then read→encrypt→write one chunk at a time.

The second pass already exists in spirit: `RecordLayout` and the record loop in
`seal()` are chunk-independent, and `decrypt_file.rs` reads sealed files range-wise.
What does not exist is a `seal_file(reader, writer)` that takes the digest as an
input and never holds the plaintext. That is the change, and it is a change to the
crypto API rather than to the upload path — which is why it is not in this commit.


Until it exists, "up to 64 MB" is a fact and "large files are coming" is not a plan.

### D-060 resolved: the streaming seal exists, and the limit is gone

**Date:** 2026-12-14 · **Evidence:** runs `49224684246`, `49225564587`, `49226947723`

The API described above was built exactly as described, and it turned out to be two
pieces rather than one:

- `tg_crypto::seal_file` (`core/tg-crypto/src/seal_file.rs`) — two passes, writes to
  `<out>.part` and renames, refuses a source that shrank between passes, and removes
  the partial file on error. Range reads of the result were checked against the
  plaintext at offsets derived from the chunk size.
- `encrypt_file_streaming` (`core/tg-ffi/src/encryption.rs`) — the same thing over
  the bridge, taking paths instead of a `Vec<u8>`, returning facts read back from the
  file it wrote rather than facts it intended to write.

The Kotlin side then needed one thing the plan did not mention: **the input has to be
a path.** The sealer reads its input twice, and a content URI stream can be read once,
in order. So `SealedSource` copies the picked document into the app cache first, seals
by path, and deletes the plaintext copy in a `finally` — on success and on failure.

**The limit.** Files whose provider reports a size no longer consult `FileSizeLimit` at
all: they are copied and sealed one chunk at a time, so the heap never holds the file.
The 64 MiB ceiling survives only for the fallback — a provider that reports no size
leaves no choice but to read the stream — and its message now says so instead of
claiming large files are impossible.

**Not resolved by this:** nothing here has run on a phone, and the largest upload
proven on hardware is still 205,458 B. The code that makes a 1 GB file possible
compiles and its pieces are tested; the claim stops there.

## D-061 — the updater could not install anything, and did not say so

**Date:** 2026-12-14 · **Phase:** F10+ · **Evidence:** runs `49228928647`, `49229721608`, `49230406812`

The updater was built to end the install/uninstall cycle: fetch the newest CI APK,
install it over this one, keep the session. Three faults meant it could not, and
none of them produced an error the user could act on.

**1. `versionCode` was the literal 1.** Android refuses an APK whose versionCode is
not greater than the installed one, and `UpdateInstaller.verdict` refuses it earlier
still with "already up to date (build 1)". Every CI build therefore claimed to be
build 1, so every update was rejected — correctly, given a constant as input. The
screen said "already up to date" forever, which reads as a dead updater.

CI now passes `github.run_number` as `APP_VERSION_CODE`, and `apk-verify` reads the
versionCode *back out of the APK* and fails the run if it is not greater than 1. The
env being right proves nothing about the artifact; reading the artifact is evidence.
Run `49230406812` reports `versionCode: 327`.

**2. The run lookup assumed the artifact was alive.** It asked for the newest
successful run on the branch and then requested its artifact. Artifacts expire after
14 days, so a quiet branch turns into "download failed", naming GitHub instead of the
situation. Worse once this branch merges: it stops building, and the updater offers
the same stale build forever. It now walks the last 10 successful runs and uses the
first whose artifact listing succeeds — bounded, because an unbounded walk spends the
60-request hourly budget in one press.

**3. The install result was thrown away.** A `PackageInstaller` session reports its
outcome to the `PendingIntent` it was committed with, after the app has gone to the
background. That intent pointed at `MainActivity`, which ignores it. So installed,
cancelled, blocked, rejected-for-version, and rejected-for-signature all looked
identical from the screen. Now the intent is a broadcast to `InstallResultReceiver`,
which maps the status to a sentence and stores it; the screen reads it on the next
start and on resume. The resume path matters most: a *failed* install does not
restart anything, so it was the quietest failure of the three.

The mapping is pure and tested, including that an unknown status is never reported as
success. A person who believes an update landed when it did not will look for the
cause in the wrong place.

**What this does not prove.** No install has been performed from the phone yet. The
versionCode now rises and is verified from the artifact, the signing key is stable and
verified from the artifact, and the result path is compiled and unit-tested — but the
sentence on the screen after a real in-place update has never been read on hardware.
The next device session should be: press Update, confirm, let it install, then check
that the versionCode in Settings rose and the Telegram session is still signed in.

### D-061 addendum — the updater was downloading the CI logs

**Date:** 2026-12-14 · **Evidence:** runs `49232111554` (red), `49232816546` (green, 330)

After D-061 was written, running the *actual* request against the live API showed two
more faults in the same function. Both would have looked like "download failed" on a
phone, and neither could be caught by the compiler.

**Run ids were taken from any `"id"` field.** The response also carries the
repository's own `id`, which the pattern read as a run id. Every request for that
"run" 404s, so the walk over ten candidates spent its ten tries on nonsense.

**The artifact id was the first artifact in the list.** A run publishes seven — the
logs of each job, the gradle reports, and the APK. The first is `logs-rust-check`.
Pressing Update downloaded a zip of CI logs, and the failure appeared two steps later
as "the download is not an APK", which points at the APK rather than at the choice.

Both parsers are now pure functions (`runIdsFromListing`, `artifactFromListing`) that
the production path calls, and `ApiShapeTest` feeds them trimmed copies of real
responses. The test keeps the naive pattern as an explicit failing case, so the reason
for the URL-based pattern survives a future "simplification" — and records what the
naive pattern actually catches (the two run ids and the repository id, but *not*
`workflow_id` or `check_suite_id`, which the pattern's closing quote excludes). The
first version of that assertion claimed otherwise and failed, which is the healthy
direction: a test that passes on a wrong premise is worth less than one that fails.

Expiry is checked before the download: an expired artifact is still listed and still
answers 410.
