# Limitations (honest, updated every phase)

## Environment

1. **No local Rust/Gradle/Android toolchain in the agent sandbox.** All builds
   happen in GitHub Actions; the agent iterates through CI.
2. **Raw CI logs and artifacts cannot be downloaded by the agent.** GitHub
   serves them from Azure Blob, outside the sandbox allowlist. Mitigation
   shipped: `ci-feedback` branch reports + `::error` annotations + uploaded
   `ci-logs` artifacts. See `docs/AGENT_CAPABILITIES.md`.
3. **No emulator/device available to the agent.** Instrumented tests and all
   device measurements are `[BELUM DIVERIFIKASI]` until the user reports.
4. Repo settings (secret scanning, branch protection, Dependabot alerts) cannot
   be verified with the current token; requested in `docs/REPO_SETUP.md`.

## Product (by design)

5. **arm64-v8a only.** 32-bit devices (including many older Android TV boxes)
   cannot install the APK.
6. **Encryption is not implemented yet** (F6). Until then, data in your
   Telegram channel is plaintext.
7. **Encryption will never be independently audited by this project.** We will
   ship vectors, fuzz and property tests and say so plainly in the UI.
8. **Telegram remains able to see metadata** (sizes, timing, account, channel)
   even with content encryption.
9. Telegram is a third party whose terms and limits can change at any time; not
   a guaranteed backup. Keep an independent copy of important data.
10. **No compatibility with TDENC2** or any other reference storage format.
11. No developer-operated backend, no Bot API file transfer, no Play Store
    distribution (sideload via GitHub Releases only).

## Repo/REA

12. Reference repos were read **targeted, not exhaustively** (see
    `docs/COVERAGE.md` for percentages). No unread file is claimed as understood.
13. Issues/PRs of the reference repos were not read in depth (F1 limitation).
14. `tgdrive/teldrive` and `caamer20/Telegram-Drive` remain **do-not-copy**
    because their licences could not be verified from the repository root.

## Phase status

15. F0 is closed with evidence (run `48893521958`). F1 documents are written;
    F2 spikes and F3 implementation are next. MUST features beyond the skeleton
    are **not implemented yet** — no claim of a working app is made.
