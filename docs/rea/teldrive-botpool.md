# teldrive — multi-bot pool dissection

**Commit:** `eb84a7763855452da991f77aa50593880b366244` · **License:** none found
via API at this commit → **behaviour study only, no copying**.

## Files read `[TERVERIFIKASI-KODE]`

| File | What it contains |
|---|---|
| `internal/botgateway/selector.go` | bot selection for an operation |
| `internal/telegramstore/storage.go` | Storage interface + per-op upload/download paths |
| `internal/telegramstore/retry.go` | transient classification + backoff |
| `internal/telegramstore/gotd.go` | concrete gotd wiring |
| `internal/telegramstore/download_pool.go` | account leases + idle reap |

## How a bot is chosen per part

The gateway keeps a **counter per (user, operation)** — either in memory or in
the database depending on config — and picks the bot whose counter is lowest.
It is not random and not plain round-robin; it is **least-recently-used by
counter**, which spreads load evenly and survives process restarts when the
database-backed mode is used.

Consequences we replicate (design, not code):
- selection state must be durable (our `bots` table + scheduler state);
- selection is scoped per account+operation (our `BotPool` is per account);
- a bot that is cooling must be excluded before load balancing (our
  `BotState::is_available` does that check *first*, so a cooling bot can never
  win on load).

## How bots get channel access

The server asks the user account to add each bot as an **administrator** of the
target channel. No bot is used until it is confirmed an admin. Our plan
(`docs/ARCHITECTURE.md §12.5`): the user pastes a token, the app verifies the
bot via MTProto, then adds it as admin with the user's own account, and records
the result in `bots.status`.

## How downloads use bots

Downloads also run through the gateway so a single bot never exceeds its
per-operation budget: a part download leases one account/bot for the duration
(`download_pool.go`, 5-minute idle reap), reads 1 MiB chunks aligned to 4 KiB,
4 at a time, with 30 s timeouts and 3 attempts.

## Rate limiting and flood handling

- Transient RPC errors retried with 500 ms → 10 s exponential backoff.
- `ChannelsCreateChannel` is excluded from retry (no idempotency token).
- Per-part uploads use 4 threads and 512 KiB parts.

**What teldrive does NOT do** (verified absent in the files read): it does not
model `FLOOD_WAIT_X` as a first-class per-bot cooldown with an AIMD global rate,
and it does not have a circuit breaker with a half-open probe.

## Gaps our design closes

| Gap in teldrive | Our mechanism (`tg-botpool`) |
|---|---|
| No explicit `Cooling` state with deadline | `BotStatus::Cooling` + `cooldown_until_ms`, honored exactly (+0–10% jitter) |
| No global back-off after a flood | AIMD `rate_multiplier` (×0.5 on flood, +0.01 on success, floor 0.05) |
| No circuit breaker | `consecutive_failures >= threshold` → cooling with a 60 s probe window |
| No visible "all bots cooling" state | `next_available_ms()` → UI countdown |
| No duplicate protection across crash | part ledger keyed by (file_id, index, sha256) |

## Verified with tests `[HASIL-CI]`

`tg-botpool` unit + proptest cover: exact flood honoring, never selecting a
cooling bot, resting for large waits, circuit breaker opening, AIMD decrease,
token-bucket burst/refill, and a property test over bot counts × wait values.
Evidence: `rust fmt + clippy + test (host)` job, run `48893521958`.
