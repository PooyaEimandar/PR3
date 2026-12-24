# PR3 offline development suite

Run 36 known tasks against the native app on a development machine. Each family contributes six tasks. These are regression cases for [M1](../../doc/roadmap.md). Keep them out of the [held-out evaluation](../../doc/benchmarks.md#offline-evaluation-for-the-current-app).

## Recorded run

On 24 December 2026 the [macOS run](evidence/2026-12-24-macos.json) passed **36/36** with six passes in each family and no timeouts. The machine was an Apple M2 Max with 96 GiB of memory running macOS 27.2.1. Other tests ran concurrently. The report identifies the modified working tree and the exact test executable by hash.

During development the model missed two retrieved passages and later quoted a deadline for a missing fee. Scoped answers now request exact citations and permit an explicit empty result. When asked how to build a distributed database, the model listed existing databases. The revised voice guidance asks for an implementation component and a first step. The final reply identified a consensus protocol. The transcript and full answer are in the report for review.

Across repeated scans of two image fixtures, 48 of 48 raw cell comparisons matched. Both edited cells were preserved on export. This run used known examples and one text generation seed. It does not establish accuracy on new files or physical phones.

## Run

Use Python 3.11 or later, the [native app build dependencies](../../doc/development.md), cached Cargo dependencies and the pinned mobile model, speech and call packs in the repository's `model/` directory. If the packs are missing, provision them once while online with `script/fetch-model.sh qwen3.5-4b speech call`. The evaluation never downloads weights.

From the project root, run offline with the following command.

```sh
python3 bench/offline/run.py
```

The default report is `bench/offline/result/latest.json`. Use `--out path/to/run.json` to keep another run. A new run replaces the destination. The default `--timeout 180` allows 180 seconds per task, excluding compilation and input hashing.

The runner uses Cargo's locked offline mode and snapshots the test executable. Each task starts a fresh process with synthetic data and temporary or in-memory storage. The host has no paired device, web lookup, microphone, speaker or external action provider. These are application controls. For independent network isolation, disconnect the machine or run with network access denied.

## What counts

| Family | Six tasks | What the assertions inspect |
|---|---|---|
| [Documents](documents.rs) | PDF after a blank page, Persian DOCX table, similar file names, missing fee, hostile file text, removal | Live source IDs, passage text, file scope, page index, refusal and deletion. Five cases use the chat host with a local model. The table case checks extraction and retrieval directly. |
| [Workbooks](workbooks.rs) | Review missing cost, repair stock formulas, change sheets, preserve identifiers, recalculate, reject a conflicting edit | The actual workbook engine reopens exported bytes. It compares every data cell and formula in these fixtures, the original bytes, and the expected values after edits. |
| [Photos](photos.rs) | PNG decimals, dark JPEG identifiers, repeated photos, edited cells, blank input, damaged input | Exact OCR rows before correction, raw cell counts, photo labels, and values read back from XLSX. The two manual corrections have their own score. |
| [Memory](memory.rs) | Reopen, confirm, supersede, delete, expire, isolate multilingual facts | The SQLite store and the notes offered to a different session. No model judges its own memory. |
| [Interruptions](interruptions.rs) | Interrupted reply, explicit retry, resume, unknown action outcome, delete, close | Saved events and restored task state across database reopen. The test simulates the interruption boundary without performing external actions. |
| [Voice](voice.rs) | Greeting, correction, topic change, interrupted reply, cancelled recording, tap in silence | Three transcriptions and local replies, one muted call with a recording test double for the answer writer, and two recognizer lifecycle checks with buffered input. |

The three [audio fixtures](audio/) are synthetic English speech in mono 16 kHz PCM. The two technical requests carry deliberately misleading prior context. The answer checks require relevant terms and reject stale topics. They cannot assess every factual claim or the quality of spoken delivery. The [Android checklist](../../doc/android-acceptance.md) covers real microphones, accents, Bluetooth, backgrounding and audible latency.

## Reading a report

- Discovery requires exactly six unique tests per family. The regular Rust suite runs 27 without large model files. The runner also executes the nine model-dependent tests, even when marked ignored for normal CI.
- Each task gets one attempt. A pass requires a successful process, one passed Rust test and valid observation data. A timeout, skipped test, missing model or failed assertion earns no credit. Build or discovery errors stop the run.
- The JSON file updates atomically after each task. Accept a score only when `complete` is true and all 36 attempts are present. The runner exits successfully only for 36 passes. Inspect failures in `diagnostic` and review generated answers in `observations`.
- The report records the build and input hashes, repository state, platform, permissions, per-task observations and elapsed times. The text model uses seed 7. Elapsed time includes process startup and model loading. Run release speech timing tests separately on idle hardware because simultaneous model jobs compete for the same resources.

To test the runner without models, use `python3 -m unittest discover -s bench/offline`.
