# F1 SYNTHESIS — cross-repo feature matrix and decisions

Sources: `teldrive`, `TeleDrive`, `telegrive`, `CloudGallery`, `Telegram-Drive`
(all at the pinned commits in `docs/COVERAGE.md`). Every claim below traces to
`docs/rea/<repo>.md`, which cites file paths. **No code is copied**; see
`docs/LICENSE-NOTES.md` for the licence gate per repo.

## 1. Feature matrix

| Capability | teldrive | TeleDrive | telegrive | CloudGallery | Telegram-Drive | **TG Cloud** |
|---|---|---|---|---|---|---|
| Transport | MTProto (gotd) | TDLib | TDLib | **Bot API** | MTProto (grammers) | MTProto (grammers/TDLib, F2) |
| Large file split | 512 KiB parts | 512 KiB parts | caption parts | ✗ (50 MB Bot cap) | 512 KiB parts | 512 KiB chunks, 1.9 GB parts |
| Per-part hash | ✗ (size only) | ✗ | ✗ | ✗ | prefix hash | **SHA-256 per part** |
| Resume after crash | job queue | Room + queue | drift queue | ✗ | 12 h session + prefix verify | SQLite jobs + prefix verify |
| Flood wait handling | transient retry | global hold + token bucket | TDLib-managed | ✗ | cooldown status | **exact cooldown + AIMD + circuit breaker** |
| Multi-bot pool | **yes** (per-op counter) | ✗ | ✗ | ✗ | ✗ | **yes (least-loaded, never cooling)** |
| Channel-resident index | ✗ (Postgres) | ✗ | **yes** (tgindex2) | ✗ | ✗ | **yes (snapshot + oplog + HLC)** |
| Cross-device conflict | ✗ | ✗ | ✗ | ✗ | Folder Sync 3-state | **HLC + LWW + tombstones** |
| Range streaming | server-side | ✗ | media_kit | ✗ | HLS/fMP4 | **loopback Range server** |
| Client-side encryption | contentcrypto | ✗ | ✗ | ✗ | TDENC2 | **own format (not TDENC2)** |
| Torrent → storage | ✗ | ✗ | ✗ | ✗ | ✗ | **librqbit pipeline** |
| Link → storage | ✗ | ✗ | ✗ | ✗ | ✗ | **HTTP(S) stream → parts** |
| Android UI | ✗ (web) | **Compose M3E** | Flutter | Compose | Tauri desktop | **Compose M3E, thin** |
| License usable for reuse | none found → no | **Apache-2.0 → study only** | GPL-3 → no | GPL-3 → no | NOASSERTION → no | Apache-2.0 |

## 2. "Take the IDEA from X" (never the code)

| Idea | From | Where it lands |
|---|---|---|
| Transient-vs-permanent error taxonomy; no retry for non-idempotent calls | teldrive (`retry.go`) | `tg-telegram::classify_error`, `tg-botpool` |
| Per-(account, operation) bot counters | teldrive (`selector.go`) | `tg-botpool::BotPool` |
| Document-location cache with TTL | teldrive (`download_pool.go`) | `tg-telegram` (F3) |
| Token-bucket pacer + **global** flood hold | TeleDrive (`TelegramPacer.kt`) | `tg-botpool::TokenBucket` + account hold |
| Premium vs regular part-count ceilings | TeleDrive (`TelegramLimits.kt`) | `AppConfig.part_size_bytes` |
| Index copy stored in the channel | telegrive (`tgindex2`) | `tg-index` snapshot |
| 16 KB page alignment enforced in the build | telegrive (`build_tdlib_android.sh`) | CI `zipalign -P 16` + ELF check |
| Lenient JSON models | CloudGallery (`TelegramRawApi.kt`) | `#[serde(default)]` in `tg-telegram` |
| Explicit HTTP timeouts everywhere | CloudGallery (`BotApi.kt`) | `tg-fetch`, `tg-stream` |
| Resumable upload with prefix verification + racy-source guard | Telegram-Drive (`resumable_upload.rs`) | `tg-transfer` |
| Atomic verified publish | Telegram-Drive (README/code) | `tg-transfer` |
| Three-state folder sync safety policy | Telegram-Drive (`sync_engine/policy.rs`) | `tg-sync` (`docs/SYNC_SPEC.md`) |
| Fail-closed rule for encrypted objects | Telegram-Drive docs | `tg-chunk`, `tg-stream` |

## 3. Weaknesses we must close (and how)

1. **Weak cross-device consistency** (all five) → channel snapshot + oplog + HLC.
2. **2 GB object ceiling or Bot API 50 MB ceiling** → 1.9 GB parts + manifest.
3. **No per-part integrity** (four of five) → SHA-256 per part, verified before publish.
4. **No explicit flood-wait state machine** (most) → `Cooling`/`Resting` with exact deadlines.
5. **No multi-bot parallelism** except teldrive → our `BotPool` with circuit breaker + AIMD.
6. **Caption-bound metadata** (telegrive/TeleDrive) → JSON manifest document with a strict validator.
7. **Encrypted objects break previews/streaming** (Telegram-Drive) → encrypted thumbnails, random-access chunk decryption.
8. **History scans as remote truth** (Telegram-Drive Folder Sync) → index-based remote truth.
9. **No torrent/link intake** (all five) → `tg-torrent`, `tg-fetch`.

## 4. Verified Telegram limits & behaviours (used to set defaults)

| Limit | Value used | Source / status |
|---|---|---|
| Upload chunk size | 512 KiB | `[TERVERIFIKASI-KODE]` teldrive, TeleDrive, Telegram-Drive |
| Parts per file (regular / premium) | 4000 / 8000 | `[TERVERIFIKASI-KODE]` TeleDrive `TelegramLimits.kt` |
| Max object size (regular / premium) | 2 GB / 4 GB | `[TERVERIFIKASI-KODE]` Telegram-Drive cap + TeleDrive arithmetic |
| Default part size chosen | **1,900,000,000 B** | below both ceilings, leaves encryption envelope room |
| Caption limit | 1024 / 2048 | `[TERVERIFIKASI-KODE]` TeleDrive |
| Concurrent parts per upload | 4 | `[TERVERIFIKASI-KODE]` teldrive, Telegram-Drive |
| Delete batch | 100 messages | `[TERVERIFIKASI-KODE]` teldrive |
| Channel messages | ≤20/min (design) | `[HIPOTESIS]` conservative; calibrate on device |
| Bot API document cap | 50 MB | `[DARI-DOKUMENTASI]` Telegram |

## 5. Architecture decisions that follow from this synthesis

Recorded in `docs/DECISION_LOG.md`; the short version:

- **Rust owns** splitting, hashing, manifests, scheduling, indexing, encryption,
  streaming and torrents. Kotlin owns **only** Android surfaces.
- **SQLite (rusqlite, bundled)** is the local index; the channel holds
  snapshot + oplog so a reinstall can rebuild.
- **Part size 1.9 GB** with a manifest, never a single 2 GB blob.
- **No TDENC2 compatibility**; our own format, documented and test-vectored.
- **arm64-v8a only**, one APK, 16 KB aligned, verified in CI (already green).

## 6. Coverage note

This synthesis is based on a **partial but targeted** reading of each repository
(the files listed in `docs/COVERAGE.md`), chosen by the prompt's reading order
(README → manifest → entry point → network → storage → transfer → UI → tests).
Percentages are stated honestly per repo; anything unread is listed there and is
**not** claimed as understood.
