# ADR-004 · Portable WebAssembly tools for PR3

**Accepted 3 December 2026 for v1.** Compile Rust tools as core WebAssembly modules for `wasm32-unknown-unknown`. Embed **Wasmi with interpretation and fuel metering** in the native Rust host on Android, iOS, macOS, Windows and Linux. In a browser embed, execute the identical module with the browser's **built-in WebAssembly engine in a dedicated Web Worker**. The browser controls compilation. The v1 tool interface requires zero WASI imports. [Wasmi](https://github.com/wasmi-labs/wasmi) · [WebAssembly Web API](https://www.w3.org/TR/wasm-web-api-2/) · [WASI](https://wasi.dev/)

### What stays portable

The first integrated tool is the PR3 calculator. Native chat and the standalone browser tool API consume the same packaged module and share a conformance corpus. [Integration and test commands](../development.md#portable-wasm-tools)

The compatibility promise covers the tool's module bytes, its versioned input and output format, and its results. For v1 compute tools, the host passes bounded byte buffers through linear memory, validates lengths and decodes the result. Storage, web search, model inference, credentials and approvals belong to the PR3 host. This fits the existing core, which emits actions for its host to execute. The browser needs its own host adapters. [Core architecture](../architecture.md#42-rust-workspace-host-api-c-abi-and-protocol-client)

Both hosts must enforce a declared memory maximum. Native code meters guest execution with fuel. The browser host owns a worker it can terminate on cancellation or deadline. A browser deadline measures elapsed time and provides no instruction-count guarantee. Conformance tests should compare outputs, errors and cancellation behavior on both hosts. [Wasmi fuel metering](https://docs.rs/wasmi/latest/wasmi/struct.Config.html#method.consume_fuel) · [Worker termination](https://developer.mozilla.org/en-US/docs/Web/API/Worker/terminate)

For the first release, ship reviewed tool modules with the app or web embed. PR3 can improve through failed-turn replays, evaluated changes and versioned releases. A model-generated script gets no authority to install itself or change the host's permissions. Apple has separate rules for code that changes app functionality and for eligible plug-ins. Google Play also distinguishes app updates from interpreted code. An interpreter alone gives no distribution approval. [Apple App Review Guidelines §§2.5.2 and 4.7](https://developer.apple.com/app-store/review/guidelines/) · [Google Play device and network abuse policy](https://support.google.com/googleplay/android-developer/answer/16559646)

### What we measured

We compiled PR3's existing passage scorer into a 63,413-byte module and supplied a 4 KiB passage. Each backend had to return the same score and two independently checked checksums. The native probe also exhausted a small fuel budget. The table gives medians of 31 samples per configuration on arm64 macOS 27.2.1, Rust 1.99.0, release builds with metering enabled. The first score includes fresh engine creation, module preparation, instantiation, input copy and execution. Warm timings reuse the instance. All samples used the same module bytes. [Probe and reproduction commands](../../bench/wasm-runtime/README.md)

| Native backend | First passage score | Warm passage score | Warm checksum, 1 MiB processed | Stripped probe executable |
|---|---:|---:|---:|---:|
| Wasmi 2.0.5 | 1.17 ms | 0.392 ms | 2.79 ms | 1.58 MiB |
| Wasmtime 51.0.0, Cranelift JIT | 59.36 ms | 0.054 ms | 1.29 ms | 8.16 MiB |
| Wasmtime 51.0.0, Pulley interpreter | 69.76 ms | 1.305 ms | 10.14 ms | 8.16 MiB |

Wasmtime's JIT won repeated execution. For this scorer it saved about 0.34 ms per warm call. Wasmi saved about 58 ms preparing and running the first call. For short, occasional tools and a mobile-first host, we choose the faster first result and smaller native binary. Both Wasmtime rows use one executable containing the compiler and Pulley. The sizes describe these standalone probes. Precompiled artifacts and persistent compiler caches would change the startup comparison. [Wasmtime precompilation](https://docs.wasmtime.dev/examples-pre-compiling-wasm.html) · [Wasmtime portable interpretation](https://docs.wasmtime.dev/examples-pulley.html)

The **same module** returned identical results in dedicated workers in Chrome 158, Firefox Nightly 161 and macOS WKWebView. Each browser confirmed zero imports and rejected memory growth beyond the module ceiling. The Wasmi host linked for arm64 iOS and Android and passed Rust target checks for x86-64 Linux and Windows. PR3's core and protocol passed their browser-target checks. These experiments establish module compatibility and host buildability. Phone latency, battery use, full browser app integration and App Store review remain unmeasured.

### Why this settles the runtime choice

Wasmtime and Wasmi execute modules. WASI defines host interfaces such as clocks, files and networking. Our compute tools require a buffer exchange that a native host and a browser can both provide directly. A native JIT also makes executable-memory policy a platform dependency on iOS. WAMR supplies interpreter, AOT and JIT options, but adopting its C embedding API would add another integration boundary to PR3's Rust host. [Wasmtime architecture](https://docs.wasmtime.dev/introduction.html) · [Apple Platform Security](https://support.apple.com/guide/security/sec15bfe098e/web) · [WAMR embedding](https://github.com/wasm-micro-runtime/wasm-micro-runtime)

Keep the public tool contract across runtime upgrades. Reopen native engine selection only if a named shipping workload misses a product latency, energy or compatibility requirement on a supported device and a measured alternative meets it. Introduce a WASI interface only for a concrete integration that needs it. Neither decision is required for changes to search routing or model behavior.
