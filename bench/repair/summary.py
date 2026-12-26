#!/usr/bin/env python3
"""Judges the repairs of one or more reports with PR3's own tests, and says how they went.

    python3 bench/repair/summary.py bench/repair/result/NAME/seed7.json [--why]

A repair counts when all of PR3's tests pass on the model's code, those it never saw among
them. Verdicts are kept beside the report."""

from __future__ import annotations

import argparse
import json
import re
import statistics
import sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import work  # first: it makes the other suites importable
from bug import BUGS
from run import save

KNOWN = {bug.id: bug for bug in BUGS}


def verdicts(path: Path, report: dict, workers: int) -> dict[str, dict]:
    kept = path.with_suffix(".verdict.json")
    have = json.loads(kept.read_text(encoding="utf-8")) if kept.exists() else {}
    left = [r for r in report["results"] if r["bug"] not in have]
    base = path.resolve().parent / "base"

    def check(result: dict) -> dict:
        if not result["changed"]:
            return {"wrong": "changed nothing", "output": ""}
        wrong, output = work.judge(KNOWN[result["bug"]], result["changed"], base)
        return {"wrong": wrong, "output": "" if wrong is None else output}

    with ThreadPoolExecutor(workers) as pool:
        for result, verdict in zip(left, pool.map(check, left)):
            have[result["bug"]] = verdict
            save(kept, have)
    return have


def builds(calls: list[dict]) -> tuple[int, int, Counter]:
    """How often the model built its code, how often that failed, and the compiler's error
    codes: E0382 and E0499 to E0506 are what only Rust refuses."""
    runs = [c for c in calls if c["tool"] == "run_tests" and c["success"]]
    broken = [c for c in runs if c["output"].startswith("It does not build.")]
    codes = Counter(code for c in broken for code in set(re.findall(r"error\[(E\d+)\]", c["output"])))
    return len(runs), len(broken), codes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("report", type=Path, nargs="+")
    parser.add_argument("--why", action="store_true", help="show what went wrong")
    parser.add_argument("--workers", type=int, default=2)
    args = parser.parse_args()
    codes: Counter = Counter()
    solved: dict[str, list[bool]] = {}
    for path in args.report:
        report = json.loads(path.read_text(encoding="utf-8"))
        found = verdicts(path, report, args.workers)
        print(f"{path.name}: {report['model']}, seed {report['seed']}")
        for result in sorted(report["results"], key=lambda r: r["bug"]):
            wrong = found[result["bug"]]["wrong"]
            runs, broken, errors = builds(result["calls"])
            codes += errors
            solved.setdefault(result["bug"], []).append(wrong is None)
            stats = result["stats"]
            print(
                f"  {'fixed' if wrong is None else 'NOT  '} {result['bug']:22}"
                f"{stats['seconds'] / 60:5.1f} min {len(result['calls']):3} calls "
                f"{runs:2} test runs, {broken} did not build"
                + (f" - {result['failed'] or wrong}" if wrong else "")
            )
            if args.why and wrong:
                print("    " + found[result["bug"]]["output"][:1500].replace("\n", "\n    "))
        times = [r["stats"]["seconds"] / 60 for r in report["results"]]
        if times:
            print(f"  median {statistics.median(times):.1f} min, {sum(times) / 60:.1f} h in all")
    tried = sum(len(v) for v in solved.values())
    print(f"fixed {sum(sum(v) for v in solved.values())} of {tried} repairs", end="")
    for part in ("core", "tool", "store", "prompt"):
        of = [ok for bug, oks in solved.items() if bug.startswith(part) for ok in oks]
        if of:
            print(f"; {part} {sum(of)}/{len(of)}", end="")
    print("\ncompiler errors met on the way:", dict(codes.most_common()) or "none")
    return 0


if __name__ == "__main__":
    sys.exit(main())
