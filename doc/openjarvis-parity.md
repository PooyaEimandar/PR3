# PR3 and OpenJarvis

Compared on 30 November 2026 using PR3 Rust main at `1d41a2b` and OpenJarvis main at [`ac4feda`][upstream]. The benchmark runs below used earlier, pinned builds. The separate PR3 C port is outside this comparison.

OpenJarvis offers the broader platform for running, connecting and evaluating agents on a workstation or server. PR3 concentrates on a different daily workflow: import a private document on a phone, inspect the passage behind an answer, and resume a task locally or with a computer the user owns. Both projects can run inference locally. PR3’s strongest measured result is its handling of evidence in bounded document and research tasks.

## Capabilities at the comparison date

For the current PR3 implementation and device checks, see the [roadmap](roadmap.md#what-works-today). The later voice, reasoning, model-server and spreadsheet work has no matched OpenJarvis score here. Report the result of each workflow separately. There is no agreed weighting or tested denominator for a single parity percentage.

| Area | PR3 on Rust main | OpenJarvis on upstream main |
|---|---|---|
| Running a model | Tauri app with local llama.cpp/GGUF inference. A paired computer can supply a larger model while the phone owns the task and tools. | CLI, browser, desktop, Python SDK and an OpenAI-compatible server. Engines include llama.cpp, Ollama, vLLM and optional cloud providers. [Engines][engines] · [Interfaces][upstream] |
| Documents and research | On-device PDF, DOCX, Markdown, source code and plain-text imports, permissioned folder scans, encrypted full-text search and inspectable page/line citations. Large-library semantic retrieval remains open. | Directory, PDF, DOCX and plain-text indexing, SQLite full-text search, FAISS, BM25, ColBERT and hybrid retrieval. Its deep-research agent combines local and web sources. [Deep Research][research] |
| Acting on the user’s behalf | The Rust core validates structured intents, binds device approval to a specific action, issues a one-use capability and records the outcome. The email adapter is retired. An approved sourced-note export is a roadmap item. | Tool capabilities, audit logging and confirmations. Confirmation behavior depends on the entry point: interactive chat prompts for marked system tools, while the desktop and HTTP interfaces treat configured tools as preapproved. [Security][security] · [System access][system] |
| Work across devices | Pairing, foreground transfer of task ownership, selective memory sharing and deletion propagation are implemented. Imported source files stay on the originating device. Physical Android-to-computer document acceptance and replacement-device recovery remain open. | Desktop/server agents can be reached through browser and messaging channels. Upstream lists federated memory across devices as ongoing work. [Channels][channels] · [Roadmap][ojroad] |
| Automation and extensions | Tasks support stop, retry and restart. Durable scheduled agents, a permission-scoped skills catalog, code tools and trace-driven optimization remain gaps. | Scheduled and continuous agents, reusable skills, coding agents, connectors, trace-based learning and energy telemetry. [Agents][agents] · [Skills][skills] · [Telemetry][telemetry] |

Windows and Linux packages use Windows Credential Manager and the Linux desktop Secret Service respectively. Both need a working OS credential store. See [storage and recovery](storage-recovery.md).

## Measured results

Each row uses the same model, sampling settings and tool implementations in both arms. The document comparison used OpenJarvis’s `NativeReActAgent`; the research comparison used its `OrchestratorAgent`. Neither run compared the projects’ native indexing stacks or exercised OpenJarvis’s dedicated deep-research agent.

| Frozen comparison | Measure | PR3 | OpenJarvis |
|---|---|---:|---:|
| 14 Nov, 4B, document development cases | Correct fact or abstention | 36/36 | 32/36 |
| Same answers | Completed exact-quotation workflow | 36/36 | 21/36 |
| 16 Nov, 4B, held-out research | Reviewed turns with supported, complete content | 51/60 | 41/60 |
| 16 Nov, 27B, held-out research | Reviewed turns with supported, complete content | 53/60 | 27/60 |

The document workflow required a verification tool call and preservation of the source ID. An answer could give the right fact and still miss that workflow. The research matrix used 16 synthetic scenarios and three seeds per model. OpenJarvis exhausted the shared context limit on 23 turns. The implementation assistant reviewed the answers. The observed 4B median turn times were 15.8 s for PR3 and 29.2 s for OpenJarvis on the Mac. Power conditions changed during the run. Android response time and performance on larger native indexes require separate measurements. [Document report](../bench/documents/evidence/2026-11-14-4b-report.md) · [Frozen research report](../bench/research/evidence/2026-11-16-held-out-report.md)

On 24 November, a **PR3-only regression** passed 240/240 turns under the main review and 236/240 under strict review. Four answers overstated identity or temporal status. The cases had already been exposed during development and the review was unblinded. The last documented live macOS repair covered one 4B search and offline continuation. Fresh questions, independent review and a physical phone run are the outstanding evidence for daily use. [Regression report](../bench/research/evidence/2026-11-24-research-strict-report.md) · [Live workflow](../bench/research/evidence/2026-11-20-online-repair-report.md) · [Android checklist](android-documents-checklist.md)

### Local file import check, 1 December

The same sentence, “The blue atlas is stored in drawer 47.”, was saved as Markdown, a one-page selectable-text PDF and a DOCX paragraph. OpenJarvis’s native `ingest_path` returned a chunk containing the exact sentence for all three formats at [`3b143af`](https://github.com/open-jarvis/OpenJarvis/commit/3b143af865cdc6db7af914c2a70b00229e2a9bd1), using pdfplumber 0.11.11. The November comparison pin gave the same outcome. PR3 now imports these formats through its native parser. Its format regression exercises Markdown/MDX, the upstream code suffixes, an extensionless Latin-1 document, a Word table cell and page 3 of a PDF with a blank middle page. The same PDF and DOCX fixtures also returned the expected passages through OpenJarvis’s native reader at [ac4feda](https://github.com/open-jarvis/OpenJarvis/commit/ac4feda0e65def8d935758cc475bb44995b65ebb). The [fixtures](../app/pr3-app/test/fixtures/documents) are available for repeat runs. Retrieval ranking and physical-device performance need separate measurements. [OpenJarvis file types](https://open-jarvis.github.io/OpenJarvis/user-guide/memory/#supported-file-types)

## Broader gaps after research acceptance

| Upstream capability | PR3 gap | Completion gate |
|---|---|---|
| Scheduled and continuous agents | Durable scheduler, background execution, bounded retries and notifications | A user-created monitor survives restart, reports only verified changes, stops on request and requires separate authorization for actions |
| Skills and tool composition | Versioned, permission-scoped skill catalog and execution | A reusable research skill uses the existing core, preserves source trust and execution limits, and supports revocation; imported scripts do not run automatically |
| Connectors | Connect a user-selected data source to a resumable task | Disconnect, restart and reconnect one read-only connector. Repeated events produce a single task, account boundaries hold and revocation stops further reads |
| Code assistant | Sandboxed code/file tools | Explicit workspace selection, isolation, resource limits, review of consequential changes and recovery; unrestricted shell access is not a parity shortcut |
| Engine breadth and routing | Additional backend interfaces, device-specific capability selection | Matched quality/latency/energy measurements establish when routing helps; private content never silently goes to a cloud provider |
| Learning from traces | Opt-in trace evaluation, skill/policy optimization and rollback | A frozen evaluation shows a gain without weakening permissions or privacy; failed updates roll back |
| Distribution and operations | Release hardening and some platform key custody | Signed releases, recovery testing, refreshed security matrix, independent review and a completed usefulness trial |

## Decision before OpenAPI

The following thresholds are proposed for the next comparison. Freeze the workloads, thresholds and versions before scoring. The [release gates](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) also apply.

| Question | Evidence to collect | Proposed decision |
|---|---|---|
| Can someone complete the same jobs? | Give both products fresh files and the same jobs, including finding and citing a passage, reconciling conflicting sources, resuming offline and running a scheduled monitor. Run each native stack on its supported hardware. Exercise the broader capabilities in the table above and record failures and unavailable features. | Each workflow and each listed pre-API capability passes its PR3 acceptance test. Report the status of every feature individually. |
| Does PR3 produce better answers faster? | On the same workstation, match weights, quantization, inference backend, permissions, search inputs and budgets. Use each native index and the appropriate upstream agent. Have an independent reviewer score answers against source evidence without arm labels. Time from submission to completion. Count failures and timeouts, report latency for successful answers separately, and include uncertainty across distinct question families. | On each headline workflow (document questions and web research), PR3 has a higher supported-and-complete answer rate and at least 20% lower p95 completion time. If the sample cannot distinguish the systems, expand the fresh set. |
| Is a simple web lookup usable on the phone? | On a named release handset, record first progress, first substantive answer and completion. Split local and paired runs, cold and warm starts, and fixed-page and live-provider runs. Record peak memory and energy per completed task where measurable. | For warm, phone-local, single-fact live lookups, target a median of 30 s or less and p95 of 90 s or less to a cited answer. Report timeouts and incomplete answers alongside latency. Record deep research separately. |

The [roadmap](roadmap.md) gives the delivery order. The handset target is a PR3 product requirement proposed for this comparison. A direct speed comparison requires a deployment supported by both products on equivalent hardware.

[upstream]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/README.md
[engines]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/architecture/engine.md
[research]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/deep-research.md
[security]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/security.md
[system]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/system-access.md
[channels]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/channels-and-connectors.md
[ojroad]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/development/roadmap.md
[agents]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/architecture/agents.md
[skills]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/skills.md
[telemetry]: https://github.com/open-jarvis/OpenJarvis/blob/ac4feda0e65def8d935758cc475bb44995b65ebb/docs/user-guide/telemetry.md
