# Licence Notes & Clean-Room Record

## Our project

**Apache-2.0** (decision `D-001`). Third-party Rust crates are gated by
`core/deny.toml` (`cargo deny check` runs in CI, green in run 48893521958).
`uniffi` is MPL-2.0 — file-level copyleft, satisfied by shipping it unmodified
and noting it here.

## Reference repositories — allowed use per repo

| Repo | Licence evidence (pinned commit) | Allowed use | Copied code? |
|---|---|---|---|
| Mahmud0808/TeleDrive | `LICENSE` Apache-2.0, 11,350 B | study + reuse **with attribution**; we still re-implement | **No** |
| daveragos/telegrive | `LICENSE` GPL-3.0, 35,149 B | **clean-room only**: read behaviour, write our own | **No** |
| AKS-Labs/CloudGallery | `LICENSE` GPL-3.0, 35,149 B | **clean-room only** | **No** |
| tgdrive/teldrive | no root LICENSE/COPYING at pinned SHA (SPDX null) | **do-not-copy** until licence text is seen | **No** |
| caamer20/Telegram-Drive | NOASSERTION; no root licence file found via API | **do-not-copy** | **No** |

### Clean-room statement

For every repository, the workflow was: (1) read code/docs to understand
**behaviour**; (2) write a behavioural summary in `docs/rea/*.md`; (3) design and
implement our own code in `core/` from that summary. No identifiers, comments,
strings, translations, assets, logos or brand names were copied. The product is
named **TG Cloud**, not "Telegram Drive"/"TelDrive"/"TeleDrive"/"Telegrive"/
"CloudGallery". No repository-specific licence header appears in our sources.

### TDENC2

The format's *properties* (versioned header, per-chunk AEAD, key slots, recovery
bundle) informed our own `docs/ENCRYPTION_SPEC.md`. **Byte-level compatibility
was not implemented**; doing so requires reading that repo's licence and
explicit user approval (prompt §26). Default recorded: own format.

### Frameworks/ideas explicitly rejected

- Tauri/React desktop client (Telegram-Drive) — wrong platform.
- Bot API document storage (CloudGallery) — 50 MB ceiling, secret-in-URL risk.
- PostgreSQL/river server design (teldrive) — not serverless.
- ABI splits and 4-APK distribution (TeleDrive) — we ship one arm64-v8a APK.

## Android/Kotlin dependency licences

`gradle` license reporting (`gradle :app:dependencies` + Dependabot) is the
source of truth; all dependencies declared in `android/app/build.gradle.kts` are
Apache-2.0/MIT/BSD from Google/Maven Central. A Gradle licence report task is
scheduled for F7 (`docs/DEPENDENCY_POLICY.md`).
