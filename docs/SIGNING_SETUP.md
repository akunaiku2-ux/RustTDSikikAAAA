# Release Signing Setup (user-run, on your own machine)

The APK must be signed with the **same key forever** so updates can replace the
installed app. Generate it once, back it up offline (password manager + offline
copy). If you lose it you can never update existing installs.

## 1. Create the keystore

```bash
keytool -genkeypair -v \
  -keystore tgcloud-release.jks \
  -alias tgcloud \
  -keyalg RSA -keysize 4096 -validity 10000 \
  -storetype PKCS12
```

Use strong distinct values. Suggested naming (you choose the real values):

- keystore password: (long random)
- key alias: `tgcloud`
- key password: same as keystore (PKCS12 default) or distinct

## 2. Base64-encode for the secret

```bash
base64 -w0 tgcloud-release.jks > tgcloud-release.jks.b64
# macOS: base64 -i tgcloud-release.jks -o tgcloud-release.jks.b64
```

## 3. Add GitHub secrets (Settings → Secrets and variables → Actions)

| Secret | Value |
|---|---|
| `ANDROID_KEYSTORE_B64` | content of `tgcloud-release.jks.b64` |
| `ANDROID_KEYSTORE_PASSWORD` | keystore password |
| `ANDROID_KEY_ALIAS` | `tgcloud` |
| `ANDROID_KEY_PASSWORD` | key password |

## 4. How CI uses it (never printed)

`release.yml` decodes the keystore into a temporary file inside the runner,
exports `KEYSTORE_FILE`/`KEYSTORE_PASSWORD`/`KEY_ALIAS`/`KEY_PASSWORD` env vars
for the Gradle step only (`set -x` is never enabled there), signs the APK,
runs `apksigner verify`, then deletes the keystore file in an `if: always()`
step. No secret value is ever echoed.

## 5. Verify an APK signature locally

```bash
apksigner verify --print-certs telegram-cloud-drive-arm64-v8a-vX.Y.Z.apk
```

The SHA-256 digest of the signing certificate must stay identical across
versions.
