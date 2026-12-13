#!/usr/bin/env python3
"""Summarise `cargo test --workspace` output into per-crate counts.

Why this exists: the ci-feedback report keeps only the last 200 lines of every
job log, so on a large workspace the first crates scroll away and a "N tests"
claim in docs/STATUS.md cannot be checked from the report. This writes a small
`test-summary.log` that always fits, and fails the step if any test group
reported a failure — the summary is evidence, not decoration.
"""

from __future__ import annotations

import re
import sys

ANSI = re.compile(r"\x1b\[[0-9;]*m")

UNIT = re.compile(
    r"Running (?:unittests )?\S+ \(target/[^)]*/([a-z0-9_]+)-[0-9a-f]{16}\)"
    r".*?test result: (ok|FAILED)\. (\d+) passed; (\d+) failed",
    re.S,
)
DOC = re.compile(
    r"Doc-tests (\S+).*?test result: (ok|FAILED)\. (\d+) passed; (\d+) failed",
    re.S,
)


def main(path: str) -> int:
    text = ANSI.sub("", open(path, errors="replace").read())
    per: dict[str, int] = {}
    failures: list[str] = []

    for name, verdict, passed, failed in UNIT.findall(text):
        per[name] = per.get(name, 0) + int(passed)
        if verdict != "ok" or int(failed):
            failures.append(f"{name} (unit): {failed} failed")

    for name, verdict, passed, failed in DOC.findall(text):
        key = f"doc:{name}"
        per[key] = per.get(key, 0) + int(passed)
        if verdict != "ok" or int(failed):
            failures.append(f"{name} (doc): {failed} failed")

    for name in sorted(per):
        print(f"{name:28s} {per[name]}")
    print(f"TOTAL {sum(per.values())}")

    if not per:
        print("NO TESTS FOUND — no `Running unittests` + `test result` pair parsed")
        print(f"log bytes {len(text)}, 'Running' lines {text.count('Running')}")
        return 1
    for line in failures:
        print(f"FAILURE {line}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1] if len(sys.argv) > 1 else "ci-logs/test.log"))
