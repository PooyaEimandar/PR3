# Deployment modes

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 6. Supported Deployment Modes

### 6.1 Fully offline mobile

The app uses a downloaded GGUF model and local storage for offline document questions. Users can inspect saved passages and resume tasks in airplane mode. Web search and fetching new pages require a connection.

Document import and full-text search work before a model is loaded. For a device run, record the selected model and whether a paired computer handled inference. [Android document checklist](android-documents-checklist.md)

### 6.2 Fully offline desktop

The Tauri app runs the bundled inference backend in-process. On macOS the same app can serve its model to a paired phone. Platform-specific storage requirements are listed in Sec. 6.5.

### 6.3 Private hybrid: mobile + desktop

The phone and computer pair with a one-time code and establish authenticated Noise sessions. During delegated inference the computer can read the context it receives and returns generated text. The phone retains its task, tools and approval authority. A phone with a local model can answer when the node is unreachable. [Pairing setup](development.md#pairing-a-phone-with-a-computer)

A request that carries what the phone's memory holds - the memory notes PR3 gives with a message while that message is in the task's history, or what `recall` found - is answered on the phone, and comparing a new fact with saved ones stays there too: a memory leaves the phone only when the user shares or moves it ([Sec. 4.4](architecture.md#44-memory-and-knowledge-architecture)). A reply that repeats a memory is part of the task's chat, and the chat is sent.

Sharing a memory or moving a task is a separate user choice. The current protocol supports one peer and foreground sync. A task has one editable owner. Document and research snapshots stay on the device that imported or collected them. [Continuity acceptance](continuity-checklist.md)

Any future provider action must bind approval to the exact validated request and keep the provider credential under the same authority. A node holding its own unrestricted provider credential could bypass the phone’s decision. Scheduled background work and sealed push notifications are roadmap items. [Trust model](security.md#71-threat-model) · [Milestone register](roadmap.md#milestone-register)

### 6.4 OEM / Embedded

The core’s embedded-target checks cover compilation. An OEM deployment would also need host-supplied storage, scheduling and inference. The proposed C client and a platform-qualified toolchain have separate integration requirements. [Architecture](architecture.md#42-rust-workspace-host-api-c-abi-and-protocol-client)

### 6.5 What ships where

| Target | Implemented in the Rust workspace | Limits and remaining work |
|---|---|---|
| Android | Tauri app, local GGUF, calls, push-to-talk, offline spreadsheet workflows and a paired computer | [Device acceptance](android-acceptance.md) for voice, background replies, files, research and continuity |
| iOS / iPadOS | Tauri app and simulator build | Physical-device release validation |
| macOS | Tauri app, local GGUF inference and serving paired devices | Controlled-power benchmarks and recovery testing |
| Windows / Linux | Desktop packages | Requires Windows Credential Manager or a Linux desktop Secret Service with a persistent default keyring. See [storage recovery](storage-recovery.md). |
| Browser | Standalone Wasm core, verified GGUF downloads, on-device chat, opt-in Tavily search, calculator, PDF OCR, photo conversion, workbook analysis and approval previews | Downloaded weights are cached per site. Reload clears messages, tool traces and the search credential. Native approvals and device pairing require additional host integrations. See [browser workspace](development.md#browser-workspace). |
| Server | [SGLang inference server](development.md#running-pr3-node-with-sglang) and local [file commands](../crate/pr3-node/src/main.rs) | The model server does not own task history or run scheduled jobs. App integration and device qualification remain open. |
| Embedded hosts | Core portability checks, [PDF OCR with a standard library](development.md#local-documents), [digit recognition](photos-to-excel.md) and [calculations on host-supplied rows](excel-analysis.md#server-and-embedded-hosts) | Host bindings, C client and hardware qualification remain open. See the [milestones](roadmap.md#milestone-register). |

### 6.6 Core portability checks

CI compiles `pr3-core` and `pr3-protocol` without default features for `thumbv7em-none-eabihf` and `wasm32-unknown-unknown`. These checks cover the shared Rust libraries. [CI workflow](../.github/workflows/ci.yml)

### 6.7 Game consoles - deferred, path preserved


Revisit a console port when a studio co-funds one, a platform exposes a suitable ML API, or a devkit makes a bounded experiment practical. [RFC-001](rfc/001-console-cognition-tiers.md) records the integration options and scheduling triggers.
