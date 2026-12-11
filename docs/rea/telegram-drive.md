# REA — `caamer20/Telegram-Drive`

**Pinned commit:** `4d2bc55ae43332f29db38e203d3fc89930a42420` (2026-11-29, main)
**License:** GitHub reports `NOASSERTION`; **no root `LICENSE`/`COPYING` found
via contents API at this commit** (README references a license file). Therefore
this repository remains **do-not-copy** (§6 of the prompt). Everything below is
a behavioural reading of public code; no code, text, translation, asset, logo
or brand name is reused. **Our product name is "TG Cloud", not "Telegram Drive".**

**Stack:** Tauri 2 + Rust + React/TypeScript (desktop), Android build separate.
`app/src-tauri/Cargo.toml` (read at pinned SHA): version 4.2.1, Rust 1.92,
`grammers-client` from a git revision (`d07f96f`), tokio "full", actix-web
4.18.2, chacha20poly1305 0.10, argon2 0.5, hkdf.

---

## a) Upload/download + flood wait `[TERVERIFIKASI-KODE]` `app/src-tauri/src/resumable_upload.rs`

- `PART_BYTES = 512 KiB` — every part but the last.
- `RESUMABLE_FROM_BYTES = 10 MiB` — smaller files use Telegram's single-request
  form and are simply re-sent.
- `WORKERS = 4` concurrent parts.
- `SESSION_MAX_AGE_SECS = 12 h` — Telegram discards unfinished parts; older
  records are not worth verifying.
- `CHECKPOINT_INTERVAL = 1 s` — confirmed progress written to disk at most once
  per second and always at the end of an attempt.
- `RACY_SOURCE_WINDOW_SECS = 2` — a source modified within 2 s of upload start
  is **never resumed** (mtime can be unchanged despite edits). Excellent
  correctness detail.
- Resume verifies by **re-deriving the bytes** of the confirmed prefix and
  comparing against a stored `prefix_sha256`; mismatch → restart.
- `parts_unusable()` treats `FILE_PART*` / `FILE_ID_INVALID` as "start over".
- Upload session record is keyed by SHA-256 of
  `record_kind \0 folder \0 path \0 variant`, so the same file uploaded to two
  folders or in two forms does not collide.

**Our adaptation:** same three guards (size+mtime fingerprint, prefix hash
verification, 12 h staleness) but stored in our SQLite `jobs`/`job_parts` with a
HLC, and with per-part SHA-256 rather than only a prefix hash.

## b) Queue persistence & status modelling

Their store is an embedded SQLite accessed through `db.rs`:
`type DbConnection = Arc<Mutex<sqlite::Connection>>` and every operation runs on
Tauri's blocking pool so the mutex never crosses an await. Statuses visible in
the code include upload sessions, traffic pacing and cooldown states.

**Our design:** statuses are an explicit enum (`Waiting`, `Running`, `Paused`,
`Cooldown`, `NetworkWaiting`, `VaultLocked`, `Failed(reason)`, `Done`) in Rust
and mirrored to Kotlin as a sealed type via UniFFI. Their `Arc<Mutex<Conn>>`
pattern is *not* adopted: we use a dedicated blocking DB task + `rusqlite` to
avoid async/SQLite lock coupling.

## c) Verified download & atomic publish

Their approach (README + code): temporary private file → exact size check →
atomic publish (rename). **Adopted** in `docs/ARCHITECTURE.md §15.2`; we add
per-part SHA-256 verification before publish.

## d) Saved Messages as home + channels as folders

Saved Messages is the default location; channels act as folders. Metadata for
desktop is documented as local, which is exactly the **cross-device consistency
weakness** we close with the snapshot + oplog + HLC design (§14.3–14.4).

## e) 2,000,000,000-byte object cap

The app enforces a 2 GB object ceiling without splitting. **We close this**:
parts of 1.9 GB with a manifest, so a 100 GB file is fine.

## f) TDENC2 format `[DARI-DOKUMENTASI]` (`Docs/TDENC2_FORMAT.md`)

