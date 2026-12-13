# CI Architecture

## Workflows

| File | Trigger | Jobs |
|---|---|---|
| `ci.yml` | push to `agent/**`, `arena/**`, `dev`, `main`; PR to `main` | bootstrap-locks (agent/arena/dev only), rust-check, rust-supply-chain, android-debug, apk-verify, report |
| `release.yml` | tag `v*` | build-release (Rust + Gradle release, sign, verify, checksum), publish (GitHub Release) |
| `ref-inventory.yml` | manual (`workflow_dispatch`) | shallow-clone 5 reference repos at pinned SHAs, upload metadata only |
| `nightly.yml` (planned F7) | schedule | long property tests, fuzz, size report |
| `integration-telegram.yml` (planned F6) | manual + protected Environment | opt-in real Telegram test, skipped without secrets |

## Agent feedback loop (important)

The agent sandbox cannot download raw Actions logs or artifacts (they are served
from Azure Blob, outside the allowlist). Proven workaround, shipped in `ci.yml`:

1. Each job tees output to `ci-logs/*.log` and uploads `logs-<job>` artifacts.
2. The `report` job merges them into `ci-report.md`, **redacts** token-like
   strings, writes `$GITHUB_STEP_SUMMARY`, and pushes `reports/<run_id>.md` to
   the **`ci-feedback` branch** (last 30 kept). This runs only on push to
   agent/arena/dev/main — never for fork PRs.
3. Failing jobs emit `::error title=<job>/<file>::<error lines>` annotations,
   which are readable through `gh api .../check-runs/<id>/annotations`.

This is a deliberate, documented deviation (§3.5 of the prompt allows it).

## Security posture

- All actions pinned to full commit SHAs (table in `docs/DECISION_LOG.md` §D-003).
- `permissions: contents: read` globally; `contents: write` only in
  `bootstrap-locks` and the release `publish` job.
- No `pull_request_target`, no `workflow_run`.
- `persist-credentials: false` wherever the job does not push.
- `concurrency` cancels superseded runs.
- `timeout-minutes` on every job.
- No `curl | sh`: tools installed via `taiki-e/install-action` (pinned versions)
  or the Gradle distribution downloaded and checksum-verified by
  `gradle/actions/setup-gradle`.
- Secrets are referenced by name only; the keystore is decoded to
  `$RUNNER_TEMP` and deleted in an `always()` step.

## Runners

`ubuntu-24.04` (NDK 27/29/30 preinstalled; android-37 platform present; JDK 21
default) — verified from `actions/runner-images` documentation and from our own
`Log Android SDK / NDK on runner` step.

## Caching

`Swatinem/rust-cache` keyed by `hashFiles('core/Cargo.lock')`;
`gradle/actions/setup-gradle` for Gradle state. No caching of secrets or APKs.
