# Performance (measured, not estimated)

## Measurement rules

- APK/`.so` sizes, build times, dependency counts: **CI only**.
- RAM/battery/cold start: **real device only**, from `docs/DEVICE_TEST_PLAN.md`.
  Until a user report exists, those rows stay `[BELUM DIVERIFIKASI]`.

## CI-measured `[HASIL-CI]` — run 48893521958

| Metric | Value |
|---|---|
| APK (debug skeleton, arm64) | **20,756,961 bytes** (~19.8 MiB) |
| `lib/arm64-v8a/libtg_ffi.so` (release, cargo-ndk output) | 612,256 bytes |
| `.so` after AGP debug packaging | 18,857,984 bytes (unstripped debug path) |
| Artifact `tg-cloud-debug-arm64` | 19,922,804 bytes (zip) |
| Budget enforced in `apk-verify` | 40 MiB (debug) |

Notes:
- The debug APK is large mainly because R8 does not run and
  `material-icons-extended` ships all icons. Release uses
  `isMinifyEnabled + isShrinkResources`.
- AGP logged `Unable to strip ... libtg_ffi.so` for the debug path; the
  cargo-ndk release `.so` (612 KiB) is the meaningful size and will be
  re-measured in F8 on the signed release APK.

## Build times `[HASIL-CI]`

| Run | Total workflow | rust-check | android-debug |
|---|---|---|---|
| 48893521958 | ≈13 min | 1 m 16 s | ≈8 min (cold cache) |

Warm-cache timing will be recorded when a subsequent run reuses
`Swatinem/rust-cache` and the Gradle cache.

## Rust vs Kotlin code share

Counted from tracked source files (no vendored code):

| Language | Files | Lines |
|---|---|---|
| Rust (`core/**/*.rs`) | 14 | ≈1,750 |
| Kotlin (`android/**/*.kt`) | 2 | ≈150 |

≈92 % Rust / 8 % Kotlin at F0–F1 (skeleton). This will be recomputed each phase
with an actual command and pasted here; the ratio is expected to move toward
85/15 as UI screens arrive. We will never claim "100 % Rust".

## Device-measured targets (to be filled by user reports)

| Metric | Target | Status |
|---|---|---|
| Idle RAM | < 150 MB | `[BELUM DIVERIFIKASI]` |
| Transfer RAM | < 300 MB | `[BELUM DIVERIFIKASI]` |
| Cold start | < 2 s | `[BELUM DIVERIFIKASI]` |
| 30-min upload battery | measured | `[BELUM DIVERIFIKASI]` |
