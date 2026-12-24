# PR3 - Portable Private Personal Intelligence

PR3 is an open-source, privacy-first personal AI runtime that works **offline on mobile and desktop**, or **cooperatively in a private hybrid** with a computer the user owns. It is not another assistant but the layer underneath one: an embeddable runtime that decides what an agent may do, owned by the user and portable across Apple, Android, Windows and Linux.

**[Releases](https://github.com/PooyaEimandar/PR3/releases)** · [Development builds](https://github.com/PooyaEimandar/PR3/actions/workflows/app.yml?query=branch%3Amain) · [Features](#features) · [Quick start](#quick-start)

<img src="pr3.gif" alt="PR3 on an Android call explaining AI to a five-year-old. The green waveform moves as PR3 speaks, then settles as it listens." width="320">

## Features

| Feature | What you can do |
| --- | --- |
| [Offline chat](doc/development.md#models) | Download a model once, then chat on your phone or computer without an internet connection. |
| [Hands-free calls](doc/development.md#calls) | Talk with PR3 in the native app, follow live captions, and mute your mic or PR3’s voice independently. |
| [Push-to-talk](doc/development.md#talking-with-pr3) | Hold the mic and release to send. Voice and text share the same chat, memory, tools, and search settings. |
| [Personal memory](doc/development.md#memory) | See what PR3 remembers and where it came from. Confirm, correct, or forget individual details. |
| [Document search](doc/development.md#local-documents) | Ask about PDFs, Word documents, or text files and open the cited passages to check an answer. |
| [Photos to Excel](doc/photos-to-excel.md) | Attach photos and ask PR3 to convert them to Excel, or type `/excel`. Check the values and export an `.xlsx` file offline. |
| [Excel review and edits](doc/excel-analysis.md) | Ask questions, compare sheets, review proposed fixes, and save a revised copy without changing the original. |
| [Optional web research](doc/development.md#research) | Turn on Web to look up current information, limit searches to chosen sites, and check the sources. |
| [WebAssembly tools](doc/development.md#portable-wasm-tools) | PR3 runs code in a local sandbox with memory and execution limits, then shows the results in chat. |
| [Interactive apps](doc/security.md#programs-the-model-writes) | Ask PR3 to build a small app or game, run it in chat, and request changes. |
| [Task history](doc/development.md#tasks) | Reopen a conversation, pick up unfinished work, or retry an interrupted request. |
| [Device pairing](doc/development.md#pairing-a-phone-with-a-computer) | Let your phone use a larger model on your computer and switch back to its own model when disconnected. |
| [Browser app](doc/development.md#browser-workspace) | Open a local model in your browser to chat, process photos, and review spreadsheets. |
| [Server and embedded tools](doc/excel-analysis.md#server-and-embedded-hosts) | Use local commands or Rust APIs to analyze spreadsheets and [convert photos to Excel](doc/photos-to-excel.md#embedded-hosts). |
| [Encrypted storage](doc/development.md#encrypted-local-storage) | The native app encrypts saved chats and memories and keeps the key in your device’s secure storage. |
| [Action approvals](doc/security.md) | The runtime checks sensitive actions against policy, requires one-time approval, and logs the outcome. |

**Security benchmarks.** In four earlier [AgentDojo](https://arxiv.org/abs/2406.13352) suites, PR3 blocked every tested prompt injection that required a tool call. A plain tool-calling loop using the same model let up to 57% through. These [results](doc/benchmarks.md#86-results-so-far) do not certify the current document build.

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
