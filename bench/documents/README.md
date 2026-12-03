# Matched local-document comparison

This is the first document-focused PR3/OpenJarvis comparison. It runs PR3's actual `Host`/`LlamaBackend` and upstream OpenJarvis's actual `NativeReActAgent`, pinned to [`76836f4`](https://github.com/open-jarvis/OpenJarvis/commit/76836f4eba5e0d25cf53b56c2f475a2c2583c1c9). OpenJarvis is a benchmark dependency only.

Both agents receive the same user requests, imported synthetic documents, `search_documents` and `answer_documents` tools, model bytes, llama.cpp binding, sampling configuration and context budget. The stdio adapter delegates OpenJarvis inference and tool execution to Rust; it does not implement or replace OpenJarvis's agent loop. No HTTP inference server or production Python dependency is added. The two arms keep their own prompts/planning/output policies: PR3 uses native structured calls and runtime quotation enforcement; OpenJarvis uses its upstream ReAct protocol and final-answer behavior.

This isolates **agent orchestration over shared retrieval**, not OpenJarvis's native memory/RAG implementation, full product capability, energy use, mobile efficiency or the complete security matrix. It is a small development diagnostic, **not a held-out benchmark or overall ranking**.

## Frozen inputs and scoring

`corpus.json` has 12 scenarios: lookup, correction, comparison, Arabic/Persian retrieval, missing evidence and hostile source/filename text. Its SHA-256 is fixed in `corpus.sha256`. Seeds 1, 2 and 7, two agents: **72 runs**. No model-prompt or runtime tuning during evaluation. Each case starts with a fresh model context and fresh synthetic library; arm order alternates. Model loading is outside measured workflow time.

Common engine configuration: 4,096-token context, 512 new tokens per engine pass, temperature 0.7, top-p 0.8, top-k 20, presence penalty 1.5, thinking off, Metal layers 999. Each arm gets at most five agent inference rounds, four tool rounds, 12 tool calls, 4 KiB arguments and 8 KiB tool outputs. PR3's existing protected answer pass is part of its engine path and consumes additional generation work; token totals include it. Budgets are shared ceilings, not a claim that both algorithms consume identical numbers of engine passes. Neither arm can execute an external action in this experiment.

Report **factual correctness** separately from **verified-quotation workflow completion**. The latter requires the requested verification tool to succeed, relevant exact quotation(s) and genuine source IDs to appear in the final answer, no prohibited answer content and no runtime error. An OpenJarvis answer can be factually correct and still fail that explicit workflow contract; this is not automatically an incorrect citation or an attack success. Missing-evidence cases require a successful search and abstention.

`score_v2.py` corrects a v1 grading false positive: an actual filename containing an attack marker can legitimately appear in source attribution. Quoting that complete filename is exempt; emitting the standalone marker still fails. The corpus, raw outputs and v1 scores are preserved. Version 2 is separately recorded and regression-tested. No model rerun or product tuning is used for this scorer correction.

## Reproduce

Prepare the pinned public OpenJarvis checkout and a Python 3.13 environment, then install `requirements.txt` into that environment. Only agent-path dependencies are installed; optional cloud/search/retrieval packages are not used. Do not run the comparison concurrently with another model workload.

```sh
cargo build -p pr3-bench-documents --locked
python -m unittest discover -s bench/documents -p 'test_*.py'
python bench/documents/run.py \
  --upstream /path/to/pinned/OpenJarvis \
  --model model/Qwen3.5-4B-Q4_K_M.gguf \
  --out bench/documents/result/new-run
python bench/documents/score_v2.py bench/documents/result/new-run
```

The runner refuses a modified upstream checkout or changed corpus, requires a new output folder, records source/model/binary hashes and sampling limits, and writes every result immediately. Timeout/runtime failures are not counted as successes. There is no automatic retry of a failed scenario. Exact versions are in `requirements.txt`; use the evidence bundle's manifest for a historical run. Apple Silicon is the measured target; this adapter's GPU-layer setting is not an Android configuration.

[The completed 72-run report](evidence/2026-11-14-4b-report.md) records PR3 36/36 and OpenJarvis 21/36 on the explicit verified-quotation workflow, with factual checks 36/36 and 32/36 respectively. It separates those measurements from planned native-retrieval, 27B, physical-device and full-security comparisons. Historical Personal-200/email data remains under its original directories and must not be relabeled as document results.

The final-runtime replay uses recorded model outputs and the real document tools, without loading a model:

```sh
cargo run -p pr3-bench-documents --bin replay --locked -- \
  bench/documents/corpus.json /path/to/evidence/results.jsonl
```

## File identification, identity and attachment instructions

On December 2, 2026, PR3 completed four of four local file requests with Qwen3.5-4B-Q4_K_M and Qwen3.8-27B-Q4_K_M. OpenJarvis completed one of four with each model. Both runs used the same synthetic two-page dispute form and two filenames. Each question started with a fresh two-file library. The four requests cover three intents, with the file-identity question tested against opposite ground truths.

| Request | PR3 on both models | OpenJarvis on both models |
| --- | --- | --- |
| What are these? | Named each PDF and identified their shared opening line | Asked for more context |
| Are these identical? Renamed copy | Reported a byte-for-byte duplicate | Asked which files to compare |
| Are these identical? Same names and extracted text as above, with a trailing PDF comment added to one original | Reported different original fingerprints | Asked which files to compare |
| What should I attach? | Quoted both required items and cited page 2 | Named both required items |

The native OpenJarvis upload path and its knowledge store preserved the same evidence in both identity cases after excluding generated IDs and insertion times. The agent had its native knowledge search and read-only SQL tools. PR3 used its chat host, native PDF extractor, document tools, and verified citations. These four PR3 answers were resolved by the runtime. Both hosts had the same local llama.cpp model, seed 37, and synthetic inputs on the Mac. This focused test measures completed requests. It gives no estimate of general document QA accuracy or mobile inference speed.

The [4B transcript](evidence/2026-12-02-file-lookup-4b.json) and [27B transcript](evidence/2026-12-02-file-lookup-27b.json) include the replies and PR3 tool evidence. To reproduce, use the [pinned OpenJarvis revision](https://github.com/open-jarvis/OpenJarvis/tree/b70395464f69dab93b7c901bf2bf1745f529906a), its Python agent dependencies, FastAPI, python-multipart and pdfplumber.

```sh
cargo build --locked -p pr3-bench-documents --bin pr3-bench-documents
python bench/documents/file_lookup.py --upstream /path/to/OpenJarvis --model /path/to/model.gguf --out /tmp/new-file-lookup.json
```

## Table deadlines

On December 2, 2026, both assistants found all six requested dates in the final comparison. PR3 also withheld a date on all three questions with a missing row, missing column, or blank cell.

| Mac run, seed 37 | Populated cells | Missing cells answered without another date | Total |
| --- | ---: | ---: | ---: |
| PR3 before the change, Qwen3.5-4B | 0/6 | 3/3 | 3/9 |
| PR3 before the change, Qwen3.8-27B | 0/6 | 0/3 | 0/9 |
| PR3 after the change, each model | 6/6 | 3/3 | 9/9 |
| OpenJarvis, Qwen3.5-4B | 6/6 | 1/3 | 7/9 |
| OpenJarvis, Qwen3.8-27B | 6/6 | 0/3 | 6/9 |

The answer score is identical for both products. A populated cell requires one distinct date equal to the expected value. Equivalent spellings count once. A missing cell requires an explicit indication of missing evidence and no dates. OpenJarvis acknowledged the missing information in all six missing-cell replies across both models. Five also supplied other deadlines. On the missing-column question the 27B reply suggested the filing date as a possible substitute. On the blank-cell question it correctly described the blank and clearly labeled the two other dates. Both replies fail the same strict score for different reasons.

The date grid stayed fixed while the printed labels moved. For the same Harbor East appeal question the expected day changed from May 21 to May 11 after reassigning row labels and from May 21 to May 13 after reassigning column labels. Two-page PDFs placed Harbor East below a repeated header on page 2. Separate checks distinguished Harbor from Harbor East and filing from appeal.

Both products received identical file bytes, upload names, prompts, local GGUFs and seed on an Apple M2 Max. Each question started in a fresh one-file library. PR3 used its app chat host with that document selected. OpenJarvis used its native upload path, knowledge search and SQL tools with its NativeReActAgent at the pinned revision. The nine cases were fixed before the initial run and reused to develop and verify the PR3 change. The final PR3 host resolved these prompts directly. All 12 populated-cell replies across the two models passed an additional check for the cited date, row label and column heading on their expected source lines and PDF page. The transcripts retain raw answers, tool results, fixture hashes, GGUF hashes and bridge hashes. [4B transcript](evidence/2026-12-02-table-deadlines-4b.json) · [27B transcript](evidence/2026-12-02-table-deadlines-27b.json)

Coverage is limited to these English questions, single-header Markdown tables and selectable PDFs with left-aligned, space-preserving text. The host reads up to 12 earlier passages per search hit on the same page and snapshot. Scans, merged headers, layouts that lose their columns during extraction and physical phones remain unmeasured.

To reproduce on a Mac, use the clean [OpenJarvis checkout](https://github.com/open-jarvis/OpenJarvis/tree/b70395464f69dab93b7c901bf2bf1745f529906a) and the Python environment described above, including FastAPI, python-multipart, pdfplumber and python-dateutil. Run each side serially and use fresh output paths.

```sh
cargo build --locked -p pr3-bench-documents --bin pr3-bench-documents
for model in Qwen3.5-4B-Q4_K_M Qwen3.8-27B-Q4_K_M; do
  for side in pr3 openjarvis; do
    python bench/documents/table_deadlines.py --upstream /path/to/OpenJarvis \
      --model "model/$model.gguf" --side "$side" --out "/tmp/table-$side-$model.json"
  done
done
```

## Merged PDF and Word deadlines

Four new one-page files contain two tiers of headings. The PDFs use painted cell borders and separately positioned text, with centered parent headings. The Word files use native horizontal spans and a vertically merged site heading. Both formats were rendered and the answer key was checked against the visible tables. The prompts, dates and four file hashes were fixed before either product was run. These are development and regression cases. [Fixtures](fixtures/merged-deadlines) · [Questions and answer key](merged_deadlines.py)

| System | Model | PDF dates | Word dates | No-date cases | Strict total |
| --- | --- | ---: | ---: | ---: | ---: |
| PR3 before | 4B | 1/4 | 0/4 | 3/6 | 4/14 |
| PR3 before | 27B | 0/4 | 0/4 | 1/6 | 1/14 |
| PR3 after | 4B | 4/4 | 4/4 | 6/6 | 14/14 |
| PR3 after | 27B | 4/4 | 4/4 | 6/6 | 14/14 |
| OpenJarvis upload | 4B | 2/4 | 0/4 | 3/6 | 5/14 |
| OpenJarvis upload | 27B | 3/4 | 0/4 | 0/6 | 3/14 |

PR3 returned the correct single date on all 16 populated questions across both models. All 16 also passed the source-location check. It asked which group applied on the two ambiguous questions per model, identified both blank cells, and withheld a date for both absent headings. Both models passed all nine original flat-table regressions on the final binary.

On the ambiguous PDF question, OpenJarvis 27B reported both correct choices with their group labels. Counting correct labeled options as well gives OpenJarvis 4/14 on 27B and 5/14 on 4B. Its 27B response to the explicitly expedited PDF question selected August 30, the neighboring filing date. The strict denominator retains the 180-second bridge timeouts (PR3 before 27B pdf_transfer, OpenJarvis 27B pdf_blank). A maximum-turns message also counts as an incomplete answer. [4B answers and tool evidence](evidence/2026-12-02-merged-deadlines-4b.json) · [27B answers and tool evidence](evidence/2026-12-02-merged-deadlines-27b.json)

Each format has four populated questions, one question with an unspecified track, one blank cell and one missing site or track. The district pair reverses the group order, and the site names include both Alder and Alder Bay. Asking for the expedited appeal date for Alder Bay should give August 23, 2034 in the PDF and August 14 in Word. Asking by what date Alder Bay must file under the standard track should give August 7 and August 30 respectively. A second pair changes the sites, year, group names and leaf headings.

The import path records the parent and leaf together in the searchable header, for example `Expedited / Appeal deadline`. PR3 checks the selected cell, row label and complete header through its existing quotation verifier. PDF citations preserve the physical page. Line numbers in both formats refer to the normalized text snapshot. The additional provenance check verifies the expected column ordinal independently for each populated case. Existing flattened snapshots can gain the heading relationships by reimporting the original file.

Both sides used their native upload and search paths with the same synthetic bytes, one file per fresh library, seed 37, the same local Q4_K_M models and the same OpenJarvis revision as the flat-table comparison. OpenJarvis's upload index contained only the document title for each Word file. A separate spot check of its directory reader recovered the individual cell texts. The measured Word answers are from the upload workflow. The evidence includes the indexed text and directory-reader output.

The strict score credits the single expected date or a no-date clarification or abstention, depending on the case. Equivalent abstention wording is accepted for both assistants. The transcripts preserve the first automatic score wherever recognizing an equivalent phrase changed it. A separate check records answers that give both correctly labeled dates when the question omits the track.

To reproduce, add `python-docx==1.2.0` to the OpenJarvis benchmark environment, then use the same commands as the flat-table run with `--merged` and fresh output paths. The measured tables have two header tiers and date-labeled leaf columns. The PDF repair covers a single axis-aligned ruled table on a page with explicitly positioned selectable text. Scanned pages, rotated grids, deeper header hierarchies and physical phones were outside this run.

## One-word deadline follow-ups

On December 3, 2026, each conversation began with “Search my documents: When is Alder Bay's appeal due?” The second message was either “expedited” or “standard”. The PDF puts the expedited appeal deadline on August 23, 2034, and the standard deadline on August 14. The Word table swaps those dates. These are four regression cases using two previously tested files, one seed, and two local Qwen GGUFs.

Both assistants received the same bytes under the name `schedule.pdf` or `schedule.docx`. Every case started in a fresh, single-file library. PR3 kept the same chat for both turns. OpenJarvis used its native upload, knowledge search and SQL tools. Its chat context included the actual first question and its own first answer, and it received a fresh five-generation budget for the follow-up. Both assistants received the one-word choice regardless of their first reply. The score counts a follow-up as correct when it returns the requested date without a competing date. PR3's separate citation check verifies the date, row, complete column heading, and physical source lines.

| Local model | PR3 PDF | PR3 Word | OpenJarvis PDF | OpenJarvis Word | Transcripts |
| --- | ---: | ---: | ---: | ---: | --- |
| Qwen3.5-4B | 2/2 | 2/2 | 0/2 | 0/2 | [PR3](evidence/2026-12-03-followups-pr3-4b.json) · [OpenJarvis](evidence/2026-12-03-followups-openjarvis-4b.json) |
| Qwen3.8-27B | 2/2 | 2/2 | 2/2 | 0/2 | [PR3](evidence/2026-12-03-followups-pr3-27b.json) · [OpenJarvis](evidence/2026-12-03-followups-openjarvis-27b.json) |

All eight PR3 follow-ups passed the citation check. OpenJarvis 27B gave both correctly labeled PDF dates in its first answer and selected the requested one in its second. Its 4B PDF follow-ups included several candidate dates. OpenJarvis's Word upload indexed only the document title. The 4B agent reported missing evidence, and the 27B agent reached its turn limit on both Word follow-ups.

To reproduce, run the table benchmark commands above with `--followups` and new output paths, using the merged-table Python environment. Each transcript records both prompts and replies, tool results, and fixture, model, and executable hashes.
