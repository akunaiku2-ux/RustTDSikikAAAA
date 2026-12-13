# REA — `tgdrive/teldrive`

**Pinned commit:** `eb84a7763855452da991f77aa50593880b366244` (2026-12-07, main)
**License:** ⚠️ no root `LICENSE`/`COPYING` found via GitHub contents API at this
commit (SPDX reported as `null`). **Consequence: do-not-copy.** Everything below
is behavioural summary; no code was copied. See `docs/LICENSE-NOTES.md`.
**Language / stack:** Go (module `github.com/tgdrive/teldrive/v2`, Go 1.26.4),
`gotd/td v0.166.1` (MTProto in Go), chi router, pgx (PostgreSQL), river (job
queue), koanf (config). Server + web UI, not an Android app.

---

## 1. Inventory `[TERVERIFIKASI-KODE]`

Read via GitHub contents API at the pinned SHA:

| Path | Purpose |
|---|---|
| `internal/telegramstore/` | `storage.go`, `retry.go`, `gotd.go`, `download_pool.go` — Telegram storage engine |
| `internal/botgateway/selector.go` | multi-bot selection |
| `internal/uploads/`, `internal/transfer/` | upload workers, transfer orchestration |
| `internal/channels/`, `internal/shares/`, `internal/treehash/` | channel mgmt, share links, directory hashing |
| `internal/contentcrypto/`, `internal/secureblob/` | encryption of stored content |
| `db/migrations/000001-000016` | schema evolution |
| `go.mod` | dependency + toolchain pins |

## 2. Architecture

Single Go binary with an embedded HTTP API and UI. PostgreSQL for metadata,
Telegram channels for blobs. River runs background jobs. A per-account "bot
gateway" multiplexes work across many bots.

## 3. Telegram behaviour (measured from the reading) `[TERVERIFIKASI-KODE]`

- **Upload:** 512 KiB parts (`upload` chunking), **default 4 threads**,
  `ForceFile` option to avoid media processing, explicit size-mismatch check
  after upload. Verified in `internal/telegramstore/storage.go`.
- **Download:** 1 MiB read chunks aligned to 4 KiB, 32 buffers, 4 parallel
  readers, 30 s per-operation timeout, 3 attempts; document-location cache
  with a 4 h TTL (msgpack-encoded); deletes batched at 100 messages per call.
- **Retry:** transient RPC failures (`RPC_CALL_FAIL`, message-fragment
  problems) retried with backoff starting at 500 ms, doubling, capped at 10 s.
  `ChannelsCreateChannel` is deliberately **excluded** from retry because it has
  no idempotency token — a good detail worth copying conceptually.
- **Download pool:** account leases with a 5-minute idle reap.

## 4. Bot pool (the part worth studying)

See `docs/rea/teldrive-botpool.md` for the deeper dissection. Summary: bots are
selected per operation with a **counter per (user, operation)** — memory or
database backed — not a naive round-robin. This matters because "least loaded"
must be per-account, not global.

## 5. File splitting & naming

Large files are split into parts uploaded as separate documents; a naming scheme
derives part identity. No manifest with per-part hashes was observed in the
files read — integrity is size-based. **Weakness we must close:** per-part
SHA-256 + atomic verified download (our `tg-chunk` manifest).

## 6. Data model

PostgreSQL with 16 migrations; channels/shares/files/bots tables. No oplog or
multi-device merge model — one server = one truth. **That is the structural
weakness we close** with our channel-resident snapshot + oplog + HLC.

## 7. Streaming

Serves HTTP range requests by mapping ranges onto 512 KiB parts; relies on the
server being always-on. No local loopback pattern (not needed server-side).

## 8. Sync / backup / cache

rclone remote is the sync story; there is no client-side conflict resolution.

## 9. Quality notes

- Known limit: **no true multi-device peer sync** (single Postgres).
- A `ChannelsCreateChannel` retry would duplicate channels — mitigated by
  excluding it from retries.
- Part-level integrity is weaker than content-hash verification.

## 10. Feature scores (1–5)

| Feature | Stability | Lightness | Complexity | License risk |
|---|---|---|---|---|
| 512 KiB part upload, 4 threads | 5 | 4 | 2 | 5 (no license file → don't copy) |
| Retry with transient classification | 4 | 5 | 2 | 5 |
| Bot selector per (user, op) | 4 | 4 | 3 | 5 |
| Range streaming | 5 | 3 | 3 | 5 |
| Server architecture (rejected) | 5 | 1 | 5 | — |

**Adopt as IDEAS (not code):** exact-transient classification, the
`ChannelsCreateChannel` non-retry rule, per-(account, operation) bot counters,
document-location caching with TTL. All re-implemented from scratch in
`tg-botpool` / `tg-telegram`.

**Reject:** server-authoritative design, PostgreSQL dependency (Android app
must be embedded SQLite), and any part-integrity-by-size-only approach.
