# TG Cloud

**TG Cloud** is an independent Android app that uses your own Telegram account
and channels as a personal, serverless cloud drive. The heavy lifting — MTProto
transfers, splitting, indexing, encryption, streaming, torrents — is written in
**Rust**; the Android UI is a thin **Kotlin + Jetpack Compose (Material 3
Expressive)** layer.

> ⚠️ **Status: files move, on one device, under test.** Sign in with your own
> account, pick a channel, and a chosen file is sealed, split into parts, posted,
> fetched back and compared byte for byte. A single-part round trip is **proven on a
> phone**; the multi-part path, the file list, delete and rename are **tested and
> green in CI but have never run on hardware**. Nothing here has been reviewed by
> anyone outside this repository, and the committed signing key is a public test
> key, not a secret.
> See [`docs/STATUS.md`](docs/STATUS.md) for what works today, what is tested but
> not yet on a phone, and what is not done. The F0–F9 gate record — each phase's run
> id, commit, and artifact size — is kept in
> [`docs/ARCHIVE_GATES.md`](docs/ARCHIVE_GATES.md).

## Not affiliated with Telegram

TG Cloud is an independent project. It is **not** affiliated with, endorsed by,
or sponsored by Telegram Messenger LLP. Telegram is a third-party service whose
terms and limits can change at any time; treat it as a convenience mirror, not
as your only backup.

## Download

**There is no public release yet.** GitHub Releases stays empty until a signed
build is published (`release.yml`, triggered by a `v*` tag, needs the four
signing secrets from [`docs/SIGNING_SETUP.md`](docs/SIGNING_SETUP.md)). Until
then the only downloadable APK is the **debug** build that CI produces on every
green run.

### Option A — CI debug APK (no signing key needed)

1. Open **Actions → `ci` → the newest green run** for your branch:
   <https://github.com/akunaiku2-ux/RustTDSikikAAAA/actions/workflows/ci.yml>
2. Scroll to **Artifacts** and download **`tg-cloud-debug-arm64`**
   (≈ 21 MB zip; it contains `app-debug.apk`, and artifacts expire after
   14 days).
3. Unzip it. On your phone, allow "install unknown apps" for your file manager,
   then open the `.apk`.

Or with the GitHub CLI:

```bash
gh run download --repo akunaiku2-ux/RustTDSikikAAAA \
  --name tg-cloud-debug-arm64 --dir tgcloud-apk
```

Debug builds are signed with the CI runner's throwaway debug key, are
**not** R8-minified, and **cannot be updated over** with a release build later —
uninstall it first. The current debug APK is 24,144,771 bytes
(`24,144,771 B`, APK Signature Scheme v2, arm64-v8a only).

### Option B — signed release (after you create the signing key)

Follow [`docs/SIGNING_SETUP.md`](docs/SIGNING_SETUP.md) (four repository
secrets), then push a tag:

```bash
git tag v0.1.0 && git push origin v0.1.0
```

`release.yml` builds, verifies (ABI / 16 KB pages / signature / size / secret
scan), writes `SHA256SUMS` and attaches
`telegram-cloud-drive-arm64-v8a-v0.1.0.apk` to a GitHub Release.

- **arm64-v8a only** — 32-bit-only CPUs (many older Android TV boxes) are
  **not supported**; see [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md).
- **Android 8.0+** (`minSdk 26`), targetSdk 37.
- Verify the checksum first: `sha256sum -c SHA256SUMS`
- Updates must be signed with the same key as the previous install.

## What it will do (planned, phased)

Multi-account Telegram login (your own `api_id`/`api_hash`), private channels +
Saved Messages as storage, resumable upload/download with split parts and
manifests, a multi-bot pool that respects `FLOOD_WAIT` limits, a SQLite index
mirrored as snapshot + oplog in the channel, folder sync, HTTP(S)/torrent intake,
Range streaming with an internal and external player, client-side encryption
with key slots and a recovery bundle, and an honest, telemetry-free UI.

Everything is built and tested in GitHub Actions; the APK is signed and
published as a GitHub Release asset.

## Repository layout

| Path | Contents |
|---|---|
| `core/` | Rust workspace (14 crates) — all business logic |
| `android/` | Gradle project — thin Compose UI + bridges |
| `docs/` | Design, REA, decisions, status, limitations |
| `.github/workflows/` | CI, release, nightly, REA inventory |

## Security & privacy

- No telemetry, no ads, no third-party crash reporting, no backend server.
- Credentials live only in Android Keystore-wrapped storage on your device.
- The repo is public: secrets are never committed and never printed in logs.

See [`SECURITY.md`](SECURITY.md) and
[`docs/DEPENDENCY_POLICY.md`](docs/DEPENDENCY_POLICY.md).

## License

[Apache-2.0](LICENSE) (project decision logged in `docs/DECISION_LOG.md`).
