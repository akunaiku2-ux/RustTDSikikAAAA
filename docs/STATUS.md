# STATUS — TG Cloud

_Updated: 2026-12-11 (session 1) · Phase: **F0 Bootstrap (in progress)**_

## Current phase: F0 — Bootstrap repo + CI

| Item | State | Evidence |
|---|---|---|
| Repo structure (core/, android/, docs/, .github/) | DONE (files written) | this repo |
| Rust workspace (14 crates, logic + tests) | DONE locally-written; CI pending | — |
| Android skeleton (Compose M3, arm64-only config) | DONE locally-written; CI pending | — |
| `ci.yml` (8 jobs incl. locks bootstrap, verify, report) | DONE (written); **not yet run** | — |
| Pinned GitHub Actions (SHA-verified via API) | DONE | see DECISION_LOG §Pin |
| `docs/REPO_SETUP.md`, `SIGNING_SETUP.md`, `AGENT_CAPABILITIES.md` | DONE | — |
| CI green + debug APK artifact | **NOT YET — first push pending** | — |

## What is NOT verified yet (honesty ledger)

- No GitHub Actions run has executed for this code. Nothing here is
  `[HASIL-CI]` yet; treat all F0 claims as `[TERVERIFIKASI-KODE]` (written code)
  or `[HIPOTESIS]` (expected behaviour).
- No APK exists yet; no artifact, no device test.

## Open issues / risks

1. First CI run may reveal compile errors (no local Rust/Gradle toolchain in the
   agent sandbox). Fixes go through the CI feedback loop, max 5 attempts per
   problem (Section 2.2).
2. `workflows` permission for the agent token is unverified — see
   `docs/AGENT_CAPABILITIES.md`.
3. `cargo-deny` config and dependency versions were chosen against upstream
   HEADs on 2026-12-11; `bootstrap-locks` pins them on first run.

## Next steps (in order)

1. Push F0 to the agent branch; watch `ci.yml`; fix until green.
2. Record run URL + id + SHA + artifact name here and in DECISION_LOG.
3. Commit `Cargo.lock` via `bootstrap-locks`; switch builds to `--locked`.
4. F1 REA documents (`docs/rea/*`, COVERAGE, SYNTHESIS) — findings already
   gathered; write-up pending.
5. F2 spikes (grammers vs TDLib, rusqlite vs sqlx, librqbit) with measured
   CI evidence.

## Session protocol for a resumed session

Read in this order: `docs/STATUS.md` → `docs/DECISION_LOG.md` →
`docs/COVERAGE.md` (as created in F1) → open issues → last CI run. Continue.
