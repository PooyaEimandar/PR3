# Overview

[Documentation](README.md) · [What ships where](deployment.md#65-what-ships-where) · [Roadmap](roadmap.md)

## 1. Executive Summary

PR3 runs a personal AI assistant on your phone or computer. You can continue a call in text, check an answer against a local file, or review a spreadsheet and export a revised copy. Download a model once to work offline. Pairing and web search are optional.

### 1.1 Project boundaries

| Component | Responsibility |
| --- | --- |
| [Rust core](architecture.md#41-functional-modules) | Track the task, validate tool requests and apply the user’s permissions. |
| [Native apps](development.md) | Provide chat, voice, file access, local memory and approval screens. |
| [Browser](development.md#browser-workspace) | Run the core and local inference in the browser. Storage and permissions differ from native apps. |
| [Paired computer](deployment.md#63-private-hybrid-mobile--desktop) | Supply inference to the phone. Sharing a memory or moving a task is a separate choice. |
| [Other hosts](applications.md) | Embed Rust libraries or implement the protocol. The C client and additional SDKs are planned. |

The [research and evaluation tools](benchmarks.md) run separately. Using the native app requires no Python environment or cloud account.

### 1.2 Non-goals for the initial release

- Training a foundation model, shipping a full training stack on every device or claiming general model superiority.
- Running continuously while a mobile OS suspends the app.
- Giving a model direct access to keys, letting it bypass approvals or acting in someone’s name without authorization.
- Hosting a personal model in the cloud or generating a person’s likeness.
- Building a new operating system or dedicated hardware. See the [original plan](lineage.md) and [trust architecture](adr/002-trust-architecture.md).
- Running inference inside game consoles or a single Unreal HTML5 binary. See the [deferred console proposal](rfc/001-console-cognition-tiers.md).

### 1.3 The architecture in one paragraph

The host passes an input to the Rust core. The core returns actions, such as asking a model for an answer or showing an approval. The host runs the permitted work and returns the result. For a consequential action, the runtime checks the exact request against policy and approval before execution. [Follow the execution sequence](architecture.md#46-structured-intent-and-execution-sequence).

## 2. Thesis & Positioning

Can the same model complete useful tasks while the runtime prevents unauthorized actions and disclosure through tool arguments? PR3 tests that question by keeping the model, tasks and tools fixed and changing the agent loop. [Results and limits](benchmarks.md#86-results-so-far) apply to the tested builds.

### 2.1 Landscape and related work

[OpenJarvis](openjarvis-parity.md) provides a baseline for comparisons. [Related work](related-work.md) describes which design ideas PR3 adopted and where it differs. The current app uses local GGUF models or a paired computer. Platform model integrations remain [proposals](architecture.md#43-inference-strategy).

### 2.2 Differentiators requiring proof

| Question | Where to check |
| --- | --- |
| Can people finish real tasks offline? | [36 development tasks](../bench/offline/README.md) and [physical handset checks](android-acceptance.md) |
| Can a task survive disconnection or loss of a device? | [Handoff checklist](continuity-checklist.md) and [storage recovery](storage-recovery.md) |
| Can another application embed the runtime? | [Portability checks](deployment.md#66-core-portability-checks) and [SDK milestones](roadmap.md#milestone-register) |
| Can changing model or tool selection improve results? | [Learning design](architecture.md#45-learning-architecture) and [evaluation criteria](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) |

### 2.3 Research positioning

[CaMeL](https://arxiv.org/abs/2503.18813) is a reference for separating model output from permission to act. PR3 evaluates [device-bound approvals](security.md#72-required-controls) with adversarial inputs. [Verus checks](quality-gates.md) cover specific approval, ability and synchronization rules. The [benchmark protocol](benchmarks.md#81-equal-conditions-openjarvis-comparison) covers end-to-end behavior.

## 3. Guiding Engineering Principles

- **Keep the core portable.** Use safe Rust and `no_std + alloc`. The host owns I/O, clocks, scheduling and platform APIs. Keep inference off the UI thread.
- **Keep dependencies small.** Pin toolchains, isolate platform code and review unsafe boundaries. Prefer direct Rust integration. Keep Rust types and unwinding inside any future C boundary.
- **Keep basic tools usable offline.** Use deterministic calculations where possible. Require an explicit choice before connecting to a private node or an external provider.
- **Check every action.** Treat model output, retrieved text and protocol messages as untrusted input. Resolve recipients, limits and amounts in validated code. Keep authorization, keys and audit records under runtime control.
- **Measure results.** Track completed tasks, corrections, latency, energy and failures. Publish the test conditions alongside each claim.
