# Architecture

Status: F0/F1 design baseline. Crate skeletons exist and compile/test in CI
(run `48893521958`); transport implementation lands in F3 after the F2 spike.

## 1. Layering

```
┌──────────────────────────────────────────────────────────────┐
│ Kotlin (android/app + core-bridge)                           │
│  Compose M3E screens · ViewModels · Services · Keystore      │
│  No business logic. Consumes UniFFI async calls + Flows.     │
└───────────────────────────────┬──────────────────────────────┘
                                │ UniFFI (simple DTOs, typed errors)
┌───────────────────────────────▼──────────────────────────────┐
│ Rust core (core/*)  — single source of truth                 │
│  tg-telegram  wire (grammers/TDLib)  tg-botpool  scheduler    │
│  tg-chunk     split/manifest/hash    tg-transfer queue/resume │
│  tg-store     SQLite                 tg-index    snapshot/oplog│
│  tg-sync      HLC + Folder Sync      tg-stream   loopback HTTP │
│  tg-torrent   librqbit               tg-fetch    HTTP(S) intake│
│  tg-backup    rules/retention        tg-cache    LRU policy    │
└──────────────────────────────────────────────────────────────┘
```

## 2. Data flow — upload

`SAF/file → streaming SHA-256 (tg-chunk) → dup check (tg-store) → optional
per-chunk encryption (F6) → split plan (1.9 GB parts, 512 KiB chunks) →
`tg-transfer` job (SQLite checkpoint every second) → `tg-botpool` selects a bot
per **part** → `tg-telegram` uploads saved parts → message posted to channel →
manifest document written → oplog `#tgc_op create` appended → index updated`.

## 3. Data flow — download / stream

`manifest (SQLite or channel) → tg-transfer → tg-telegram range reads →
per-part SHA-256 verify → temp file → exact size check → atomic rename`.
Streaming: `player → http://127.0.0.1:<rand>/s/<session-token> → tg-stream
maps Range → (part, chunk) → tg-cache (LRU) → tg-telegram → decrypt → bytes`.

## 4. Part & manifest format (§14)

Part size **1,900,000,000 B**; chunk 512 KiB. Manifest v1 (JSON):

```json
{"v":1,"file_id":"uuid","name":"...","size":0,"mime":"...","mtime_unix_ms":0,
 "sha256":"64-hex","chunk_size":524288,
 "parts":[{"index":0,"size":0,"sha256":"64-hex","channel_id":null,
           "message_id":null,"tg_file_id":null}],
 "folder_id":null,"tags":[],"created_by_device":"...","hlc":"..."}
```

Implemented in `core/tg-chunk` with a strict `validate()` (index continuity,
sum of part sizes == file size, hex well-formedness).

## 5. Index in the channel (§14.3)

- Oplog messages tagged `#tgc_op` carrying `{hlc, device_id, op_kind, payload}`.
- Periodic snapshot document (pinned) = full index; rebuild = snapshot + replay
  of later oplog entries; if the snapshot is bad, scan tagged messages.
- Never scans the whole channel history.

## 6. SQLite schema (§14.5)

Implemented in `core/tg-store` (`MIGRATION_V1`): `accounts`, `channels`, `bots`,
`folders`, `files`, `parts`, `jobs`, `job_parts`, `oplog`, `sync_mappings`,
`sync_state`, `cache_entries`, `settings`, plus indexes on folder/sha/state.
WAL enabled. FTS5 table lands with the search feature (F5).

## 7. Error handling table (Telegram)

| Error | Class | Action |
|---|---|---|
| `FLOOD_WAIT_X` / `SLOWMODE_WAIT_X` | rate-limit | bot → `Cooling` until exactly X (+0–10%), part re-queued to another bot, AIMD ×0.5 |
| `PEER_FLOOD` | permanent | disable source for that operation, warn user |
| `USER_DEACTIVATED*` | permanent | disable bot/account, surface reason |
| `AUTH_KEY_*`, `SESSION_PASSWORD_NEEDED` | auth | re-login prompt, do not retry blindly |
| `CHAT_WRITE_FORBIDDEN` | permanent | disable channel, surface reason |
| `FILE_PART_*_INVALID`, `FILE_ID_INVALID` | permanent | discard upload session, restart file |
| `MSG_ID_INVALID` | transient | retry with fresh id |
| `*_MIGRATE_X` | transient | update DC, reconnect, retry once |
| timeout/connection | transient | exponential backoff + full jitter, max 5 |

Classification lives in `core/tg-telegram::classify_error` (unit-tested).

## 8. Concurrency defaults

Global 3–4 parts, per bot 1–2 parts, 3–4 chunk readers per part, ≤20 channel
messages/min/bot (AIMD-scaled). Tokio worker threads 2–4. All configurable via
`AppConfig` and validated.

## 9. Security boundaries

- Loopback server binds `127.0.0.1` only, random port, random per-session token.
- Secrets (api_hash, bot tokens, keys) never in logs; Keystore-wrapped at rest.
- `allowBackup=false`, `usesCleartextTraffic=false` (loopback exception only).
- No telemetry, no crash upload, no developer backend.

## 10. arm64-only

`abiFilters += "arm64-v8a"`, packaging excludes other ABIs, and CI fails if the
APK contains any `lib/` path other than `lib/arm64-v8a/` (proven in
`apk verify` job).
