#!/usr/bin/env bash
# Brace and paren balance for every Kotlin file this branch changes.
#
# Written after two pushes in a row failed for mechanical reasons a compiler
# catches in seconds: a type deleted along with the file that held it, and a stray
# closing brace left behind by an edit. CI is the real compiler; this is the cheap
# check that keeps a five-minute run from being spent on a typo.
set -euo pipefail
cd "$(dirname "$0")/.."
base="${1:-origin/main}"
mapfile -t files < <(git diff --name-only "$base"...HEAD -- '*.kt'; git diff --name-only -- '*.kt')
if [ "${#files[@]}" -eq 0 ]; then
  echo "no changed Kotlin files"
  exit 0
fi
exec python3 scripts/check-kotlin-braces.py "${files[@]}"
