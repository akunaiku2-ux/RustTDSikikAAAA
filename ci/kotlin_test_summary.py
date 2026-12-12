#!/usr/bin/env python3
"""Summarise the JVM unit-test results Gradle wrote as JUnit XML.

Same reasoning as `ci/test_summary.py`: the published CI report keeps only the
last 200 lines of the Gradle log, which shows "BUILD SUCCESSFUL" but never how
many tests ran. Without a number, "N Kotlin tests" in docs/STATUS.md is a claim
nobody can check.

Exits non-zero when a suite reported failures or when no results exist at all
(no results means the task did not run, which is a failure of the gate).
"""

from __future__ import annotations

import glob
import sys
import xml.etree.ElementTree as ET


def main(pattern: str) -> int:
    files = sorted(glob.glob(pattern, recursive=True))
    if not files:
        print(f"NO TEST XML FOUND under {pattern}")
        print("If testDebugUnitTest ran, this pattern no longer matches its output.")
        return 1

    total = failures = errors = skipped = 0
    rows: list[tuple[str, int, int]] = []
    for path in files:
        try:
            root = ET.parse(path).getroot()
        except ET.ParseError as exc:
            print(f"unparseable {path}: {exc}")
            return 1
        suites = [root] if root.tag == "testsuite" else list(root.iter("testsuite"))
        for suite in suites:
            name = suite.get("name") or path
            n = int(suite.get("tests", 0))
            f = int(suite.get("failures", 0))
            e = int(suite.get("errors", 0))
            s = int(suite.get("skipped", 0))
            total += n
            failures += f
            errors += e
            skipped += s
            classes = len({case.get("classname") for case in suite.iter("testcase")})
            rows.append((f"{name} ({classes} class(es))", n, f + e))

    for name, n, bad in rows:
        print(f"{name:60s} {n:3d}" + (f"  FAILED {bad}" if bad else ""))
    print(f"TOTAL {total}  failures {failures}  errors {errors}  skipped {skipped}")
    return 1 if (failures or errors or total == 0) else 0


if __name__ == "__main__":
    sys.exit(
        main(
            sys.argv[1]
            if len(sys.argv) > 1
            else "android/app/build/test-results/testDebugUnitTest/*.xml"
        )
    )
