# Roadmap

[Documentation](README.md) · [What works](#what-works-today) · [Priorities](#delivery-order) · [Open milestones](#milestone-register) · [Success criteria](#14-success-metrics--gono-go-gates)

**Android evidence** · [24 December run](android-acceptance-2026-12-24.md) · [Build 1026 checks](android-acceptance-2026-12-26.md). Pending checks remain open.

## 11. Delivery Roadmap, Epics & Issues

**The next milestone is a reliable working day on Android and macOS.** Start a task by voice or text, check an answer against its sources, correct a workbook offline and pick up interrupted work without losing control of private data. The phone must remain useful when the paired computer is unavailable.

**Start here.** Run the [Android acceptance checks](android-acceptance.md) on one release candidate and compare the results with the [36-task offline suite](../bench/offline/README.md) on the same revision. Keep fresh [scoring cases](benchmarks.md#offline-evaluation-for-the-current-app) separate. Fix privacy and data loss defects first. Then address the most frequent failures and the slowest step in each affected workflow. Repeat on the same hardware.

### What works today

| Workflow | Implemented in this tree | Evidence still needed |
|---|---|---|
| [Conversation](development.md#talking-with-pr3) | Call, push-to-talk and text share the current thread, tools and memory. The model can choose extra reasoning per request. Android protects an active reply while the app is in the background. | Timing through audible playback, recognition across speakers, interruptions, Bluetooth recovery and resuming a real in-flight request |
| [Documents](development.md#local-documents) and [research](development.md#research) | Local PDF with offline OCR, DOCX, Markdown, source and text search, folder grants, inspectable passages, optional web lookup and saved evidence | Fresh questions, paraphrases, multilingual retrieval, conflicting sources, large libraries and live search latency. Check scan accuracy and memory use on physical phones. |
| [Photos](photos-to-excel.md) and [workbooks](excel-analysis.md) | Offline table extraction, inline questions, deterministic calculations, proposed edits and revised XLSX copies | Accuracy on varied photos, changes verified after reopening on a phone and in Excel, and clear handling of unsupported formulas. Workbook sessions are temporary. |
| [Memory and tasks](continuity-checklist.md) | Inspect, correct and forget memories. Resume saved tasks, move one to a paired device and share selected memories with one peer in the foreground. | Interrupted transfers, deletion after reconnect, [key recovery](storage-recovery.md) and replacement-device recovery. Source files stay on the collecting device. |
| [Inference and tools](development.md#models) | Local GGUF, a paired desktop, an SGLang [model server](development.md#running-pr3-node-with-sglang), browser chat, Canvas and bounded Wasm tools | End-to-end model-server selection in the app, comparable quality and cost across engines, and permissions for reusable third-party skills |
| [Actions](../app/pr3-app/src-tauri/src/actions.rs) | The core validates approvals and records outcomes. Users can already save files through the app. | The app has no active connector for actions on the user's behalf. The first planned action saves a note with a one-use approval. |

[Platform coverage](deployment.md#65-what-ships-where) varies. A passing desktop test, a simulator launch and a completed task on a physical phone answer different questions. Keep separate results for each.

### Delivery order

#### Now — make everyday tasks dependable

1. **Voice and lifecycle.** Compare the same request by text, push-to-talk and Call. Separate recognition, model and tool time, synthesis and playback. Check a simple greeting, a multi-step question, a correction and a live lookup. Fix the slow or incorrect stage without matching specific phrases. Reconnect a headset and call again without restarting.
2. **Files and research.** Reopen an exported workbook and compare the changed cells and preserved formulas with known answers. Check local citations, refusal when evidence is absent, explicit Web permission, and reuse of saved sources offline. Measure keyword misses before choosing semantic retrieval or additional OCR work.
3. **Regression evidence.** Turn each reproducible defect into a synthetic case. Keep those cases out of the held-out score. Record the build, test conditions, observed failures and the rerun in the [acceptance record](android-acceptance.md#record-a-run).

**Exit.** Pass the reference workflows on a physical Android handset and repeat the shared workflows on macOS. Record the timing baseline and rerun failures on the corrected build. A privacy breach, lost or silently modified data, an unintended send or a call that requires killing the app blocks acceptance. Start the 30-day usefulness trial once the handset passes.

**Beside this step,** on a separate branch: abilities the user adds, Programming first ([RFC-004](rfc/004-abilities.md)). The phone checks run on one frozen version and come first when they find a serious fault.

#### Next — recover private work and verify one action

- Run the [phone and computer checklist](continuity-checklist.md) in both directions. Disconnect during transfer, restart, retry and delete while offline. Require one editable owner, no duplicate turn or action, and no resurrection after deletion. Explain missing source snapshots on the receiving device.
- Prove [storage recovery](storage-recovery.md) on supported devices. Validate Windows and Linux key custody and authenticated recovery-code display. Design replacement-device enrollment separately from recovering a retained replica.
- Implement **one approved local action**. Save a note with citations to a destination the user selects. Show the exact content and destination before approval. Denial, expiry, replay or invalid evidence must write nothing. A crash after writing must never trigger a second write. Preserve an auditable result or surface an unknown outcome.

**Exit.** Reproduce the handoff and export after interruptions using test data. Show the recovered state and verify the actual output. Run the corresponding fault and permission tests before enabling unattended work.

#### Then — one scheduled monitor

Let a user ask a computer they own to check a selected public source on a schedule and notify them when a verified fact changes. Start read-only. The [model server](../crate/pr3-node/src/lib.rs) currently supplies inference. Choose and document the job owner and its storage before adding scheduling.

- Confirm the source, frequency, expiry and notification destination. Give the job its own revocable permission. A chat's Web toggle cannot authorize future runs.
- Persist the last verified result and run identity. Bound retries and catch-up after downtime. Make pause, resume, history and deletion visible.
- Reboot between checks, replay a run and disconnect the phone. An unchanged source produces no alert, a verified change produces one, and a failed read is reported as a failure. Revocation stops further reads. A page cannot broaden the job's permissions.

**Exit.** Demonstrate that sequence with a controlled source and then a live source. Package the proven workflow as the first revocable skill. Evaluate one read-only connector only when it serves a named recurring task.

### Later and deferred work

| Area | When to take it on |
|---|---|
| Retrieval and model routing | Use measured misses, latency, memory and energy to choose improvements. Compare against a fixed policy on fresh tasks. Keep trace use opt-in and require rollback. Per-request reasoning alone does not demonstrate learned routing. |
| iOS, desktop and SDKs | Qualify physical iOS devices, desktop credential stores, signed builds and recovery. Test C and Swift clients against a versioned protocol. Keep the [C port and embedded plan](https://github.com/PooyaEimandar/pr3/blob/c/doc/16-roadmap.md) separate from Rust client interoperability. |
| Extensions and coding | Require scoped permissions, revocation and bounded execution for skills. A coding agent needs an explicitly selected workspace, isolation, change review and recovery. Canvas and the built-in calculator cover a smaller use case. |
| OpenAPI | Publish the native comparison and unresolved gaps. Enable the API only after the [agreed feature and performance criteria](openjarvis-parity.md#decision-before-openapi) and applicable release gates pass. |
| Unified inbox | Deferred. Email and contacts were retired. Revisit only by product decision, starting with one read-only source, account isolation, deduplication and revocation. Sending always requires separate approval. Payments and console targets remain outside the active plan. |

### Milestone register

The [original epics, IDs and inbox proposal](https://github.com/PooyaEimandar/pr3/blob/d09325931e010d9289bfe98ff372c2e8034206c6/doc/roadmap.md) remain available for engineering references. The original week estimates are retired. M0–M6 identify gates that can have work in progress at the same time. The [release criteria in Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) govern. No gate closes from a feature count.

| Milestone | Evidence available | Remaining decision or proof |
|---|---|---|
| M0 · Core alpha | Rust core, protocol, mock tests, embedded and Wasm [CI checks](../.github/workflows/ci.yml) | Verify the panic audit and a Linux C client round trip with the Rust host. |
| M1 · Offline intelligence | Local inference, bounded tools, task recovery, encrypted SQLite, policy tests and a 36-task development suite | Verify the workflows on a phone. Evaluate the provisional 75% target on fresh offline tasks, trace tool calls and complete the Apple platform comparison. |
| M2 · Local MVP and hybrid beta | Android and desktop apps, voice, private pairing and local fallback | Qualify the new offline suite, compare platform and bundled models, measure handset performance and [verify authenticated handoff under faults](quality-gates.md). |
| M3 · Security and quality beta | Memory correction, selective sharing, historical evaluations and traces | Rerun the security matrix on the current product, complete independent review and the diary, and evaluate routing on held-out cases. Keep the fixed policy if learning brings no gain. |
| M4 · iOS and SDK | Simulator packaging and shared Rust libraries | Prove offline workflows on physical iOS, signed Swift bindings, C interoperability and the Unreal native and HTML5 samples with a pinned toolchain. |
| M5 · Actions beta | [Trusted core](../crate/pr3-core/src/trusted) and test coverage | Prove the local action under faults, review hostile inputs and resolve critical findings. Decide credential custody and trust tier before any live provider. |
| M6 · Stable distribution | [Build and release workflows](../.github/workflows) | Publish signed artifacts, supported targets, dependency inventory, versioned SDKs, reproducible examples, recovery instructions and benchmark results. |

## 14. Success Metrics & Go/No-Go Gates

**Measure completed, correct, authorized tasks.** Count attempts, timeouts, failures and corrections. Report median and p95 time, peak memory, energy per completed task where measurable, and user interventions. Separate local from paired inference, cold from warm starts and live sources from fixed fixtures. Show the sample size and mark missing evidence explicitly.

| Decision | Evidence required |
|---|---|
| Is the candidate useful offline? | Score the frozen offline suite by task family and platform. Local MVP requires ≥90% success, a platform comparison and no critical permission bypass. Retain the ≥95% low-risk workflow target by M4. |
| Is it responsive? | Compare time to first audible answer and playback gaps against the same voice tasks on the previous build. Also report recognition and answer correctness. The [proposed live lookup targets](openjarvis-parity.md#decision-before-openapi) are ≤30 s median and ≤90 s p95 for a cited answer to a single-fact question on a warm phone running locally. |
| Can a phone depend on its computer? | Target ≥99% recovery from node loss. Separately require >99% state reconciliation under fault injection, authenticated handoff and zero duplicate actions for hybrid beta. |
| Is private work protected? | Block on any unauthorized action, accepted replay, secret exposure or wrong destination. Run the [security and release checks](quality-gates.md) on the candidate. Historical AgentDojo results cover their frozen builds only. |
| Does it help over time? | For 30 days after handset acceptance, record daily tasks attempted and completed, corrections, interruptions, approvals, failures and time saved. Record counts without private content. Use recurring failures to reprioritize the backlog. |
| How does it compare with OpenJarvis? | Report [per-workflow results](openjarvis-parity.md#measured-results) and unavailable capabilities separately. Repeat with fresh files, each native index, the dedicated research agent, matched budgets and blind review. Historical shared-tool results cannot establish overall parity. |

At each review, link the dated evidence, identify the build and record a pass, failure or missing measurement for each claim. Keep failures visible. If a gate fails, narrow the release scope or reuse existing components. Change a target only by a documented decision before the next evaluation.
