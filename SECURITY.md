# Security Policy

## Reporting a vulnerability

Open a **private** security advisory:
<https://github.com/akunaiku2-ux/RustTDSikikAAAA/security/advisories/new>

Do not open a public issue for a vulnerability, and never include real
Telegram credentials, phone numbers, api_hash values, bot tokens, or personal
data in any issue, pull request, or chat.

## Scope notes

- The app stores its data in **your** Telegram account/channels. There is no
  developer-operated backend.
- Client-side encryption is implemented by this project but has **not been
  independently audited**. Loss of your passphrase / recovery bundle means the
  encrypted data cannot be recovered. See `docs/ENCRYPTION_SPEC.md`.
- Telemetry: none. Crash reports: none. Diagnostics are local and shared
  manually, redacted by you.

## Public-repo hygiene rules (enforced by CI)

- No secrets in code, commits, logs, artifacts, or release notes.
- Third-party GitHub Actions pinned to full commit SHAs; Dependabot enabled.
- `pull_request_target` and `workflow_run` on fork code are forbidden here.
- Release APKs are scanned for credential-like strings before publishing.
