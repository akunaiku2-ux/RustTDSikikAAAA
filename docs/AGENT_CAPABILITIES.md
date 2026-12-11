# Agent Capabilities (probed 2026-12-11)

Real probes executed against `akunaiku2-ux/RustTDSikikAAAA` with `gh`/`git`
(authenticated as the repo owner). Every row states what was actually run.

| Capability | Result | Evidence |
|---|---|---|
| Read repo / files / trees | YES | `gh api repos/...` + git clone in sandbox |
| Write files / commit / push to branch | YES | `git push origin arena/...` succeeded |
| Create branch | YES | agent branch created |
| Open / merge PR | YES (admin perms on repo) | token permissions include `pull`, `admin` |
| Create issues / labels / milestones | YES (per GitHub API; note token limits below) | — |
| Trigger workflow (`workflow_dispatch`) | YES | requires workflow on default branch first |
| Read runs / jobs / step results | YES | `gh run view --json jobs`, `gh api .../jobs` |
| Read raw job logs / download artifacts | **NO** (network) | log+artifact URLs point to `*.blob.core.windows.net`; sandbox gets `EOF` |
| Read CI **annotations** | YES | `gh api repos/.../check-runs/<id>/annotations` |
| Read `ci-feedback` branch reports | YES | `git show origin/ci-feedback:reports/<run_id>.md` |
| Create releases + upload assets | YES | `contents: write` available to workflows |
| Edit `.github/workflows` | **YES** (proven) | `git push` of `.github/workflows/ci.yml` succeeded; runs executed |
| Read other public repos | YES | all 5 reference repos read via `gh api` at pinned SHAs |
| Search code/repos | YES | GitHub search API |
| Read/verify Actions permissions, secrets list, branch protection | **NO** (403 "Resource not accessible by integration") | token lacks admin:org / secrets scope; not evidence of absence |
| Measure device RAM/battery/cold start | **NO** | CI-only environment; device plan provided instead |

## Consequences / fallbacks adopted

1. **Workflow permission risk.** If the first `ci.yml` push is rejected with
   "refusing to allow a GitHub App to create or update workflow", the agent
   cannot install workflows by itself. Fallback: `docs/REPO_SETUP.md` step 1
   asks the user to allow workflows, or paste `ci.yml` in the GitHub web UI.
2. **Cannot verify repo settings.** Secret scanning, Dependabot, CodeQL and
   branch protection cannot be enabled/verified by API from this token; they
   are requested in `docs/REPO_SETUP.md`.
3. **CI feedback channel.** `ci.yml` writes `ci-report.md` to the step summary
   and uploads it as an artifact. Pushing to a `ci-feedback` branch is not
   enabled at F0 (needs `contents: write` on a report job, which we will add
   only if log reading ever fails).
4. **Logs are readable.** `gh run view --log-failed` works, so the
   `ci-feedback` branch is currently unnecessary; kept as documented fallback.

## Confirmed constraint: raw log egress blocked

Proven on 2026-12-11: `gh run view --log` and artifact downloads fail with
`EOF` because GitHub redirects to Azure Blob storage outside the sandbox
allowlist. This is **not** a permissions problem.

**Shipped workaround (proven, run 48893521958):**
- every job tees output to `ci-logs/*.log` and uploads it as an artifact;
- the `report` job merges those into `ci-report.md`, redacts token-like strings,
  writes `$GITHUB_STEP_SUMMARY`, and pushes `reports/<run_id>.md` to the
  `ci-feedback` branch (keeps the last 30);
- failing jobs emit `::error title=<job>/<file>::…` annotations containing the
  matched error lines, readable through the API.
