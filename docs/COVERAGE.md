# REA Coverage — reading record

Pinned commits and licences (probed 2026-12-11 via GitHub API):

| Repo | Commit | Licence | Files read | Coverage of relevant source |
|---|---|---|---|---|
| tgdrive/teldrive | `eb84a7763855452da991f77aa50593880b366244` | none found (SPDX null) → do-not-copy | 4 Go files + `go.mod` + README + tree | ~15 % (targeted: storage, retry, bot selector, download pool) |
| Mahmud0808/TeleDrive | `ce2692edaa9d21b44f0699c2e3e49ef3ea4e4198` | Apache-2.0 | `libs.versions.toml`, `android/build.gradle.kts`, `TelegramLimits.kt`, `TelegramPacer.kt`, `RemoteFileManifest.kt` | ~20 % (telegram core + build) |
| daveragos/telegrive | `ff6e448425e2beddd60833458963ae0be01b7d6c` | GPL-3.0 → clean-room | `pubspec.yaml`, `android/app/build.gradle.kts`, `TECHNICAL.md`, `DESIGN.md` (partial) | ~10 % (format + build) |
| AKS-Labs/CloudGallery | `9a55b2f5f253420cbd09f581263020f88bd1e24c` | GPL-3.0 → clean-room | `app/build.gradle.kts`, `BotApi.kt`, `TelegramRawApi.kt` | ~15 % (API layer) |
| caamer20/Telegram-Drive | `4d2bc55ae43332f29db38e203d3fc89930a42420` | NOASSERTION → do-not-copy | `Cargo.toml`, `README.md`, `Docs/TDENC2_FORMAT.md`, `resumable_upload.rs`, `db.rs`, `sync_engine/policy.rs` + tree listings | ~12 % (transfer, crypto doc, sync policy) |

## Files deliberately ignored (with reason)

| Repo | Ignored | Reason |
|---|---|---|
| teldrive | generated migrations' SQL bodies, web UI assets | no behaviour relevance to an Android client; UI is web |
| TeleDrive | Compose screens beyond the telegram layer | we design our own UI; layout ideas are visual, not code |
| telegrive | Flutter widget tree, l10n files | Flutter-specific; GPL |
| CloudGallery | Room entities, gallery UI | Bot-API-bound model |
| Telegram-Drive | React frontend, supporter/payment documents | explicitly out of scope (no payments/supporter features) |

## Honest limits

- Reading was **targeted, not exhaustive**; no claim in `docs/rea/*.md` goes
  beyond the files listed above.
- Issue/PR history was **not** read in depth; only the code and in-repo docs.
  This is recorded as a limitation rather than an assumption of absence.
- No reference code was executed; all statements are static reading.
