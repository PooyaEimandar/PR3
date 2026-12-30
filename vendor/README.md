# Local copies of dependencies

The root manifest applies these patches to the workspace; `tinyasr` is a path dependency of `pr3-speech`. None of the local packages are published. Run `cargo audit --deny warnings` and `cargo tree --target all --locked` when updating dependencies. Cargo audit checks registry packages, so review changes to the local sources separately.

## GTK 3

Tauri's Linux WebView uses GTK 3 and the GLib 0.18 type family. Moving only GLib to 0.20 would give the GTK crates incompatible types. The local packages keep their existing upstream versions and licenses. The source archive and original SHA-256 are recorded in each manifest. The copies include the library sources, with development targets and development dependencies removed.

- **glib 0.18.5** backports the [upstream iterator fix](https://github.com/gtk-rs/gtk-rs-core/pull/1343) for [RUSTSEC-2024-0429](https://rustsec.org/advisories/RUSTSEC-2024-0429.html). The GLib call receives a mutable pointer to its output slot. The remaining source changes make existing lifetimes explicit and remove redundant parentheses for current Rust compilers.
- **glib-macros 0.18.5** and **gtk3-macros 0.18.2** use `proc-macro-error3` with the same Syn 2 syntax tree types as GTK 3. The GTK template parser also drops unused copies of spans and field types.

On Linux run `cargo test --locked -p pr3-app --test gtk_variant`. The test reads a string array in both directions, including empty and non-ASCII strings. Remove all three patches and the Linux test dependency once the app's GTK stack moves to a fixed GLib and supported macro dependencies.

## Macro adapters

- **paste** exposes the `paste!` macro from `pastey`. This is the only macro tokenizers 0.23 uses from the original package. Remove this adapter once the server tokenizer no longer depends on `paste`. The node's parity test compares token IDs and decoded bytes with llama.cpp.
- **serde_with** exposes the upstream `skip_serializing_none` attribute from `serde_with_macros`. Only tauri-utils depends on this package. Neither of its configuration parsers uses the date adapters that brought Chrono into the lockfile. Recheck both parsers on each Tauri update.

These two compatibility packages contain only re-exports. New uses of unsupported APIs will fail at compile time.

## Snow

The Snow manifest documents its curve25519-dalek dependency update. Remove that patch when the upstream release supports the required version.

## tinyasr

The speech pack's recognizer: the Rust source of [tinyasr](https://github.com/dkaraush/tinyasr) at commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (29 December 2026, Apache-2.0), unchanged. The release on crates.io is older and has another license. Only `Cargo.toml` is PR3's own: it leaves out the static library, so that no C interface is exported, and quiets lints. `rustfmt.toml` keeps `cargo fmt` off the source. The models are not here. `config/pr3.toml` pins them.

To update, replace `src/` with the new commit's, change the commit in `Cargo.toml` and here, pin the matching model files, and run `cargo test -p pr3-speech --release --test pack -- --ignored`. Remove the copy once crates.io has a release under the Apache license that reads these model files.
