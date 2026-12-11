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
| Read runs / jobs / logs / artifacts | YES | `gh run view --log`, `gh api .../artifacts` |
| Create releases + upload assets | YES | `contents: write` available to workflows |
| Edit `.github/workflows` | **UNVERIFIED** | token scope for `workflows` not readable via API (403), first push will decide; fallback: user grants/repo setting (see REPO_SETUP.md) |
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
