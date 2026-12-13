#!/usr/bin/env bash
# Generate the Kotlin bindings for the Rust core (UniFFI library mode).
#
# Library mode reads proc-macro metadata straight out of a built cdylib, so the
# bindings always describe the code that actually ships. We therefore build a
# *host* cdylib (with scaffolding exported) and generate from that; the
# arm64-v8a cdylib packaged in the APK exposes the identical symbols.
#
# Output: android/core-bridge/src/main/java/app/tgcloud/drive/bridge/ffi/Bindings.kt
#
# Run from anywhere:
#   scripts/gen-kotlin-bindings.sh
# CI runs this same script (.github/workflows/ci.yml, android-debug job).

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

core_dir="core"
# Kotlin source *root*: library mode writes the file into a subdirectory that
# mirrors the configured package name (app/tgcloud/drive/bridge/ffi/).
out_root="android/core-bridge/src/main/java"
pkg_path="app/tgcloud/drive/bridge/ffi"

case "$(uname -s)" in
  Darwin) lib_name="libtg_ffi.dylib" ;;
  *) lib_name="libtg_ffi.so" ;;
esac
lib_path="target/debug/$lib_name"

echo "==> building host cdylib (tg-ffi) for metadata"
(cd "$core_dir" && cargo build --locked -p tg-ffi)

if [ ! -f "$core_dir/$lib_path" ]; then
  echo "error: expected cdylib at $core_dir/$lib_path" >&2
  ls -l "$core_dir/target/debug" | grep -i tg_ffi || true
  exit 1
fi

echo "==> generating Kotlin bindings from $lib_path"
rm -rf "$out_root/$pkg_path"
mkdir -p "$out_root"
# --no-format: the Kotlin backend shells out to a formatter that is not present
# on CI runners; unformatted output compiles identically.
(cd "$core_dir" && cargo run --quiet --locked -p uniffi-bindgen -- \
  generate --library "$lib_path" \
  --language kotlin --no-format \
  --out-dir "../$out_root")

generated="$out_root/$pkg_path/tg_ffi.kt"
echo "==> generated:"
find "$out_root/$pkg_path" -name '*.kt' -printf '    %p (%s bytes)\n' 2>/dev/null || true
# Fail loudly on empty generation instead of letting the Kotlin compiler report
# "unresolved reference" a minute later.
test -s "$generated" || { echo "error: expected $generated" >&2; exit 1; }
grep -q "^package ${pkg_path//\//.}\$" "$generated" || {
  echo "error: generated package does not match $pkg_path (CoreBridge imports it)" >&2
  exit 1
}
