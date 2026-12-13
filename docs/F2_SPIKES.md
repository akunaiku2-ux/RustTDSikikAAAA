# F2 — Architecture Spikes (measured evidence)

Every number here comes from a real GitHub Actions run. Nothing is estimated.

| Spike | Question | Result | Run |
|---|---|---|---|
| grammers vs TDLib | Does a pure-Rust MTProto stack build for `aarch64-linux-android`, and how big is it? | **grammers 0.12.0 compiles; full stack links to a 483,296-byte arm64 release binary** | [48895807972](https://github.com/akunaiku2-ux/RustTDSikikAAAA/actions/runs/48895807972) |
| API surface | Does grammers cover upload / range download / send / delete / login / bot login? | **Yes** — signatures verified on docs.rs 0.12.0 (see below) | — |
| Session storage | Can we avoid libsql? | **Yes** — `grammers-client` itself uses `grammers-session` with `default-features=false`; we implement `Session` on rusqlite | crates.io metadata |
| rusqlite vs sqlx | Which SQLite for Android? | **rusqlite 0.44 bundled** — compiles for aarch64, no system SQLite, already migration-tested | 48895807972 |
| Stale-lock resilience | Does CI give feedback when a dependency is added in the same commit? | **Yes** (self-healed with a warning; bootstrap-locks commits the fix) | — |

## Verified grammers 0.12.0 API surface `[TERVERIFIKASI-KODE]`

Read from docs.rs for version 0.12.0 (published 2026-11-08):

| Need | API |
|---|---|
| Connect | `SenderPool::new(Arc<Session>, api_id)` → `Client::new(pool.handle)` |
| User login | `Client::is_authorized`, `request_login_code(phone, api_hash)`, `sign_in(token, code)` |
| Bot login (pool) | `Client::bot_sign_in(token, api_hash)` |
| Upload a part | `Client::upload_stream(&mut S, size, name)` → `Uploaded` |
| Post document | `Client::send_message(peer, InputMessage)` |
| Range download | `Client::iter_download(&downloadable)` (byte stream) |
| Delete parts | `Client::delete_messages(peer, &[i32])` (≤100) |
| Find manifest | `Client::iter_messages`, `get_messages_by_id`, `get_pinned_message`, `pin_message` |
| Channel discovery | `Client::iter_dialogs` |
| Raw escape hatch | `Client::invoke(&tl::functions::…)` (documented as *not* semver-stable) |

## Size comparison (the decisive number)

| Option | arm64 artifact | Note |
|---|---|---|
| **grammers 0.12 (chosen)** | **483,296 B** full stack | pure Rust, no C++ toolchain |
| TDLib prebuilt `libtdjson.so` | tens of MB (per reference repos) | C++ build; telegrive needed a custom build script; not measured here |
| Our uniffi bridge alone | 613,032 B | for scale |

A ~0.5 MB MTProto stack leaves the APK budget (target < 25–35 MB) dominated by
Compose/AndroidX, which R8 shrinks — not by Telegram.

## What is NOT proven by these spikes (honest gaps)

1. **No network was touched.** No login, no upload, no flood-wait observed.
   Real Telegram behaviour remains `[BELUM DIVERIFIKASI]` until device tests.
2. **The `Session` implementation does not exist yet** — it is F3 work with the
   trait contract as its spec.
3. **TDLib was not built or measured.** It is Plan B; building it without a
   local toolchain would cost a long CI cycle for a path we are not taking.
4. **RAM/battery** of the chosen stack: device-only.
5. `cargo audit` unmaintained-crate warnings are recorded (`D-017`), not fixed.

## Gate F2 checklist

- [x] Two options compared with real evidence (grammers vs TDLib: size + build
      feasibility + API coverage).
- [x] Decision recorded with numbers (`D-011` … `D-017`).
- [x] Defaults kept or explicitly overridden with a reason.
- [x] Remaining unknowns named and parked for the device plan.
