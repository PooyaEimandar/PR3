# ADR-001 - Implementation language for the PR3 core

Part of the [PR3 documentation](../README.md).

**Status:** Accepted, 19 October 2026. **Decision:** Rust-first (v1.1/v1.2) over C++20 with C ABI (v1.0).

**Context.** Two architectures were drafted: a C++20 core with a stable C ABI, and a Rust core with direct Cargo integration and an optional C ABI. Additional targets were then raised: embedded and mobile-desktop apps, Emscripten Unreal HTML5 games, and native games on desktop, mobile and consoles.

**Decision drivers (for Rust).**
1. The first host applications are Rust/Tauri; a C++ core would put a C ABI between them and their own engine for no benefit.
2. The benchmark baseline's native layer (OpenJarvis) is Rust crates; porting, diffing and selective reuse are direct.
3. The threat model is dominated by parsing attacker-controlled bytes (prompt injection, tool output, protocol frames, connector responses); safe-by-default parsing is a product feature for a runtime that authorizes consequential actions.
4. `wasm32-unknown-unknown` with a thin JS bridge is first-class; C++→Wasm drags an Emscripten runtime along.
5. Cargo workspaces, lockfiles, `cargo deny` and a unified toolchain across eight-plus targets suit a one-person team far better than CMake.

**Revisit triggers.** This decision is reopened if (a) in-process console inference becomes a day-one requirement for a signed, funded game integration, or (b) `pr3-core` can no longer be kept `no_std + alloc` and panic-free, which would remove the custom-target console path that makes Rust viable there. Either condition is to be raised as an RFC with evidence, not decided by drift.
