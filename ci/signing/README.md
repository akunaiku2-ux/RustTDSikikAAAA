# CI signing key — read this before using it

`ci-agent.p12` is a **test** key. It exists for exactly one reason: every CI runner
otherwise generated a fresh debug key, so every build had a different certificate
and Android refused to install one over the other. Updating then required an
uninstall, and an uninstall deletes the app's data — the Telegram session — which
forced a new login on every build.

One fixed key ends that: an update installs over the previous build and the session
survives.

## Properties

| | |
|---|---|
| Type | PKCS#12, self-signed, RSA 2048, SHA-256 |
| Alias | `agentkey` |
| Password | empty — the file's *secrecy* is the secret, a password would be a second secret for no gain |
| Certificate SHA-256 | `7FAE27B78E192CF3A979B9E8885E27CC03DAA38266DC701044F95799DD2E1812` |
| Validity | 10 years from 2026-12-14 |

## What it is not

It is **not** the release key. `release.yml` keeps signing releases with the
user's own keystore (`KEYSTORE_FILE` / `KEYSTORE_PASSWORD` / `KEY_ALIAS` /
`KEY_PASSWORD`), and nothing here changes that.

## What this costs

This repository is public, so this file is public, so the key is public. Anyone who
has it can sign an APK that Android will accept as an update **of the debug build
with package `app.tgcloud.drive.agent`**. That is a real weakness and the same
class of accepted risk as D-045 (the `api_hash` in the APK): this is a personal
test build of a personal tool, the `.agent` package is not published anywhere, and
the alternative — a per-run key — has a cost paid every single time a build is
installed.

If this build is ever shared with anyone else, the key must move into a repository
secret (`CI_KEYSTORE_B64` or the `CI_KEYSTORE_FILE` variable). CI already supports
both; nothing in the workflow changes, and a secret takes precedence over this file.

## Rotation

Replace the file, and the next build will not install over the previous one (one
uninstall, one login). Do not rotate it casually.
