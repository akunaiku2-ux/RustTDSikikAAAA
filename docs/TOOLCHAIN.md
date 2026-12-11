# Toolchain (all verified 2026-12-11)

| Component | Version | How pinned |
|---|---|---|
| Rust | 1.92 | `rust-toolchain.toml` + `dtolnay/rust-toolchain` |
| Rust target | `aarch64-linux-android` | `rust-toolchain.toml` |
| cargo-ndk | 4.1.2 | `taiki-e/install-action` |
| cargo-deny | 0.22.3 | `taiki-e/install-action` |
| cargo-audit | 0.22.2 | `taiki-e/install-action` |
| Gradle | 9.7.0 | `gradle/actions/setup-gradle` `gradle-version` (no wrapper jar committed) |
| AGP | 9.4.1 | `android/build.gradle.kts` |
| Kotlin (compose plugin) | 2.4.20 | `android/build.gradle.kts` |
| JDK | 21 (Temurin) | `actions/setup-java` |
| Java source/target | 17 | module `compileOptions` |
| compileSdk / targetSdk / minSdk | 37 / 37 / 26 | module `defaultConfig` |
| Compose BOM | 2026.09.00 | `android/app/build.gradle.kts` |
| material3 | 1.5.0-alpha22 (Expressive) | explicit version |
| NDK | runner preinstalled (27/29/30), `cargo-ndk --platform 26` | runner image |
| uniffi | 0.28.3 | `core/Cargo.toml` |
| rusqlite | 0.44 (bundled) | `core/Cargo.toml` |

## Why no Gradle wrapper jar

Committing `gradle-wrapper.jar` violates the no-binaries rule. `setup-gradle`
downloads Gradle 9.7.0 and verifies its SHA-256 before use (documented in the
action's own docs, read at the pinned commit). Local developers can run
`gradle wrapper` if they want; CI never needs it.

## Version-check discipline

Every version above was read from the source of truth on 2026-12-11:
`crates.io` metadata via GitHub mirrors/repos, GitHub Release APIs for actions
(tag → commit SHA), the reference project's `libs.versions.toml` for Android
plugins, and `actions/runner-images` for preinstalled SDK/NDK/JDK. Actions
published less than 14 days before were rejected (v6.5.0 of `gradle/actions` and
v2.91.0 of `taiki-e/install-action`).
