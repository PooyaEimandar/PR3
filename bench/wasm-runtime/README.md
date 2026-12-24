# WebAssembly runtime decision probe

This isolated Cargo workspace reproduced the comparison in [ADR-004](../../doc/adr/004-wasm-tool-runtime.md). The guest compiles PR3's passage-scoring code directly from [retrieval.rs](../../crate/pr3-memory/src/retrieval.rs). The native runner builds one engine at a time. Its outputs are median nanoseconds over 31 samples with a fresh engine per sample. The 1 MiB checksum scans a single 4 KiB buffer 256 times. The host independently calculates both checksums and expects two matching query terms in the passage.

From the repository root, using its pinned Rust toolchain and the installed `wasm32-unknown-unknown` target, run

```sh
cd bench/wasm-runtime
mkdir -p target/web
rustc --edition=2024 --target wasm32-unknown-unknown --crate-type=cdylib \
  -C opt-level=3 -C panic=abort -C strip=symbols -C link-arg=-z \
  -C link-arg=stack-size=32768 -C link-arg=--max-memory=2097152 \
  guest.rs -o target/web/guest.wasm
cargo run --locked --release -- target/web/guest.wasm
cargo run --locked --release --no-default-features --features wasmtime -- target/web/guest.wasm
cargo run --locked --release --no-default-features --features wasmtime -- target/web/guest.wasm pulley
```

To verify the browser embed, serve the same file and the worker on loopback

```sh
npm --prefix ../../app/pr3-app ci
npm --prefix ../../app/pr3-app run build:wasm
cp index.html target/web/
python3 -m http.server --bind 127.0.0.1 --directory target/web 8000
```

Open [the probe](http://127.0.0.1:8000/) in each browser. A pass requires score `2`, checksums `353c0fe5` and `31cf7dc5`, zero imports and rejection of memory growth beyond 2 MiB. On the recorded run the module's SHA-256 was `f40f3ac8bc8c44ea8fb8d9dd3937523101f42fb14169e32f82eafb772633505f`. Native timings exclude loading the Wasm file from disk, and browser checks measure correctness only.
