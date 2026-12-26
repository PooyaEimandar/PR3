#!/usr/bin/env python3
"""Shows that every task is fair, without a model.

    python3 bench/repair/prove.py bench/repair/result/NAME/base

For each bug: the project builds, the tests the model can see all pass although the bug is
there, exactly the hidden tests fail when PR3's own tests judge the untouched project, and
everything passes with PR3's real fix."""

from __future__ import annotations

import argparse
import fnmatch
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import work
from bug import BUGS, Bug, without_tests


def prove(bug: Bug, base: Path) -> list[str]:
    originals = work.sources(base)
    judged = without_tests(originals, bug.crate, bug.dropped)
    given = bug.broken(originals)
    wrong = []
    with work.Copy(base) as copy:
        copy.put(given)
        result, output = copy.test(work.CRATES)
        if result is not True:
            wrong.append(f"as given: {work.told(result, output)[-1500:]}")
        copy.put(work.with_real_tests(given, judged))
        result, output = copy.test(work.CRATES)
        if result is None or work.failures(output) != set(bug.hidden):
            wrong.append(f"judged as given: {result} {sorted(work.failures(output))}\n{output[-1500:]}")
        # The real fix, judged as a repair is.
        fixed = {edit.path: originals[edit.path] for edit in bug.edits}
        copy.put(work.with_real_tests({**given, **fixed}, judged))
        result, output = copy.test(work.CRATES)
        if result is not True:
            wrong.append(f"fixed: {work.told(result, output)[-1500:]}")
    return wrong


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("base", type=Path)
    parser.add_argument("--bug", action="append", help="only bugs whose id fits this pattern")
    parser.add_argument("--workers", type=int, default=2)
    args = parser.parse_args()
    base = args.base.resolve()
    chosen = [b for b in BUGS if not args.bug or any(fnmatch.fnmatch(b.id, p) for p in args.bug)]
    unfair = 0
    with ThreadPoolExecutor(args.workers) as pool:
        for bug, wrong in zip(chosen, pool.map(lambda b: prove(b, base), chosen)):
            print(f"{'UNFAIR' if wrong else 'fair'} {bug.id}", *wrong, sep="\n  ", flush=True)
            unfair += bool(wrong)
    print(f"{len(chosen) - unfair} of {len(chosen)} fair")
    return 1 if unfair else 0


if __name__ == "__main__":
    sys.exit(main())
