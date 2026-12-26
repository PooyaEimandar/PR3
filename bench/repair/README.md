# PR3 repair test

21 real bugs PR3 once had, put back into today's code, for PR3's own model to find and fix. It asks one question: can PR3 work on itself?

Working on PR3 is a large job for a model: 33,000 lines of Rust, a report that says what is wrong but not where, and tests that all pass.

## Bugs

| Crate | Bugs | What they are about |
|---|---|---|
| pr3-core | 11 | Overlapping turns, trimmed history, repeated and refused calls, approvals, hidden text |
| pr3-tool | 5 | Calculator, memory, websites for research, claims about people |
| pr3-memory-sqlite | 3 | Repeated facts, corrections, forgetting |
| pr3-prompt | 2 | Repeated plans, tags that break out of their place |

[bug.py](bug.py) holds each one: the commit that fixed it, the edits that undo the fix (its comments too), the report, and the hidden tests. The network crates are left out, because the sandbox has no network.

## What the model gets

The project as it is today, with the bug and without the tests that show it. The prompt says what the crates are for and gives the report. The tools list, search, read, write and change files, and build one crate and run its tests. The model runs with deep work, as the app ships it.

## What counts

A bug is fixed when all of PR3's own tests pass on the model's code: the ones it saw, unchanged, and the ones it never saw. Whatever it did to the tests does not count.

Before a bug is used, `prove.py` shows that it is fair:

1. With the bug, every test the model can see passes.
2. With the bug, exactly the hidden tests fail.
3. With PR3's real fix, everything passes.

## Result

26 December 2026, Qwen4-35B-A3B (Q4_K_M), seed 7: **11 of 12 fixed** (core 7 of 8, tools 3 of 3, memory store 1 of 1), median 10 minutes. The bugs come in random order. The run stopped at 11, because most of the 21 were then certain; nine have not been tried. The failure, `core-hidden-text`, ran out of its 25 minutes. What follows from it is in [RFC-004](../../doc/rfc/004-abilities.md), Sec. 5.

## Run

macOS only: the model's code is built and run inside `sandbox-exec`, without network, without reading `/Users` except for the Rust toolchain and the copied dependencies, and writing only to its own temporary folder. From the repository root, first freeze a copy of the project, once per result:

```sh
python3 bench/repair/source.py bench/repair/result/NAME/base
```

```sh
python3 bench/repair/prove.py bench/repair/result/NAME/base
```

```sh
cargo build --release -p pr3-bench-hard
```

```sh
python3 bench/repair/repair.py --model model/Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf --out bench/repair/result/NAME
```

```sh
python3 bench/repair/summary.py bench/repair/result/NAME/seed7.json --why
```

`--bug` chooses a part and `--seed` repeats the run with other random choices. The run can be stopped and resumed. When a fix in PR3's code has moved on, its edit no longer fits a new copy, and `prove.py` says so. Check the suite itself, without a model, with `python3 -m unittest discover -s bench/repair`.
