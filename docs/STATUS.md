# STATUS — TG Cloud

_Updated: 2026-12-11 (session 1) · Phase: **F2 CLOSED → F3 core implementation next**_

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

### F1 — REA · **CLOSED**
Run `48894474872` · commit `a03f4cf` · **success** · tag `gate-f1`.
`docs/rea/` complete for all five repos + SYNTHESIS + COVERAGE + LICENSE-NOTES.

### F2 — Architecture spikes · **CLOSED**
Run `48895807972` · commit `54968f19` · **success** · tag `gate-f2`.

Measured `[HASIL-CI]`:
- grammers 0.12.0 full stack compiles for `aarch64-linux-android` and links to
  **483,296 bytes** (release, opt-level=z, lto=thin, strip).
- uniffi bridge alone: 613,032 bytes.
- grammers stack cold compile: 29.6 s.
- Decision `D-011`: grammers chosen; `D-012`: own `Session` over rusqlite (no
  libsql); `D-014`: rusqlite 0.44 bundled; `D-017`: 3 unmaintained crates in the
  uniffi *build-time* tree, recorded as warnings.
- Upstream risk recorded: `Lonami/grammers` GitHub repo archived 2026-02-10,
  development on Codeberg; mitigations = vendoring + `TgClient` trait boundary.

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

## Next steps (F3)

1. `tg-telegram`: implement `Session` on rusqlite (encrypted blob), connection
   wrapper around `SenderPool`/`Client`, `TgClient` impl, error mapping from
   `InvocationError` → `ErrorKind` (unit-tested with a fake).
2. `tg-chunk`: wire per-part SHA-256 + chunk ledger.
3. `tg-transfer`: job state machine (Waiting/Running/Cooldown/NetworkWaiting/
   Failed) with `Clock` injection, resumable checkpoints.
4. Keep every step small: each increment must land with a green CI run.
