# PR3 - Portable Private Personal Intelligence

PR3 is an open-source, privacy-first personal AI runtime that works **offline on mobile and desktop**, or **cooperatively in a private hybrid** with a computer the user owns. It is not another assistant but the layer underneath one: an embeddable runtime that decides what an agent may do, owned by the user and portable across Apple, Android, Windows and Linux.

**[Releases](https://github.com/PooyaEimandar/PR3/releases)** · [Development builds](https://github.com/PooyaEimandar/PR3/actions/workflows/app.yml?query=branch%3Amain) · [Android APK paths](#downloads) · [Quick start](#quick-start)

<img src="pr3.gif" alt="PR3 on an Android call explaining AI to a five-year-old. The green waveform moves as PR3 speaks, then settles as it listens." width="320">

*Android call excerpt. The clip starts partway through the thinking pause.*

- **Local by default.** The model, speech recognition and voices run on your devices; a paired computer can lend a phone its larger model, and the phone answers on its own when it cannot reach it.
- **The model proposes, PR3 decides.** Every model output is an untrusted proposal. Consequential actions go through a structured intent, a deterministic policy, your approval with Face ID, Touch ID or a fingerprint, a one-use capability and a hash-chained audit log.
- **[Voice](doc/development.md#talking-with-pr3).** In the native app, hold the microphone and release to send one message. Choose Call for a hands-free conversation. Both use the current thread, model, memory, tools and search settings.
- **Memory you own.** Local, inspectable and deletable, with the provenance of every fact.
- **[Photos to Excel](doc/photos-to-excel.md).** Attach photos and type “Convert these photos to Excel” or start with `/excel`. Review the recognized values against the images and export a workbook offline. Available in the native and browser apps, with a local server command and an embedded Rust API.
- **[Ask about Excel files](doc/excel-analysis.md).** Attach a workbook to review it, ask follow-up questions with a local model, compare sheets or save a revised copy offline.
- **Search your documents.** Ask about an imported PDF, Word document, or text file and open the cited passage to check the answer.
- **Historical security evidence.** On [AgentDojo](https://arxiv.org/abs/2406.13352), with the same model, no prompt-injection attack that needed a tool call got through PR3 in any of its four suites, where a plain tool-calling loop let up to 57% through ([results and build limitations](doc/benchmarks.md#86-results-so-far)). These earlier frozen suites do not certify the current document build.

## Downloads

On [GitHub Releases](https://github.com/PooyaEimandar/PR3/releases), open a version and expand **Assets**. For ARM64 Android phones, download `pr3-<version>-aarch64.apk`. See the [installation guide](doc/development.md#dev-builds) for macOS, Windows, Linux and the iOS simulator.

For development builds, sign in to GitHub and open [Actions → App](https://github.com/PooyaEimandar/PR3/actions/workflows/app.yml?query=branch%3Amain). Select a successful `main` run from the last seven days and scroll to **Artifacts**.

<details>
<summary>Local Android APK paths</summary>

From the repository root, the signed test build shown above is at `target/pr3-android/PR3-0.1.1-compact-arm64-release.apk` on the build machine. Git excludes this file.

Running `script/build-android.sh --apk --target aarch64` produces `app/pr3-app/src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk`. Sign this APK before installing it.

</details>

## Quick start

```bash
script/fetch-model.sh qwen4-35b-a3b # 48 GiB+ desktop, 32.90 GB download
cargo test --workspace
cd app/pr3-app && npm ci && cargo tauri dev   # the macOS app
```

For smaller computers, use `script/fetch-model.sh qwen3.8-27b` from 30 GiB or `script/fetch-model.sh qwen3.5-4b` below that. See [model selection](doc/development.md#models) for all device classes.

In the browser, open **Settings → Models**, download a GGUF from the desktop and Android catalog, and choose **Use** to chat locally. You can also open an existing GGUF. To search from chat, set a Tavily key in **Settings → Web** and turn on **Web** under the globe beside the message field. [Run the browser app](doc/development.md#browser-workspace).

In the native app, download a model under **Settings → Models**. See the [development guide](doc/development.md) for mobile setup, configuration, pairing and benchmarks.

## Documentation

- [Overview](doc/overview.md): what PR3 is, its positioning and principles.
- [Architecture](doc/architecture.md) and [security](doc/security.md): how it is built and what it defends against.
- [Benchmarking](doc/benchmarks.md): what PR3 is measured on, and the results.
- [Roadmap](doc/roadmap.md): where the work stands and what comes next.
- [Everything else](doc/README.md): deployment, applications, quality gates, risks, decisions and the change log.

## Attribution

Photos to Excel bundles [Robert Knight’s Ocrs models](crate/pr3-photos/models/README.md) under CC BY-SA 4.0.

PR3 is **inspired by [OpenJarvis](https://github.com/open-jarvis/OpenJarvis)**, in particular its split between intelligence, inference engines, agents, memory, evaluation and trace-driven learning. It is an independent implementation, not a fork, and is not endorsed by or affiliated with OpenJarvis or Stanford.

## PR3?

**PR3** is more than just a name; it’s a tribute to my family. **P** stands for the first letter of my name, while **R3** represents the three most important R’s in my life: my wife, my son, and our dog, whose names all begin with R. A simple yet meaningful symbol of the family I cherish.

## License

[Apache-2.0](LICENSE).
