#!/usr/bin/env python3
"""Prints the tables for a folder of reports: `python3 bench/hard/report.py FOLDER`."""

from __future__ import annotations

import json
import sys
from math import comb
from pathlib import Path
from statistics import median

from task import FAMILIES

SETTINGS = ("today", "room", "steps", "think", "deep")


def load(folder: Path) -> dict[tuple[str, int], dict[str, dict]]:
    """Results by setting and seed, then by task."""
    runs = {}
    for path in sorted(folder.glob("*-seed*.json")):
        report = json.loads(path.read_text(encoding="utf-8"))
        runs[report["setting"], report["seed"]] = {r["task"]: r for r in report["results"]}
    return runs


def chance(gained: int, lost: int) -> float:
    """How likely a split at least this uneven is if neither setting is better (exact,
    two-sided sign test over the tasks whose result changed)."""
    n = gained + lost
    if not n:
        return 1.0
    tail = sum(comb(n, k) for k in range(max(gained, lost), n + 1)) / 2**n
    return min(1.0, 2 * tail)


def cause(result: dict) -> str:
    """Why a task failed, as a short label."""
    failed = result["failed"] or ""
    if "context" in failed or "too long" in failed or "window" in failed:
        return "did not fit the context"
    if "budget exceeded" in failed or "rounds" in failed:
        return "ran out of tool calls"
    if "loop detected" in failed:
        return "stopped for a repeated call"
    if "token or time budget" in failed:
        return "ran out of the benchmark's own budget"
    if failed:
        return "turn failed: " + failed[:60]
    if result["wrong"] in ("no ANSWER line", "no complete code block"):
        return "answer cut off or missing"
    return "wrong answer" if result["family"] in ("control", "reason", "record") else "code fails its tests"


def main() -> int:
    runs = load(Path(sys.argv[1]))
    seeds = sorted({seed for _, seed in runs})
    names = [n for n in SETTINGS if any((n, s) in runs for s in seeds)]
    # Only tasks every run has, so no setting is compared on easier ones.
    common = set.intersection(*(set(r) for r in runs.values()))
    dropped = set().union(*(set(r) for r in runs.values())) - common
    print(f"{len(common)} tasks in all {len(runs)} runs, seeds {', '.join(map(str, seeds))}.")
    if dropped:
        print(f"Left out, missing from a run: {', '.join(sorted(dropped))}")

    def results(name: str, family: str | None = None) -> list[dict]:
        return [
            r
            for s in seeds
            for t, r in runs.get((name, s), {}).items()
            if t in common and family in (None, r["family"])
        ]

    print("\n| Family | " + " | ".join(names) + " |\n|---|" + "---:|" * len(names))
    for family in (*FAMILIES, None):
        cells = []
        for name in names:
            rows = results(name, family)
            cells.append(f"{sum(r['passed'] for r in rows)}/{len(rows)}")
        print(f"| {family or '**all**'} | " + " | ".join(cells) + " |")

    print("\n| Per task | " + " | ".join(names) + " |\n|---|" + "---:|" * len(names))
    for label, key in (("median tokens written", "completion_tokens"), ("median seconds", "seconds")):
        cells = [f"{median(r['stats'][key] for r in results(n)):,.0f}" for n in names]
        print(f"| {label} | " + " | ".join(cells) + " |")
    totals = [f"{sum(r['stats']['seconds'] for r in results(n)) / 60:.0f}" for n in names]
    print("| minutes for all | " + " | ".join(totals) + " |")

    pairs = list(zip(names, names[1:]))
    pairs += [(names[0], n) for n in ("think", "deep") if n in names[2:]]
    print("\n| Change | Gained | Lost | Chance if no difference |\n|---|---:|---:|---:|")
    for a, b in pairs:
        gained = lost = 0
        for s in seeds:
            if (a, s) in runs and (b, s) in runs:
                for t in common:
                    was, now = runs[a, s][t]["passed"], runs[b, s][t]["passed"]
                    gained += now and not was
                    lost += was and not now
        print(f"| {a} → {b} | {gained} | {lost} | {chance(gained, lost):.3f} |")

    print("\nWhy tasks failed:")
    for name in names:
        causes: dict[str, int] = {}
        for r in results(name):
            if not r["passed"]:
                causes[cause(r)] = causes.get(cause(r), 0) + 1
        listed = ", ".join(f"{c} {n}" for c, n in sorted(causes.items(), key=lambda x: -x[1]))
        print(f"- {name}: {listed or 'none'}")

    print("\n| Task | " + " | ".join(names) + " |\n|---|" + "---|" * len(names))
    order = {f: i for i, f in enumerate(FAMILIES)}
    sample = next(iter(runs.values()))
    for t in sorted(common, key=lambda t: (order[sample[t]["family"]], t)):
        cells = [
            " ".join("✓" if runs[n, s][t]["passed"] else "✗" for s in seeds if (n, s) in runs)
            for n in names
        ]
        print(f"| {t} | " + " | ".join(cells) + " |")
    return 0


if __name__ == "__main__":
    sys.exit(main())
