# Manual Repository Setup (user actions only)

These are the only things the agent cannot do itself. Everything else is done
by CI. Do them once.

## 1. Allow workflows to be written

If the agent's push of `.github/workflows/*` is blocked, either:
- **Settings → Actions → General → Workflow permissions** → allow read/write,
  and confirm "Allow GitHub Actions to create and approve pull requests" is
  off (not needed), or
- paste `ci.yml` / `release.yml` content in the web UI:
  **Add file → Create new file → `.github/workflows/ci.yml`**.

## 2. Enable Actions

**Settings → Actions → General**: Actions permissions = "Allow all actions and
reusable workflows" (all actions used here are pinned by SHA to trusted
publishers).

## 3. Secret scanning & Dependabot

- **Settings → Code security**: enable **Secret scanning** + **Push
  protection**.
- Enable **Dependabot alerts** and **Dependabot security updates**
  (`dependabot.yml` already covers `cargo`, `gradle`, `github-actions`).
- Enable **CodeQL** if offered for the repo (code scanning default setup).

## 4. Branch protection for `main` (recommended)

**Settings → Branches → Add branch ruleset** for `main`:
- Require a pull request before merging (1 approval not needed for solo work;
  "require status checks" yes).
- Require status checks: `rust fmt + clippy + test (host)`, `cargo-deny + audit`,
  `android debug apk (arm64-v8a)`, `apk verify (abi / 16 kb / signature / size)`.
- Do **not** allow force pushes.

## 5. Release signing secrets (required for a real update-able release)

You create the keystore **on your own machine** (never in CI, never in chat).
See `docs/SIGNING_SETUP.md`. Add these repository secrets:

| Secret name | Meaning |
|---|---|
| `ANDROID_KEYSTORE_B64` | base64 of your release `.jks` |
| `ANDROID_KEYSTORE_PASSWORD` | keystore password |
| `ANDROID_KEY_ALIAS` | key alias |
| `ANDROID_KEY_PASSWORD` | key password |

Until these exist, CI produces an APK signed with a temporary/debug key and
labels it clearly **"NOT FOR UPDATE"** (asset name + release notes).

## 6. (Optional) Real-Telegram integration test

Only if you want the manual, protected integration test (`integration-telegram.yml`):
create an **Environment** named `tg-integration` with **required reviewers**,
then add environment secrets: `TG_API_ID`, `TG_API_HASH`, `TG_BOT_TOKENS`,
`TG_TEST_CHANNEL`. Use a **test account**, never your main one. This test
never runs automatically and never on forks.

## 7. What the agent never does

- Never reads secret values (only names), never prints them.
- Never changes repo visibility, collaborators, billing, or account settings.
- Never deletes tags/releases it did not create.