Frozen v2 envelope: header + records + a 68-byte final record;
XChaCha20-Poly1305; Argon2 vaults (`TDVLT2`/`TDREC2`); chunk sizes 64 KiB–16 MiB;
header ≤ 64 KiB; 1–8 key slots; resumable upload journal; crypto vector manifest.
"Fail closed" for operations that cannot handle encrypted objects.

**We do not implement TDENC2** (license unverified + user approval required by
§26). We design our own format (`docs/ENCRYPTION_SPEC.md`) with the same
*properties*: versioned header, per-chunk AEAD, random-access seek, key slots
(vault / file passphrase / both), optional name+MIME protection, recovery
bundle, published test vectors.

## g) Folder Sync (three-state)

README describes comparing local now / remote now / last successful sync, with
conflict choices Keep Local / Keep Remote / Keep Both, a >50% mass-deletion
guard, nested-mapping protection, duplicate remote paths, forbidden temp names,
incomplete remote scans and a 50,000-message-per-channel limit. Code read:
`app/src-tauri/src/sync_engine/policy.rs` — `SyncPreferences` defaults ignore
`.git/`, `node_modules/`, `.DS_Store`, `propagate_deletions = false`,
`pause_on_conflicts = true`, `adopt_matching_files = false`; validation caps at
128 patterns × 256 bytes; `.td-sync-tmp` is always ignored.

**Our adaptation** (§17.5 / `docs/SYNC_SPEC.md`): identical safety posture
(never silent overwrite, dry-run, mass-delete guard, atomic downloads) but the
remote truth is **our oplog/snapshot index**, not a history scan — which removes
their 50k-message ceiling.

## h) Streaming

HLS/fMP4 with remux/transcode fallback; needs MP4 `moov` at the head for direct
streaming. **We do** loopback HTTP with full Range support and an optional
"optimise for streaming (faststart)" step before upload (§15.6).

## i) Android share-sheet / foreground transfer / publish

Intake via share sheet into a foreground transfer, publish via MediaStore.
Adopted in §18.5 / §15.7.

## j) Testing structure

Their testing is **journey/end-to-end oriented** (no large unit suite); the
README's `TESTING.md` describes user journeys. We adopt the journey framing for
`docs/TEST_REPORT.md` while adding Rust unit/property/fuzz tests that they lack.

## k) Multi-account / bot pool?

Not visible in the README; code read shows a single `grammers_client::Client`
per workspace (`workspace::AccountGuard`), i.e. **multi-workspace, not a bot
pool**. No multi-bot parallelism observed. This is the gap `teldrive` fills and
that we implement in `tg-botpool`.

---

## Weaknesses to close (their README claims, verified where possible)

| Weakness | Our closure |
|---|---|
| Desktop-local metadata → weak multi-device consistency | snapshot+oplog in channel + HLC (§14.3–14.4) |
| 2 GB object cap without split | parts + manifest (§14.1–14.2) |
| Encrypted objects fail-closed for preview/thumbnail/HLS/rename | local encrypted thumbnails, random-access encrypted streaming, encrypted manifest |
| No independent crypto audit | vectors, property tests, fuzz, honest warnings (§19.7) |
| Direct streaming needs head `moov` | Range/seek tests + optional faststart (§15.6) |
| Folder Sync 50k message ceiling | index-based remote truth (§17.5) |
| HEIC preview needs FFmpeg off macOS | Android `ImageDecoder` (§17.4) |

## Scores

| Feature | Stability | Lightness | Complexity | License risk |
|---|---|---|---|---|
| Resumable upload guard design | 5 | 5 | 3 | 5 (unclear license) |
| Atomic verified download | 5 | 5 | 2 | 5 |
| TDENC2 envelope concept | 4 | 3 | 5 | 5 (not adopted) |
| Folder Sync safety policy | 4 | 3 | 5 | 5 |
| Tauri/React desktop stack (rejected) | 5 | 1 | 4 | — |
