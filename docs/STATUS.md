# STATUS — TG Cloud

_Updated: 2026-12-11 (session 1) · Phase: **F0 CLOSED → F1 REA in progress**_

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

### F1 — REA · **IN PROGRESS**
Ephemeral evidence gathered for all five repos (see `docs/rea/*.md`, being written now).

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

## Next steps

1. Write `docs/rea/*.md` for all 5 repos + `SYNTHESIS.md` + `teldrive-botpool.md`
   + `telegram-drive.md`; fill `COVERAGE.md` percentages.
2. F2 spikes: grammers vs TDLib, rusqlite vs sqlx (CI compile + size only).
3. F3 core implementation in small verified increments.
