# PR3 hard task suite

36 tasks that ask how much of a model's ability PR3's own limits let through. One model runs the same tasks under today's limits and under raised ones. A program checks every answer. No model judges another.

The [offline suite](../offline/README.md) asks whether PR3's features work, and it passes 36 of 36. It cannot show an improvement. This suite can.

## Tasks

| Family | Tasks | What is asked | How it is checked |
|---|---:|---|---|
| [control](control.py) | 6 | Easy requests that fit today's limits | Exact answer, or tests for the one function |
| [reason](reason.py) | 10 | Puzzles, schedules, routes and counts, without tools | One value, computed here by trying every possibility |
| [coding](coding.py) | 8 | One function from a written specification | Inputs the model does not see, against a reference solution |
| [project](project.py) | 6 | Repair or extend a small program with file and test tools | Hidden tests on the files left behind, with the original tests put back |
| [record](record.py) | 6 | Questions over folders of made-up records, with search and read tools | One value, computed from the data the folder was made from |

The tasks were written for this suite, so no model has seen them. They are few and partly chosen to need room, steps or thought. A score here compares settings. It is no estimate of how often PR3 succeeds in daily use.

## Settings

Each setting but the last adds to the one before it, so two neighbours show what one change did.

| Setting | What it changes |
|---|---|
| `today` | Nothing. The crates' defaults, which typed chat in the app runs with: 4,096 tokens of context, 512 for an answer, 4 tool rounds, 12 tool calls, and up to 256 hidden tokens when the model judges a question complex |
| `room` | 65,536 tokens of context, 8,192 for an answer, larger messages and tool results |
| `steps` | 40 tool rounds and 200 tool calls |
| `think` | Hidden reasoning before every step, up to 16,384 tokens, with the sampling Qwen recommends for it |
| `deep` | Deep work as the app ships it: `Config::deep_work` in `pr3-core` and `DeepWork` in `pr3-llamacpp`. Close to `think`, but reasoning has its own allowance (16,384 tokens for a new message, 8,192 for a later step) that ends in a decision, and a turn that outgrows the context keeps an outline of its older results |

Every task stops at 60,000 written tokens or 25 minutes. Deep work asks for the answer itself at 60,000, so there the benchmark stops at 90,000.

[The Rust side](bridge/src/main.rs) uses `pr3-core` and `pr3-llamacpp` as the app does. The system prompt, the complexity check and the 256-token limit are read from the app's source when a run starts. The app's own tools, memory and documents are not offered.

PR3's core refuses a call the turn already made, unless the call only reads and something may have changed since. So running the tests again after a fix works here as it does in the app. The first comparison, started on 25 December 2026, used a core that ended the turn at any repeat, and marked such calls to get past it.

## Run

macOS only: model-written code runs inside `sandbox-exec`, without network, without reading `/Users`, and writing only to its own temporary folder. From the repository root:

```sh
cargo build --release -p pr3-bench-hard
```

```sh
python3 bench/hard/run.py --model model/Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf --out bench/hard/result/NAME --seed 7
```

```sh
python3 bench/hard/report.py bench/hard/result/NAME
```

`--setting` and `--task` choose a part. The same command resumes a run and refuses to mix in results from other tasks, limits, code or weights. Check the suite itself, without a model, with `python3 -m unittest discover -s bench/hard`.
