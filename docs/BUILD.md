# Build & Install

## For users (normal path)

1. Open **Releases** and download
   `telegram-cloud-drive-arm64-v8a-vX.Y.Z.apk` and `SHA256SUMS`.
2. Verify: `sha256sum -c SHA256SUMS`.
3. Allow "install unknown apps" for your browser/files app, then install.
4. Updates: install the newer APK over the old one — allowed only if signed with
   the same key. If the asset name contains `NOT-FOR-UPDATE`, it uses a
   temporary key and **cannot** update a previous install.

Requirements: **arm64-v8a** device, Android 8.0 (API 26) or newer.

## For developers (optional)

Nothing here is required to *use* the app; CI builds everything.

```bash
# Rust core (host, no Android needed)
cd core && cargo test --locked

# Android (needs Android SDK + NDK + Rust target)
rustup target add aarch64-linux-android
cargo install cargo-ndk --version 4.1.2 --locked
cd core && cargo ndk -t arm64-v8a --platform 26 \
  -o ../android/app/src/main/jniLibs build --release -p tg-ffi --locked
cd ../android && gradle :app:assembleDebug
```

Release builds need the keystore secrets (see `docs/SIGNING_SETUP.md`); CI
handles that automatically on tag push.

## CI

Push to `agent/**` / `arena/**` / `dev` / `main` runs `ci.yml`. Tags `v*` run
`release.yml`. See `docs/CI_ARCHITECTURE.md`.
