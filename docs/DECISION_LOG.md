# DECISION LOG — TG Cloud

Format: `D-<id>` · date · decision · alternatives · evidence · consequences.
Anything that changes a locked prompt default gets an entry here.

---

## D-001 · Project license = Apache-2.0
**Date:** 2026-12-11 · **Status:** active
Initial commit shipped an MIT `LICENSE`. The prompt default is Apache-2.0.
**Decision:** replace with Apache-2.0 (patent grant, matches reference
TeleDrive's license family, friendlier than MIT for this project).
`cargo-deny` allow-list includes MPL-2.0 for tooling deps (uniffi is MPL-2.0;
it is linked into the shipped binary, which MPL permits with attribution —
NOTICE lists it). **Evidence:** core/deny.toml license allow-list.

## D-002 · Toolchain pins
**Date:** 2026-12-11 · **Status:** active
- Rust `1.92` (`rust-toolchain.toml`), chosen as current stable line verified
  via the reference project Telegram-Drive (`Cargo.toml` rust 1.92 at pinned
  SHA) and considered current; raise only via Dependabot-style PR + CI.
- Gradle `9.7.0` — verified as a real Gradle release (`gradle/gradle` tag
  `v9.7.0`, published 2026-08-06) and used by the reference project TeleDrive's
  wrapper. Executed without a committed wrapper jar via
  `gradle/actions/setup-gradle` `gradle-version` input (no binaries committed;
  the action verifies the distribution against its published SHA-256).
- JDK 21 (Temurin) for Gradle; Java 17 source/target compatibility.
- AGP `9.4.1`, Compose BOM `2026.09.00`, material3 `1.5.0-alpha22`
  (Expressive components), kotlin compose plugin `2.4.20`, all verified from
  TeleDrive `gradle/libs.versions.toml` @ `ce2692ed` [TERVERIFIKASI-KODE].
- **AGP 9 note:** the Kotlin Android plugin is not applied in modules; AGP 9
  has built-in Kotlin support. If CI proves otherwise the fix is to add
  `org.jetbrains.kotlin.android` (falls back to the classic setup).

## D-003 · All third-party actions pinned to full commit SHA
**Date:** 2026-12-11 · **Status:** active
Verified via GitHub API (tag → commit SHA):

| Action | Tag | Commit |
|---|---|---|
| actions/checkout | v7.0.1 | `3d3c42e5aac5ba805825da76410c181273ba90b1` |
| actions/setup-java | v6.3.0 | `d1374f8ac74474200d16ef8ecee22c7ae7a51880` |
| actions/upload-artifact | v7.0.2 | `cf430e030ddbb5b0abf93d22962f4752f3646cd9` |
| actions/download-artifact | v8.0.2 | `9000827ccba6bdab643e8b6fd33ac0654aef8333` |
| dtolnay/rust-toolchain | v1 | `d915a31d3cb64096b97269d1c7dd6373c82e7d31` |
| Swatinem/rust-cache | v2.9.3 | `2201cc584a476d1b508be977bbe4b7d1c7a52e9c` |
| gradle/actions/setup-gradle | v6.4.1 | `7296c772c13d12d9871528814b51fb2143c138ef` |
| taiki-e/install-action | v2.90.11 | `073e1fd0bc889c9aee68dbaaa927cde1b5653a83` |

`gradle/actions` v6.5.0 was published 2026-12-11 (same day) — rejected by the
"≥14 days old" rule, pinned v6.4.1 instead. `taiki-e/install-action` v2.91.0
was published the same day for the same reason.

## D-004 · Crate dependency choices (provisional, spike-verified in F2)
**Date:** 2026-12-11 · **Status:** provisional
`serde/serde_json`, `thiserror`, `tracing`, `tokio` (tiny worker count),
`uuid`, `sha2`, `base64`, `rand`, `rusqlite` **0.44 bundled**, `proptest`,
`uniffi` **0.28.3** (MPL-2.0, `tokio` feature), `async-trait` 0.1.
Crypto crates (`chacha20poly1305`, `argon2`, `hkdf`, `zeroize`) are declared
but only wired in F6 after the encryption spec is written. Versions were
selected conservatively; the authoritative resolution happens when
`bootstrap-locks` writes `core/Cargo.lock` (first CI run) — then all builds use
`--locked`. `cargo-deny` is the license/advisory gate.

## D-005 · No Gradle wrapper jar in git
**Date:** 2026-12-11 · **Status:** active
Committing `gradle-wrapper.jar` (a binary) conflicts with the no-binaries rule.
**Chosen:** `gradle/actions/setup-gradle` with `gradle-version: 9.7.0`; the
action downloads the distribution and verifies its SHA-256
[verified from action source: `docs/setup-gradle.md` §"Build with a specific
Gradle version"]. Local developers may run `gradle wrapper` themselves — not a
build requirement (docs/BUILD.md).

## D-006 · minSdk 26, package `app.tgcloud.drive`, app name TG Cloud
**Date:** 2026-12-11 · **Status:** active (prompt defaults)
Rationale: TDLib/grammers and Media3 are comfortable at 26; reference TeleDrive
also uses minSdk 26 [TERVERIFIKASI-KODE: `android/build.gradle.kts` @ `ce2692ed`].
compileSdk/targetSdk 36 as running on the Ubuntu 24.04 runner image
(android-36 platform present [DARI-DOKUMENTASI: actions/runner-images
Ubuntu2404-Readme.md, read 2026-12-11]).

## D-007 · Release signing without committed keystore
**Date:** 2026-12-11 · **Status:** active
`release.yml` decodes `ANDROID_KEYSTORE_B64` only if present, exports env for
the Gradle step only, deletes it in an `always()` step, and labels the asset
`-NOT-FOR-UPDATE` when the secret is absent. Matches prompt §3.9.

## D-008 · CI lockfile strategy
**Date:** 2026-12-11 · **Status:** active
`bootstrap-locks` job (push to agent/arena/dev only, `contents: write`) runs
`cargo generate-lockfile` when `core/Cargo.lock` is missing and commits it as
`github-actions[bot]` with `[skip ci]`. All other jobs `--locked` when the file
exists. This avoids inventing a lockfile by hand (prompt §7.2).

## D-009 · F0 fakes vs real clients
**Date:** 2026-12-11 · **Status:** active
`tg-botpool` ships production scheduling logic with a `Clock` trait and a
`VirtualClock` for tests (FLOOD_WAIT honored exactly, never selecting cooling
bots, AIMD, circuit breaker). This is real code, not a stub. Telegram wire
client remains a trait until F3 (grammers vs TDLib decided in F2 spike).

## D-010 · License status of reference repos (compliance gate)
**Date:** 2026-12-11 · **Status:** active
- `Mahmud0808/TeleDrive` — Apache-2.0 (LICENSE present, 11350 bytes at pinned
  commit) → code may be studied; we still write our own implementation and
  attribute where ideas are adopted.
- `daveragos/telegrive`, `AKS-Labs/CloudGallery` — GPL-3.0 → **clean-room only**
  (behaviour documentation, no code copying).
- `tgdrive/teldrive`, `caamer20/Telegram-Drive` — no root license file found via
  API at the pinned commits → treat as **do-not-copy** until the license text is
  actually read. TDENC2 compatibility is **not** adopted; our own format.
- Consequence: all REA notes paraphrase behaviour; short quoted fragments only
  with `path:line` and license context (prompt §1.10).
