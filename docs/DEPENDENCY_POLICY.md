# Dependency Policy

## Allowed licences

`Apache-2.0`, `MIT`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `MPL-2.0`,
`Unicode-3.0`, `Unicode-DFS-2016`, `CC0-1.0`, `0BSD`, `Unlicense`, `BSL-1.0`,
`NCSA`, `CDLA-Permissive-2.0`, `MIT-0`, `Apache-2.0 WITH LLVM-exception`,
`OpenSSL`. Enforced by `core/deny.toml` in the `cargo-deny + audit` CI job.

## Forbidden

- GPL/AGPL/SSPL/Commons-Clause in **Rust** deps (would force copyleft on the
  shipped `.so`).
- Unlicensed/unmaintained crates (no commits in 24 months, no repository link).
- `openssl-sys` (native OpenSSL build for Android adds size and CVE surface);
  use `ring`/`rustls`-class options.
- Crates that phone home, include telemetry, or bundle binaries.

## Rules for adding a dependency

1. Justify why std/core cannot do it; note the alternative tried.
2. Check licence (`cargo deny`), advisory DB (`cargo audit`), maintenance
   activity and last release date.
3. Record it in `docs/DECISION_LOG.md` with the size impact if measurable.
4. Pin via `Cargo.lock` (`--locked` everywhere after bootstrap).
5. Kotlin/Android: Google/Maven Central only, versioned explicitly; no
   snapshot repos, no `jitpack` unless unavoidable and logged.

## Existing exceptions

| Dep | Licence | Why |
|---|---|---|
| `uniffi` 0.28.3 | MPL-2.0 | FFI bindings generator; file-level copyleft OK, unmodified |
| `jna` 5.19.1 | Apache-2.0 / LGPL-2.1 dual | UniFFI Kotlin runtime requirement |

## Verification in CI

`cargo deny --all-features check` (advisories + licences + sources) and
`cargo audit`. Both run on every push; a failure blocks the build.
