# Build, CI and quality gates

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 12. Build, CI/CD & Quality Gates

PR3 pins its Rust toolchain and dependency lockfile. Desktop workspace tests run on macOS, Windows and Linux. The macOS job checks formatting, Clippy, the trusted-side dependency boundary and the configured embedded and WebAssembly `no_std` targets. Other jobs run TypeScript and native workflow tests, benchmark-harness tests, Cargo audit, Miri and fuzzing. The native inference dependency builds from source. [CI workflow](../.github/workflows/ci.yml) · [Binding decision](adr/003-llamacpp-binding.md)

The app workflow packages the Android arm64 APK, iOS simulator app and macOS, Windows and Linux desktop apps. A separate job signs the development APK. Builds from `main` receive attestations and are kept for seven days. The release workflow publishes versioned artifacts. [App workflow](../.github/workflows/app.yml) · [Release workflow](../.github/workflows/release.yml)

**Planned verification.** The following are acceptance targets. The current checkout contains neither Kani proof harnesses nor a checked handoff specification. C ABI, UniFFI and Unreal/Emscripten smoke builds are also future work.

| Component | Planned verification | Acceptance target |
|---|---|---|
| Policy decision, capability issuance/expiry, approval-receipt binding (`pr3-core`, `no_std`) | Kani bounded model checking on the Rust source; Proptest properties | No path grants a capability without a matching receipt; expired or replayed receipts never authorize; a plugin's grants cannot widen at runtime |
| Hybrid handoff and sync protocol (`pr3-protocol`, `pr3-hybrid`) | TLA+ with TLC, or a Quint model, checked under node loss, message duplication, reordering and replay | No duplicated consequential action; state reconciles; tombstones win over stale writes |
| Audit chain | Property tests plus a standalone verifier tool | Any rewrite breaks the chain; checkpoints verify against the device key |
| Model and policy-pack updates | State-machine model plus power-loss tests | Never left without a runnable model or policy; rollback always possible |

Required test layers in addition: unit tests for every deterministic policy rule; malformed-model-output and hostile-protocol-frame fuzzing; replay and race tests; host-compromise simulation (a node that lies, a plugin that over-reaches, a UI that spoofs); power-loss and interrupted-download tests; cross-version protocol conformance; a red-team pass before any live execution; an independent security review before live consequential actions ship.

**Release channels:** `dev` (no security claims) → `stable` (signed release) → `secure-reference` (fixed hardware and reviewed configuration, if and when a `protected` or `secure` tier ships). Claims are scoped per channel and per tier ([Sec. 7.3](security.md#73-trust-tiers---dev-protected-secure)). [Sec. 11](roadmap.md#11-delivery-roadmap-epics--issues) maps channels to milestones.

**Portability warning:** Cargo compilation and the C ABI do not eliminate Apple signing, Android/iOS background limits, GPU/NPU backend availability or platform-specific SDK restrictions. Browser Wasm requires browser-adapted storage/network/scheduler adapters. Console support is not part of initial acceptance criteria.
