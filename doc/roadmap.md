# Roadmap

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 11. Delivery Roadmap, Epics & Issues

The [C port and embedded roadmap](https://github.com/PooyaEimandar/pr3/blob/c/doc/16-roadmap.md) on the `c` branch starts testing on a physical Android phone and a Mac. Once both pass the first C hardware milestone, the port expands to embedded boards, full app parity and the final Rust/C benchmarks.

Dates and effort are planning estimates for an experienced founder using AI coding tools plus focused specialist review, **not delivery guarantees**.

**How the gates fit together.** The release gates in [Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) are the pass criteria. Each milestone gate below restates the release gate it must meet plus milestone-specific deliverables; the [Sec. 14](#14-success-metrics--gono-go-gates) go/no-go questions are the scope decisions taken on those results. Where they differ, [Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) governs.

| Milestone | Release gate ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)) | Go/no-go ([Sec. 14](#14-success-metrics--gono-go-gates)) | Release channel ([Sec. 12](quality-gates.md#12-build-cicd--quality-gates)) |
|---|---|---|---|
| M0 | Core alpha | After M0 | `dev` |
| M1 | - (internal; M1 gate below) | - | `dev` |
| M2 | Local MVP (Android, desktop); Hybrid beta | After M2 | `dev` |
| M3 | Security & quality beta | After M3 | `dev` |
| M4 | Local MVP on iOS | - | `dev` |
| M5 | Actions beta | After M5 | `dev` |
| M6 | - | - | `stable` |

### Implementation status and next work (2026-12-01)

**Product focus: a private assistant for your documents, with durable memory and tasks across your own devices.** The first useful workflow is: choose local documents → search → get an answer supported by inspectable passages → resume the task later → remove a source and its dependent conversations. Compete with OpenJarvis through measured usefulness, privacy and device continuity. A small shared-tool comparison does not establish overall superiority.

The [PR3 and OpenJarvis comparison](openjarvis-parity.md) records the concrete gaps beyond research, including ingestion/retrieval, approved exports, scheduling, skills, code tools, routing and release operations. These remain separate from benchmark scores.

**One chat for requests and research.** Research now runs from natural messages in the current task, with inline Web and Sources controls. Subsequent ordinary questions use the same chat; New task starts separate source storage. Web resets off after restart or task switching, retry cannot upgrade the original permission, and website restrictions persist until a new task. Source validation, approvals and execution limits remain enforced. Native workflow and host regressions cover this path; physical Android acceptance and broader natural-language routing quality remain open.

Email and contacts are **retired from the shipped app**: no address-book permission or sync, mail tool, draft planner, mail-app handoff or Contacts settings. Old action cards cannot execute. The trusted gate, receipt verification, approval expiry and execution limits remain in the core. Historical email adapters were removed on 2026-12-07 (in git history up to `43b9e43`); frozen corpora and results are preserved, not counted as current product capabilities. The [previous inventory](https://github.com/PooyaEimandar/pr3/blob/43b9e432548afdd88d58bac5f2e854df89e34439/bench/legacy-email/roadmap-2026-11-12.md) records that history.

| Area | Current implementation | Remaining work / acceptance gate |
|---|---|---|
| [Photos to Excel](photos-to-excel.md) | Offline image recognition, editable grids, duplicate checks, XLSX export, local node command and embedded digit recognition | Physical device acceptance and accuracy measurements on varied photos |
| Local documents | PDF, DOCX, Markdown, code and plain-text imports, permissioned folder scans, encrypted search, page/line citations and removal of dependent local tasks | Physical mobile acceptance, OCR for scanned PDFs, semantic and multilingual retrieval quality, support checks for synthesized findings, large-library latency |
| Research | Bounded local and web research, saved evidence, verified quotations and restart reuse | Live macOS and Android acceptance, independent source review and measured latency |
| Matched OpenJarvis comparison | [Recorded comparisons and their scope](openjarvis-parity.md#measured-results) | Compare native retrieval on fresh questions and repeat latency measurements under controlled power |
| Memory and task continuity | Capture/correction, explicit New task, restart recovery, Stop/retry, ownership, tombstones and paired-device transport | Physical Android↔computer acceptance, key/replacement-device recovery, interrupted transfer and deletion convergence. Imported document bytes are device-local; source inspection on another device requires the identical source snapshot there |
| Trustworthy results | Recorded memory outcomes; document answers consist of quotations verified against a live source; fabricated/stale quotations fail closed; existing action recovery remains non-executing | Measure usefulness and latency of buffered answers; semantic relevance and completeness of selected quotations; broader multilingual requests |
| Security and release | Encrypted storage/recovery on Apple/Android; core policy/approval regressions; native UI workflow tests; historical benchmark evidence retained | Windows/Linux platform acceptance and authenticated recovery-code display, independent review, release signing/hardening, refreshed full security evaluation on the document build |
| Sustained usefulness | Trial design exists | Run the 30-day user-zero diary after Android acceptance: useful completed tasks, corrections, interruptions, time saved and failures. This is a user study, not a paid subscription trial |

**Next implementation order**

1. **Measure the slow Android lookup on the release build.** Start with “Who is Pooya Eimandar?” and several unseen single-fact questions. Time submission, first progress, first answer text and final cited answer. Break down model load, network requests, model rounds and evidence verification. Run cold and warm, on the phone and through its paired computer. Use fixed pages to isolate PR3 overhead, then repeat with live search. The [composer timing fixture](../bench/research/evidence/2026-12-01-composer-lookup-timing.json) provides a desktop control. Remove the largest measured delay and rerun the same questions with a source-quality check.
2. **Close the native document and research gaps.** Validate folder grants, PDF page citations and Word table lookup on physical phones. Measure which questions keyword search misses before adding semantic retrieval. Give both products the same fresh files and questions. Run each native index and run OpenJarvis Deep Research for multi-source questions. Include similar names, conflicting dates, paraphrases, multilingual queries and missing evidence.
3. **Prove private work across devices.** Complete the physical Android-to-computer workflow for handoff, interruption, offline resume, ownership and deletion. Show where a document is available. Exercise one useful action end to end by saving a sourced note to a user-selected destination through the existing approval path.
4. **Close the remaining platform gaps.** Start with a restart-safe scheduled monitor and one revocable skill that uses it. Track connectors, workspace-scoped coding tools, engine routing, trace-based improvements and release readiness against their [individual acceptance tests](openjarvis-parity.md#broader-gaps-after-research-acceptance). Run the 30-day usefulness trial after handset acceptance.
5. **Publish the comparison, then enable OpenAPI.** Use the [proposed comparison criteria](openjarvis-parity.md#decision-before-openapi) alongside the existing release gates. Keep outstanding features and inconclusive measurements visible. OpenAPI is the following milestone once the agreed feature and performance criteria pass.

“Implemented” means code and regression evidence exist. Device acceptance, model accuracy and release gates remain separate. Prior Personal-200 scores and the incomplete historical security matrix describe their frozen earlier builds; they do not certify this pivot.

### Unified inbox: one input for messages across channels (deferred)

Deferred by product decision: no inbox connector is being implemented now. A future proposal may bring requests from email, Telegram, WhatsApp and later supported channels into one inbox, where the user can capture a task, retain relevant details, resume it and explicitly finish it. This is roadmap work only; no live connector is enabled by adding this entry.

- **INBOX-E1 — Common incoming-message contract:** channel, account, provider message/thread identifiers, sender, timestamps, text, attachment references and provenance. Deduplicate redelivery and retain ordering/cursors across restarts. Keep incoming content untrusted; it cannot approve actions or become an instruction from the owner merely by arriving.
- **INBOX-E2 — Read-only first connectors:** start with email and a Telegram bot using supported APIs and minimum permissions. Record exactly which messages each connector can access. Telegram bot coverage is limited by chat membership/privacy settings; Gmail reading requires OAuth scopes and applicable verification. Evaluate WhatsApp Business Platform separately; do not promise access to all personal WhatsApp chats. Confirm current provider constraints at implementation time ([Telegram](https://core.telegram.org/bots/faq#what-messages-will-my-bot-get), [Gmail](https://developers.google.com/workspace/gmail/api/auth/scopes), [WhatsApp](https://whatsappbusiness.com/developers/developer-hub/)).
- **INBOX-E3 — Inbox-to-task workflow:** show source and sender, create or attach to a task with user control, suggest relevant memory for review, and link back to the original conversation. Do not merge identities across channels by display name. Prevent context from one account/contact leaking into another.
- **INBOX-E4 — Operations and privacy:** connect/revoke accounts, protect credentials, implement backoff, bounded attachment processing, retention/deletion and visible connection health. Decide polling/webhook hosting and offline catch-up explicitly; any relay and data it sees require an architecture decision consistent with private deployment.
- **INBOX-E5 — Approved replies, later:** outbound adapters remain separate from ingestion and pass through the trusted action path. Confirm exact account, channel, recipient and content; persist idempotency and delivery evidence; distinguish queued, provider-accepted and delivered. External messages never authorize outgoing actions themselves.

**Gate:** ingest the same event twice without creating duplicate requests; recover after disconnect/restart; show accurate source and connection state; convert an incoming request into a resumable task; keep accounts isolated; pass injection tests; send nothing without explicit approval. Schedule after recovery and status work. Start with one connector and prove this workflow before adding channels; outbound work depends on M5-E2/E6.

### Milestone M0 - Benchmark & Architecture Spike (Weeks 1–3)

**Deliverables:** upstream OpenJarvis version pin, representative workflows, evaluation harness, platform feasibility matrix, Rust workspace with `no_std` core and CI check targets, `pr3-protocol` v0 schema, `pr3-client-c` skeleton, [ADR-001](adr/001-core-language.md).

**Epics/issues:**
- M0-E1: freeze OpenJarvis baseline and the AgentDojo version, record model/quantization, create reproducible container/desktop environment.
- M0-E2: implement 30–50 task smoke-suite and evaluation taxonomy.
- M0-E3: `pr3-core` as sans-I/O `no_std + alloc` crate; CI `cargo check --no-default-features` on `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`; forbid-unsafe and panic-site allowlist checks; builds for macOS/Linux/Windows and a minimal Android ARM64 host.
- M0-E4: `pr3-protocol` v0 (CBOR framing, versioning, handoff/sync message families); `pr3-client-c` skeleton compiling on Linux. The freestanding and Emscripten builds serve deferred targets and move to M4-E3 with the Unreal sample.
- M0-E5: dependency inventory (`cargo deny`, SBOM); threat model and security invariants ([Sec. 7.1](security.md#71-threat-model)) as a checked-in document; [ADR-001](adr/001-core-language.md) and [ADR-002](adr/002-trust-architecture.md) ([the ADRs](adr)); the intent envelope, capability-receipt and audit-record schemas land in `pr3-protocol` v0 - they are protocol, not implementation.

**Gate:** identical core sources compile `no_std` and `std` across targets and reproduce deterministic mock-agent behavior; protocol round-trips between a Rust runtime and the C client.

### Milestone M1 - Offline Intelligence Kernel (Weeks 4–8)

**Deliverables:** bounded agent state machine, structured tools, `pr3-llamacpp` with prebuilt libraries for desktop and Android, SQLite memory, Foundation Models spike on macOS, PR3-Personal corpus, CLI and integration tests.

Scope note: M1 was trimmed in v1.4 to fit five weeks. iOS prebuilts move to M4 (with the iOS host), the Gemini Nano spike and Android Keystore move to M2 (with the Android host), and Kani harnesses move to M3; Proptest covers the trusted-side state machines until then.

**Epics/issues:**
- M1-E1: task state lifecycle, cancellation, retry, checkpointing in `pr3-core`/`pr3-agent`, on the task record of [Sec. 4.8](architecture.md#48-tasks-and-conversation-continuity).
- M1-E2: tool schema, validation, registry, authorization callbacks; cargo-fuzz targets for every parser.
- M1-E3: **`pr3-llamacpp` - the milestone's headline risk:** vendored pinned submodule, frozen C shim, bindgen on the shim, prebuilt static libs for macOS, Linux, Windows and Android arm64 with the checksummed fetch step ([Sec. 4.3](architecture.md#43-inference-strategy)), feature-per-backend, safe public API, ASan/UBSan + fuzz on the boundary.
- M1-E4: `pr3-platform-llm` spike: Apple Foundation Models on one macOS 26 Apple Intelligence Mac, behind the shared `InferenceBackend` trait with declared `ModelCapabilities`.
- M1-E5: SQLite store (`pr3-memory-sqlite`), source provenance, FTS5, migration tests.
- M1-E6: error and crash handling; Miri on core; sanitizers/fuzzing CI.
- M1-E7: trusted-side modules - intent envelope and validator, policy decision, capability issuance/expiry, hash-chained audit - with Proptest properties ([Sec. 12](quality-gates.md#12-build-cicd--quality-gates)); `pr3-vault` adapter over desktop key storage (macOS Keychain, Windows CNG/TPM, Linux Secret Service); CI check that agent/inference modules never become dependencies of trusted-side modules.
- M1-E8: grow the M0 smoke suite into the PR3-Personal corpus ([Sec. 8.3](benchmarks.md#83-ai-benchmarks-and-external-participation)) - 200 consent-safe synthetic tasks with a held-out split - frozen before the M2-E6 and M3-E5 runs.

**Gate:** the M0 smoke suite, run fully offline on desktop, reaches ≥75% task success (provisional; fixed before the final run per [Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)) with traceable tool calls on the bundled backend and on Foundation Models on macOS; every consequential action in the suite passes through envelope → intent → policy → capability → audit.

### Milestone M2 - Android + Desktop Hybrid (Weeks 9–14)

**Deliverables:** Android host; macOS/Linux `pr3-node`; authenticated device pairing; handoff, resume and offline fallback; platform-vs-bundled decision; voice notes.

**Epics/issues:**
- M2-E1: direct Tauri Rust integration (Kotlin/JNI or UniFFI only for platform-specific capabilities); on-device 1B–4B inference benchmarks, CPU first, Vulkan measured per device class.
- M2-E2: `pr3-node` with local 8B–32B reference model; proactive/background jobs run here.
- M2-E3: pairing, identity registration and revocation, authenticated encrypted transport and replay control; **phone-side trusted confirmation** of node-prepared actions with biometric approval and vault-signed receipts ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)); `pr3-vault` on Android Keystore/StrongBox (moved from M1).
- M2-E4: task-state delegation protocol, moving the task record of [Sec. 4.8](architecture.md#48-tasks-and-conversation-continuity). The first continuity slice explicitly shares the selected task's chat so it can resume; pairing enables continuity automatically and unpairing disables it, while the user selects each item to share or move. Further gate: a TLA+ (or Quint) model checked under node loss, message duplication, reordering and replay; interruption/duplicate-action tests derived from the model; `pr3-client-c` exercised as a second client type.
- M2-E5: notification through the publisher push relay with sealed wake-ups, and UnifiedPush ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)); power profiling, deterministic-pre-filter-before-LLM policy; onboarding usable before the optional model download.
- M2-E6: Gemini Nano Prompt API backend on one supported Android device (moved from M1), then the **platform model vs bundled GGUF benchmark** on PR3-Personal tasks; decide per platform whether the bundled download is default, optional or omitted.
- M2-E7: voice notes in the Android and desktop apps - platform speech-to-text, replies as text or platform speech by the user's choice; conversation → memory proposals.

**Gate:** Local MVP on Android and desktop, and Hybrid beta ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)): same task works locally, delegates privately when authorized, and recovers from node loss without duplicate actions; platform-vs-bundled decision documented.

### Milestone M3 - Privacy Memory & Adaptive Learning (Weeks 15–20)

**Deliverables:** encrypted personal memory, provenance, limited cross-device synchronization, trace-based routing (including backend-class routing) and held-out evaluation.

**Epics/issues:**
- M3-E1 covers SQLCipher and OS credential storage. The app implements desktop and mobile database encryption, verified plaintext migration, locked-state handling and existing-database recovery. [Remaining acceptance work](storage-recovery.md) includes Windows and Linux platform validation and authenticated recovery-code display, physical-device validation, portable backup and replacement-device recovery.
- M3-E2: append-only sync log, conflict reconciliation and tombstones.
- M3-E3: trace evaluation, policy routing across platform/bundled/node, rollback and held-out test harness.
- M3-E4: privacy egress tests, prompt-injection attacks, hostile-protocol-frame tests and redaction audit; Kani harnesses on the policy, capability and approval-receipt state machines (moved from M1, [Sec. 12](quality-gates.md#12-build-cicd--quality-gates)).
- M3-E5: compare PR3 vs OpenJarvis under matched scenarios; publish honest report.
- M3-E6: personal model - style profile and preference model with held-out evaluation ([Sec. 4.5](architecture.md#45-learning-architecture), [Sec. 8.2](benchmarks.md#82-evaluation-dimensions)); a 30-day user-zero diary (daily: time saved, confirmations asked, drafts accepted) as gate evidence.

**Gate:** Security & quality beta ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)) met, adaptive routing beats fixed routing on held-out tasks ([Sec. 8.1](benchmarks.md#81-equal-conditions-openjarvis-comparison)), critical privacy gates passed, and the user-zero diary (M3-E6) is recorded. If adaptive routing shows no held-out gain, the fixed policy ships and the gate records learning as not yet earning its cost - a scope decision under [Sec. 14](#14-success-metrics--gono-go-gates), not a pass.

### Milestone M4 - iOS & SDK (Weeks 21–28)

**Deliverables:** iOS host, packaged native library with UniFFI Swift bindings, hardened `pr3-client-c`, Unreal C++ sample (native and HTML5 via the client), memory/CPU profiling and documented toolchain support.

**Epics/issues:**
- M4-E1: signed iOS framework / Swift bindings; Foundation Models backend production-ready; iOS arm64 + simulator llama.cpp prebuilts (moved from M1) and the bundled GGUF Metal path per the M2 decision.
- M4-E2: platform background execution and notification design on iOS.
- M4-E3: C ABI versioning and smoke tests in a minimal C host and Unreal C++ host; select and record the Unreal HTML5 fork (repository and commit) and the emsdk version it pins - every reference to "the Unreal fork" in this document means that record; `pr3-client-c` fuzzed and sanitized, console-style freestanding build, pinned-emsdk CI job (both moved from M0); **console targets remain out of scope** ([RFC-001](rfc/001-console-cognition-tiers.md) maintained as RFC).
- M4-E4: asset/model packaging and download integrity checks.
- M4-E5: release artifacts, SBOM, docs and reproducible examples.
- M4-E6: voice on iOS; spoken replies (platform voices) on iOS and Android; whisper.cpp fallback on desktop.

**Gate:** Local MVP on iOS ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)); fully offline reference workflow on Android/iOS/desktop; cross-platform SDK examples build; Unreal HTML5 sample links with the fork's emsdk.

### Milestone M5 - Consequential Actions in Sandbox Mode (Weeks 29–36)

**Deliverables (revisit after document usefulness is demonstrated):** approved local note/checklist exports, followed by individually justified connectors, with phone-side confirmation, one-use capabilities, idempotent execution and audit; proactive workflows on `pr3-node`; a red-team report.

**Epics/issues:**
- M5-E1: sandbox connectors with signed manifests ([Sec. 4.7](architecture.md#47-connector-and-plugin-model)) for a user-selected local output first; additional provider scope requires a new product decision. Email and payments are not active deliverables.
- M5-E2: deterministic per-action limits, expiry, kill switch, idempotency keys and reconciliation against the sandbox provider's status.
- M5-E3: confirmation UX for each action class on Android and iOS; *no action* as a valid, audited outcome ([Sec. 9.1](applications.md#91-rules-for-applications-that-take-consequential-actions)).
- M5-E4: proactive workflows on `pr3-node` with explanations and notification throttling through the push relay ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)).
- M5-E5: red-team pass - a lying node, an over-reaching plugin, a spoofing UI, replayed receipts, and prompt injection through mail and documents ([Sec. 12](quality-gates.md#12-build-cicd--quality-gates)).
- M5-E6: decide whether live execution needs the `protected` tier ([Sec. 7.3](security.md#73-trust-tiers---dev-protected-secure)) and, for each candidate live provider, where its credential and execution adapter live ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)).

**Gate:** Actions beta ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)); red-team findings closed or accepted with a documented reason; zero critical authorization failures; the `protected`-tier and credential-location decisions recorded.

### Milestone M6 - Public Open Source Release & Expansion (Post-M5)

Release signed SDKs, `pr3-client-c`, portable samples, benchmark report, contribution guidelines, versioned protocol and C ABI, and the supported-target matrix ([Sec. 6.5](deployment.md#65-what-ships-where)). Expand hardware targets only after measured need; revisit console scope per [RFC-001](rfc/001-console-cognition-tiers.md)'s trigger.

## 14. Success Metrics & Go/No-Go Gates

**Technical North Star:** completed, correct and authorized real-world tasks *per joule and per user intervention*, with privacy violations treated as hard failures.

Track monthly: AgentDojo attack success rate, offline task success, matched OpenJarvis comparison delta, private hybrid fallback success, average and p95 response time, joules/task, mobile RAM, model download footprint, platform-vs-bundled routing share, tool-schema error rate, unauthorized action rate, recovered task rate, user corrections per task, drafts accepted without edits, and approval-time trend.

Reliability targets carried into every release gate: unauthorized high-risk execution 0; capability replay acceptance 0; secret exposure incidents 0; incorrect object or recipient resolution ≈0; low-risk workflow success ≥95% by M4; recovery from node loss ≥99%.

**Go/no-go gates:**

- **After M0:** Can the architecture build `no_std` and `std` on supported targets, round-trip the protocol to the C client, and benchmark against OpenJarvis fairly?
- **After M2:** Can the phone truly operate offline (platform or bundled model), recover gracefully from private-node unavailability, and has the bundling decision been made on evidence?
- **After M3:** Does the security result hold on AgentDojo ([Sec. 8.5](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results)), and does learning produce reproducible quality gains or at least parity with materially better efficiency?
- **After M5:** Do consequential workflows run end to end in sandbox mode with zero critical authorization failures, and does any live provider justify the `protected` tier?

If any gate fails, reduce product scope or reuse upstream components rather than automatically expanding engineering effort.
