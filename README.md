# TG Cloud

**TG Cloud** is an independent Android app that uses your own Telegram account
and channels as a personal, serverless cloud drive. The heavy lifting — MTProto
transfers, splitting, indexing, encryption, streaming, torrents — is written in
**Rust**; the Android UI is a thin **Kotlin + Jetpack Compose (Material 3
Expressive)** layer.

> ⚠️ **Status: early bootstrap (F0).** This repository is being built in
> phases. The only artifact so far is a skeleton debug APK produced by CI to
> prove the build pipeline works. Do **not** trust it with your data.
> See [`docs/STATUS.md`](docs/STATUS.md) for the live phase status and evidence.

## Not affiliated with Telegram

TG Cloud is an independent project. It is **not** affiliated with, endorsed by,
or sponsored by Telegram Messenger LLP. Telegram is a third-party service whose
terms and limits can change at any time; treat it as a convenience mirror, not
as your only backup.

## Download

Release APKs are attached to GitHub **Releases** (never committed to git):

- Asset name: `telegram-cloud-drive-arm64-v8a-vX.Y.Z.apk` (+ `SHA256SUMS`)
- **arm64-v8a only** — devices with 32-bit-only CPUs (including many older
  Android TV boxes) are **not supported** (see
  [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md)).
- Verify the checksum before installing:
  `sha256sum -c SHA256SUMS`

Installation: allow "install unknown apps" for your browser/file manager,
verify SHA-256, then install. Updates must be signed with the same key as the
previous install.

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
