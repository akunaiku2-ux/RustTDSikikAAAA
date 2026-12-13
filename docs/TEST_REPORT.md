# Test Report

Verification levels used: `[CI-HOST]`, `[CI-LINTAS-TARGET]`, `[EMULATOR]`,
`[PERANGKAT NYATA]`, `[BELUM DIVERIFIKASI]`.

## Current status (2026-12-11)

| Area | Level | Evidence |
|---|---|---|
| Rust unit tests (split/manifest/scheduler/errors/store schema) | `[CI-HOST]` PASS | run `48893521958`, job `rust fmt + clippy + test (host)` |
| Rust property tests (`plan_parts` coverage) | `[CI-HOST]` PASS | same job |
| `cargo fmt --check` | `[CI-HOST]` PASS | same job |
| `cargo clippy -D warnings` | `[CI-HOST]` PASS | same job |
| `cargo deny` (licences/advisories/sources) | `[CI-HOST]` PASS | job `cargo-deny + audit` |
| Cross-compile to `aarch64-linux-android` | `[CI-LINTAS-TARGET]` PASS | job `android debug apk`, cargo-ndk step |
| APK contains only `lib/arm64-v8a` | `[CI-LINTAS-TARGET]` PASS | job `apk verify` |
| `zipalign -c -P 16` (16 KB) | `[CI-LINTAS-TARGET]` PASS | job `apk verify` |
| `apksigner verify` (debug key) | `[CI-LINTAS-TARGET]` PASS | job `apk verify` |
| APK size measured | `[CI-LINTAS-TARGET]` 20,756,961 B | job `apk verify` |
| Gradle lint + JVM unit tests | `[CI-HOST]` PASS (empty suite) | job `android debug apk` |
| Instrumented/emulator tests | `[BELUM DIVERIFIKASI]` | no emulator job yet |
| Real device: install, login, upload, download, stream | `[BELUM DIVERIFIKASI]` | awaiting user report per DEVICE_TEST_PLAN |
| Real Telegram integration | `[BELUM DIVERIFIKASI]` | workflow not yet created (F6) |
| Encryption vectors | `[BELUM DIVERIFIKASI]` | not implemented (F6) |
| Folder Sync matrix | `[BELUM DIVERIFIKASI]` | not implemented (F5/F6) |

## Test suite inventory (what exists today)

- `tg-core-types`: config validation, SHA-256 hex round-trip.
- `tg-chunk`: empty/small/large split planning, manifest round-trip + validator,
  property test that part boundaries cover the file exactly.
- `tg-botpool`: flood-wait exactness, never select cooling, resting threshold,
  circuit breaker, AIMD, token bucket, property test over bot counts/waits.
- `tg-telegram`: error classification, fake client injection, range clamping.
- `tg-store`: migration creates all tables, idempotent migration.
- `tg-ffi`: ping version, config JSON validity.

Counts are reported by `cargo test` in the CI log; no number is quoted here that
was not produced by a run.
