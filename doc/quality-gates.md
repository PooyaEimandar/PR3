# Build, CI and quality gates

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 12. Build, CI/CD & Quality Gates

PR3 pins its Rust toolchain and dependency lockfile. Desktop workspace tests run on macOS, Windows and Linux. The macOS job checks formatting, Clippy, the trusted-side dependency boundary and the configured embedded and WebAssembly `no_std` targets. Other jobs run TypeScript and native workflow tests, benchmark-harness tests, Cargo audit, Miri, fuzzing and the Verus proofs. The native inference dependency builds from source. [CI workflow](../.github/workflows/ci.yml) · [Binding decision](adr/003-llamacpp-binding.md) On macOS the workspace tests also attack [the box](security.md#the-project-folder-and-its-box) that a project's programs run in; Windows and Linux have no box, so there they test only the copy and its file tools.

[CD](../.github/workflows/cd.yml) packages Android, the iOS simulator, macOS, Windows, Linux and the browser app. Pull requests build only the phone apps; the desktop packages come from `main` or a manual run. A separate job signs Android. Every push to `main` builds a WASM nightly. [Promotion](development.md#promote-a-nightly) requires a successful main build, CI on its exact commit, attested checksums and an upgradeable version. Releases reuse those files.

**Verus proofs.** [`script/verus.sh`](../script/verus.sh) proves the rules where one mistake is serious, in the same files PR3 runs. A test covers the inputs it tries; a proof covers every input.

Approvals, in [`rule.rs`](../crate/pr3-core/src/trusted/rule.rs):

- With actions switched off, every action is refused.
- The user is asked only when no other action waits, the daily limit is not reached and the recipients are within the limit. Nothing is allowed without asking.
- A capability needs the user's approval, exactly the receipt that was approved and a valid signature.
- An approval or capability is over once its time has passed, never earlier and never later. An action counts towards the daily limit for 24 hours.
- Turning actions off or lowering a limit never lets an action through that was refused.
- A request is looked at only while it is fresh: at most 30 seconds old and 2 seconds ahead of the clock. Its nonce is remembered until it is stale, so the same request is never accepted twice while the clock does not go back.

Sync between paired devices, in [`merge.rs`](../crate/pr3-memory-sqlite/src/merge.rs):

- A deleted item stays deleted, whatever the other device sends and in whatever order.
- The other device can delete an item this device owns, but never change it.
- An item never goes back to an older version, and it changes owner only when its owner hands it over.
- The same change received twice does nothing the second time.

Abilities, in [`permission.rs`](../crate/pr3-core/src/permission.rs):

- An ability uses a tool only if it lists the tool, the user agreed to everything the tool needs, and this version of PR3 allows it.
- Agreeing to less or allowing less never lets a tool through that was refused.

The script then breaks the rules in 30 ways, one at a time, and Verus must refuse each. This shows that the proofs check something. [`verus.yml`](../.github/workflows/verus.yml) runs it on every pull request and push to `main`, and before a release gets its tag. Verus is pinned by version and SHA-256, and PR3 builds without it.

What the proofs do not cover: whether the code around these rules (the gate, the database and the tool registry) passes them the right facts, that a capability works only once, the cryptography, the compiler and Verus itself. Tests cover the first two. A capability works once because redeeming it takes it out of the gate.

Rules that are a single condition, such as refusing actions after untrusted text, are left to tests: a proof would only repeat the condition, and what can go wrong is the code around it.

**Planned verification.** The following are acceptance targets. The current checkout contains no Kani proof harnesses and no checked handoff specification. C ABI, UniFFI and Unreal/Emscripten smoke builds are also future work.

| Component | Planned verification | Acceptance target |
|---|---|---|
| Policy decision, capability issuance/expiry, approval-receipt binding (`pr3-core`, `no_std`) | Verus proofs of the small rule functions (done, above) and next of the gate's one-use rule ([RFC-004](rfc/004-abilities.md), Sec. 14); Kani bounded model checking around them; Proptest properties | No path grants a capability without a matching receipt; expired or replayed receipts never authorize; a plugin's grants cannot widen at runtime |
| Hybrid handoff and sync protocol (`pr3-protocol`, `pr3-hybrid`) | TLA+ with TLC, or a Quint model, checked under node loss, message duplication, reordering and replay | No duplicated consequential action; state reconciles; tombstones win over stale writes (proven for one received change after another, above; not yet for two devices together) |
| Audit chain | Property tests plus a standalone verifier tool | Any rewrite breaks the chain; checkpoints verify against the device key |
| Model and policy-pack updates | State-machine model plus power-loss tests | Never left without a runnable model or policy; rollback always possible |

Required test layers in addition: unit tests for every deterministic policy rule; malformed-model-output and hostile-protocol-frame fuzzing; replay and race tests; host-compromise simulation (a node that lies, a plugin that over-reaches, a UI that spoofs); power-loss and interrupted-download tests; cross-version protocol conformance; a red-team pass before any live execution; an independent security review before live consequential actions ship.

**Release channels:** `dev` (no security claims) → `stable` (signed release) → `secure-reference` (fixed hardware and reviewed configuration, if and when a `protected` or `secure` tier ships). Claims are scoped per channel and per tier ([Sec. 7.3](security.md#73-trust-tiers---dev-protected-secure)). [Sec. 11](roadmap.md#11-delivery-roadmap-epics--issues) maps channels to milestones.

**Portability warning:** Cargo compilation and the C ABI do not eliminate Apple signing, Android/iOS background limits, GPU/NPU backend availability or platform-specific SDK restrictions. Browser Wasm requires browser-adapted storage/network/scheduler adapters. Console support is not part of initial acceptance criteria.
