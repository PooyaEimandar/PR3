#!/usr/bin/env python3
"""Compares models on the Programming ability, by the rule in RFC-004, Sec. 8.

    python3 bench/hard/compare.py FOLDER BASE CANDIDATE...

FOLDER holds one folder of reports for each model, as `run.py` writes them. A task's score is
how many of its seeds passed. Whether the difference could be chance is an exact test over
the tasks: if both models were equally good, each task's difference could as well have had the
other sign. Runs of one task with several seeds resemble each other, so they are not counted as
separate proof."""

from __future__ import annotations

import json
import sys
from collections import Counter
from pathlib import Path
from statistics import median

Runs = dict[tuple[str, int], dict]

ABILITY = ("project", "program")
#: A difference this unlikely to be chance counts as clear.
CLEAR = 0.05
#: Fewer seeds than this give no verdict.
SEEDS = 3


def load(folder: Path) -> Runs:
    """Every result by task and seed. The controls come from deep work."""
    runs = {}
    for path in sorted(folder.glob("*-seed*.json")):
        report = json.loads(path.read_text(encoding="utf-8"))
        for result in report["results"]:
            runs[result["task"], report["seed"]] = result
    return runs


def chance(differences: list[int]) -> float:
    """How likely a sum at least this far from zero is with random signs, two-sided."""
    sums = Counter({0: 1})
    for d in differences:
        after = Counter()
        for total, ways in sums.items():
            after[total + d] += ways
            after[total - d] += ways
        sums = after
    reached = abs(sum(differences))
    return sum(ways for total, ways in sums.items() if abs(total) >= reached) / sum(sums.values())


def scores(base: Runs, other: Runs) -> dict[str, tuple[int, int, int]]:
    """Passes of both and the number of seeds, for each task of the ability, over the seeds
    that both have run."""
    found: dict[str, tuple[int, int, int]] = {}
    for key in base.keys() & other.keys():
        if base[key]["family"] in ABILITY:
            a, b, n = found.get(key[0], (0, 0, 0))
            found[key[0]] = (a + base[key]["passed"], b + other[key]["passed"], n + 1)
    return dict(sorted(found.items()))


def lost_controls(base: Runs, other: Runs) -> list[str]:
    return sorted(
        f"{task} (seed {seed})"
        for task, seed in base.keys() & other.keys()
        if base[task, seed]["family"] == "control"
        and base[task, seed]["passed"]
        and not other[task, seed]["passed"]
    )


def can_still_win(base: Runs, other: Runs, tasks: list[str], seeds: list[int]) -> bool:
    """Whether passing everything not yet run would still be clearly better, taking the base
    model's missing runs as failed."""
    best = []
    for task in tasks:
        pairs = [(base.get((task, s)), other.get((task, s))) for s in seeds]
        best.append(sum((o is None or o["passed"]) - bool(b and b["passed"]) for b, o in pairs))
    return sum(best) > 0 and chance(best) <= CLEAR


def planned(seeds: set[int]) -> list[int]:
    """The seeds a verdict needs: those that ran, and the next ones up to `SEEDS`."""
    after = max(seeds, default=0) + 1
    return sorted(seeds) + list(range(after, after + SEEDS - len(seeds)))


def main() -> int:
    folder, *names = sys.argv[1:]
    if len(names) < 2:
        raise SystemExit(__doc__)
    runs = {name: load(Path(folder) / name) for name in names}
    base = runs[names[0]]
    tasks = sorted({t for t, _ in base if base[t, _]["family"] in ABILITY})
    seeds = planned({s for r in runs.values() for _, s in r})

    print("✓ solved, ✗ not solved, · not run\n")
    print("| Task | " + " | ".join(names) + " |\n|---|" + "---|" * len(names))
    for task in tasks:
        cells = []
        for name in names:
            marks = [runs[name].get((task, s)) for s in seeds]
            cells.append(" ".join("·" if m is None else "✓" if m["passed"] else "✗" for m in marks))
        print(f"| {task} | " + " | ".join(cells) + " |")

    print("\n| | " + " | ".join(names) + " |\n|---|" + "---:|" * len(names))
    mine = {n: [r for r in runs[n].values() if r["family"] in ABILITY] for n in names}
    easy = {n: [r for r in runs[n].values() if r["family"] == "control"] for n in names}
    rows = {
        "solved": lambda n: f"{sum(r['passed'] for r in mine[n])}/{len(mine[n])}",
        "controls": lambda n: f"{sum(r['passed'] for r in easy[n])}/{len(easy[n])}",
        "median minutes": lambda n: f"{median(r['stats']['seconds'] for r in mine[n]) / 60:.1f}",
        "median tokens written": lambda n: f"{median(r['stats']['completion_tokens'] for r in mine[n]):,.0f}",
        "out of time or tokens": lambda n: str(sum("budget ran out" in (r["failed"] or "") for r in mine[n])),
    }
    for label, cell in rows.items():
        print(f"| {label} | " + " | ".join(cell(n) if mine[n] else "-" for n in names) + " |")

    for name in names[1:]:
        table = scores(base, runs[name])
        differences = [b - a for a, b, _ in table.values()]
        lost = lost_controls(base, runs[name])
        print(f"\n{name} against {names[0]}, on {sum(n for *_, n in table.values())} runs both have:")
        print(f"- better on {sum(d > 0 for d in differences)} tasks, worse on "
              f"{sum(d < 0 for d in differences)}, {sum(differences):+d} runs solved; "
              f"chance if they were equal: {chance(differences):.3f}")
        print(f"- easy controls lost: {', '.join(lost) or 'none'}")
        clear = sum(differences) > 0 and chance(differences) <= CLEAR
        open_ = any((t, s) not in runs[name] or (t, s) not in base for t in tasks for s in seeds)
        if lost or (not clear and not open_):
            print("- does not replace the base model")
        elif open_:
            possible = can_still_win(base, runs[name], tasks, seeds)
            print(f"- not finished; {'could still win' if possible else 'cannot win any more'}")
        else:
            print("- clearly better; memory, time and licence decide")
    return 0


if __name__ == "__main__":
    sys.exit(main())
