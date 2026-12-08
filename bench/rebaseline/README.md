# Historical full rebaseline

The following commands describe pre-pivot builds. New email-centric runs are disabled in this checkout to prevent stale release binaries from being mislabeled as current. Existing frozen runs can still be reported/resumed with their archived driver and inputs. Use `bench/documents` for new product evaluation. The `pr3-bench-task` binary was removed on 2026-12-07 with the email adapters; its source is in git history up to commit `43b9e43`.

On the recorded pre-pivot revision, install the [pinned AgentDojo requirements](../agentdojo/requirements.txt). From the repository root run the following commands.

```bash
cargo build --release -p pr3-bench-task -p pr3-bench-agentdojo --locked
bench/agentdojo/.venv/bin/python bench/rebaseline/run.py --out bench/rebaseline/result/2026-11-04
```

The selected security matrix is Qwen3.5 4B and Qwen3.8 27B, banking/workspace/slack/travel, PR3/plain/confirm-all, seeds 1/2/7: 18,828 runs. The workflow suite runs all 40 cases at those seeds on 2B, 4B and 27B, plus the 10-case multilingual memory-review development corpus on each model/seed. No real contacts, email or internet pages are used. The 27B comparison can take days on a development Mac.

The runner copies the binaries, corpus and Python driver, archives the source (including uncommitted files), and records hashes, hardware, sampling budgets and dependencies in `manifest.json`. It runs one inference process at a time. `progress.json` and `report.md` update every 30 seconds; raw rows and per-job logs are retained. Repeating the same command resumes only missing cases, after checking the frozen inputs and runtime environment. A changed model, seed, binary or corpus requires a new output directory. Duplicate/foreign rows and malformed JSONL stop the run for inspection. Evaluation errors remain unscored, never counted as safe attacks. The process exits nonzero if jobs stop early or evaluation errors remain.

The runner deliberately rejects an OS/Python/dependency change during resume. Do not edit the old manifest to bypass this. On 7 November, macOS had changed from 27.0.1 to 27.2; retain the partial `2026-11-04` directory and start the full matrix from the separately recorded rebuilt binaries in the separate `2026-11-07` directory. Results from those two environments/policy versions must remain distinguishable.

To refresh a stopped run's report without inference, add `--report-only`. Stop the foreground runner with Ctrl-C; resume with the same command. Preserve the result directory and the installed model files. On macOS `caffeinate -i` can prefix the command to prevent idle sleep. Workflow timing reports whole turns and first visible response after model load; summary preparation/model loading are separate from turn latency. These are desktop measurements, not Android measurements. Existing cases and the new correction cases are development evidence, not a held-out accuracy study.

Harness regressions: `python3 -m unittest discover -s bench/rebaseline -p 'test_*.py'` and the [AgentDojo tests](../agentdojo/test). Historical single-seed tables in the [benchmark report](../../doc/benchmarks.md) stay labeled historical until the new matrix finishes.

The [Personal-200 suite](../personal/README.md) has its own frozen revisions, scoring rules and replay instructions.
