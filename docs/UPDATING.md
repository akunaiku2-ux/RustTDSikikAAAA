# Updating the app — install once, then never uninstall

## Why this page exists

Every build used to cost an uninstall, and an uninstall deletes the app's data —
the Telegram session — so every build cost a fresh login. That was a defect in how
builds were delivered, not in the app.

## The one-time step (the last manual install)

1. **Uninstall the current app** (both `app.tgcloud.drive` and
   `app.tgcloud.drive.agent` if both are present). This is the last time; it also
   clears the `local-default` debris row.
2. Download `tg-cloud-debug-arm64` from the newest green run:
   `https://github.com/akunaiku2-ux/RustTDSikikAAAA/actions/workflows/ci.yml`
3. Install it and sign in once.

From here on, every build is signed with the same key
(`7FAE27B78E192CF3A979B9E8885E27CC03DAA38266DC701044F95799DD2E1812`), so an update
installs **over** the previous build and the session survives.

## Every build after that

Diagnostics → **Check for update & install**.

- It asks GitHub for the newest successful CI run and downloads its artifact.
- It checks the download before offering it: not an APK, wrong package, or already
  up to date are each refused with a sentence saying which.
- Android shows its own confirmation dialog the first time and asks you to allow
  installs from this app once.

No browser, no file manager, no cable.

## If it refuses

| Message | Meaning |
|---|---|
| `the download is not an APK` | GitHub returned an error page; try again |
| `that build is for X, this app is Y` | the artifact is for the release app, not this `.agent` build |
| `already up to date (build N)` | nothing newer has been built yet |
| `Could not download an update: …` | network or GitHub; the reason is printed |

## The signing key, and what it costs

`ci/signing/ci-agent.p12` is a **test** key: RSA 2048, self-signed, empty password,
valid 10 years. It is not the release key — `release.yml` still signs releases with
your own keystore, and the two never share a variable.

This repository is public, so the key is public, so anyone holding it can sign an
APK that Android accepts as an update of `app.tgcloud.drive.agent`. That is a real
weakness, accepted for a personal test build (the same class as D-045). If this
build is ever given to someone else, move the key into a repository secret:
CI already prefers `secrets.CI_KEYSTORE_B64`, and nothing else changes.

Do not rotate the key casually — the build after a rotation needs one uninstall and
one login.
