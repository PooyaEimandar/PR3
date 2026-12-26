#!/usr/bin/env python3
"""Has PR3's model fix real bugs in PR3's own code, with deep work as the app ships it.

    python3 bench/repair/source.py bench/repair/result/NAME/base
    python3 bench/repair/repair.py --model model/MODEL.gguf --out bench/repair/result/NAME

Results are written after every bug; the same command resumes. `summary.py` judges them."""

from __future__ import annotations

import argparse
import fnmatch
import json
import random
import sys
import time
from pathlib import Path

import work  # first: it makes the other suites importable
from bug import BUGS, Bug
from build import versions
from run import Bridge, app_texts, digest, run_task, save, settings
from task import Task

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
SOURCES = ("bug.py", "source.py", "work.py", "repair.py")

ABOUT = """\
This project is the heart of PR3, a personal assistant that runs with a local language model on \
the user's own device. It is written in Rust (edition 2024) and has these crates:
- pr3-core: one turn of a conversation, step by step: the history, which of the model's tool \
calls run, approvals and the audit log. It does no input or output itself; the app drives it.
- pr3-prompt: writes the prompt for the model, fits it into the context window and reads the \
model's answers.
- pr3-tool: the tools the model can call, such as the calculator, memory and research.
- pr3-memory and pr3-memory-sqlite: what PR3 remembers about the user, and its database.
- pr3-protocol: the messages between a phone and a computer.

This bug was reported:

<report>
{report}
</report>

Find its cause and fix it. The tests of the project all pass, because none of them shows this \
bug; you can add one. Keep the names and parameters of the functions and types that are there, \
because other code and other tests use them. Code outside tests must not panic: no unwrap, \
expect or assert there. Do not change what the report does not ask for.

Use the tools to find and read the code, change it and run the tests. Finish when the bug is \
fixed and the tests of the crate you changed pass, and then say in one or two sentences what \
was wrong and what you changed."""


def order(seed: int) -> list[Bug]:
    bugs = sorted(BUGS, key=lambda b: b.id)
    random.Random(f"order {seed}").shuffle(bugs)
    return bugs


def fix(bridge: Bridge, texts: dict, bug: Bug, base: Path) -> dict:
    """One repair, with everything needed to judge it later."""
    left: dict = {}

    def keep(_: str, workspace: work.Repair) -> None:
        left.update(changed=workspace.changed())

    made: list[work.Repair] = []

    def workspace() -> work.Repair:
        made.append(work.Repair(bug, base))
        return made[-1]

    task = Task(
        bug.id,
        "project",  # counts by the files left behind, even if the turn was cut off
        ABOUT.format(report=bug.report),
        keep,
        workspace=workspace,
    )
    try:
        result = run_task(bridge, task, texts)
    finally:
        for repair in made:
            repair.close()
    return {
        "bug": bug.id,
        "failed": result["failed"],
        "reply": result["reply"],
        "calls": result["calls"],
        "stats": result["stats"],
        **left,
        "finished_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="folder with the base, for the report")
    parser.add_argument("--bridge", type=Path, default=ROOT / "target/release/pr3-bench-hard")
    parser.add_argument("--seed", type=int, default=7)
    parser.add_argument("--bug", action="append", help="only bugs whose id fits this pattern")
    args = parser.parse_args()
    args.model, args.bridge = args.model.resolve(), args.bridge.resolve()
    base = args.out.resolve() / "base"
    given = work.sources(base)
    texts = app_texts()
    limits = {**settings(texts)["deep"], "seed": args.seed}
    chosen = [
        bug for bug in order(args.seed)
        if not args.bug or any(fnmatch.fnmatch(bug.id, p) for p in args.bug)
    ]
    if not chosen:
        raise SystemExit("no bug fits")
    path = args.out / f"seed{args.seed}.json"
    about = {
        "seed": args.seed,
        "asked_limits": limits,
        "model_file": args.model.name,
        "bridge_sha256": digest(args.bridge),
        "source_sha256": {n: digest(HERE / n) for n in SOURCES},
        "base_lines": {p: t.count("\n") for p, t in given.items()},
        "app_texts": texts,
        "prompt": ABOUT,
        "tools": versions(),
    }
    report = {**about, "results": []}
    if path.exists():
        report = json.loads(path.read_text(encoding="utf-8"))
        for key, value in json.loads(json.dumps(about)).items():
            if value != report.get(key):
                raise SystemExit(f"{path} was made with another {key}; use a new --out")
    have = {r["bug"] for r in report["results"]}
    left = [bug for bug in chosen if bug.id not in have]
    if not left:
        return 0
    bridge = Bridge(args.bridge, args.model, limits, args.out / "bridge.log")
    report["in_force"], report["model"] = bridge.ready["limits"], bridge.ready["model"]
    try:
        for count, bug in enumerate(left, len(have) + 1):
            result = fix(bridge, texts, bug, base)
            report["results"].append(result)
            save(path, report)
            stats = result["stats"]
            print(
                f"{count} {bug.id}: {stats['completion_tokens']} tokens {stats['seconds']:.0f} s "
                f"{len(result['calls'])} calls, changed {len(result['changed'])} files"
                + (f" - {result['failed']}" if result["failed"] else ""),
                flush=True,
            )
    finally:
        bridge.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
