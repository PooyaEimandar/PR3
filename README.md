# PR3 - Portable Private Personal Intelligence

PR3 is an open-source personal AI runtime and app. Talk to it, ask about your files or revise a spreadsheet offline. You can also pair your phone with a computer you own to use a larger model.

**[Download PR3](https://github.com/PooyaEimandar/PR3/releases)** · [Quick start](#quick-start) · [Features](#features) · [Documentation](doc/README.md) · [Roadmap](doc/roadmap.md)

<img src="pr3.gif" alt="PR3 explains AI to a five-year-old during an Android call. A green waveform moves as PR3 speaks." width="260">

## Quick start

1. Try [Latest stable PR3 on your browser](https://pooya.ai/PR3) or get the PR3 app from the website. You can try [the nightly version from here](https://pooya.ai/PR3/nightly).
2. Open **Settings → Models** and download a model that fits your device. You can chat offline once it’s ready.
3. Type a question, hold the mic and release to send, or select **Call**. The first call needs a separate [voice download](doc/development.md#calls).

Web search starts off. To look up current information, [configure a provider](doc/development.md#research) and enable **Web** in the composer.

## Features

| Feature | What you can do |
| --- | --- |
| [Offline chat](doc/development.md#models) | Run a local model on your phone or computer. |
| [Calls](doc/development.md#calls) and [push-to-talk](doc/development.md#talking-with-pr3) | Switch between voice and text in one thread. Follow captions and mute input or output independently. |
| [Personal memory](doc/development.md#memory) | Review, confirm, correct or forget a detail. |
| [Task history](doc/development.md#tasks) | Reopen a thread and resume interrupted work. |
| [Document search](doc/development.md#local-documents) | Search PDFs, Word documents and text files. Offline OCR reads scanned pages. |
| [Folder search](doc/development.md#local-documents) | Search one folder in chat. Add optional [offline Qwen search](doc/development.md#optional-desktop-folder-search) for text, photos, screenshots and video frames on desktop or a paired phone. |
| [Photos to Excel](doc/photos-to-excel.md) | Attach photos and ask for Excel or type `/excel`. Review the numbers before exporting. |
| [Excel review](doc/excel-analysis.md) | Compare sheets, check proposed fixes and save a revised copy. |
| [Web research](doc/development.md#research) | Limit a search to selected sites and inspect the sources. |
| [WebAssembly tools](doc/development.md#portable-wasm-tools) | Run tools locally with memory and execution limits. See results in chat. |
| [Interactive apps](doc/security.md#programs-the-model-writes) | Create a small app or game in chat, run it and ask for changes. |
| [Device pairing](doc/development.md#pairing-a-phone-with-a-computer) | Use a computer’s model from your phone and fall back to local inference. |
| [Browser app](doc/development.md#browser-workspace) | Open a GGUF model, process photos and review spreadsheets. |
| [Server and embedded tools](doc/excel-analysis.md#server-and-embedded-hosts) | Analyze workbooks and [convert photos](doc/photos-to-excel.md#embedded-hosts) through local commands or Rust APIs. |
| [Encrypted storage](doc/development.md#encrypted-local-storage) | Keep native chats and memories encrypted with a separate device key. |

## Downloads

**Run in your browser** · [Release](https://pooyaeimandar.github.io/PR3/) · [Nightly](https://pooyaeimandar.github.io/PR3/nightly/) · [Browser setup](doc/development.md#browser-workspace)

Open **Settings → Downloads** in the browser to get the apps for that release or nightly.

- **[GitHub Releases](https://github.com/PooyaEimandar/PR3/releases)** · Expand **Assets**. For Android ARM64, choose `pr3-<version>-aarch64.apk`. See [installation instructions](doc/development.md#dev-builds) for macOS, Windows, Linux and the iOS simulator.
- **[Nightly packages](https://github.com/PooyaEimandar/PR3/actions/workflows/cd.yml?query=branch%3Amain+event%3Apush)** · Sign in to GitHub, open a successful `main` run from the last seven days and choose **Artifacts**.

<details>
<summary>Build locally</summary>

Install the [prerequisites](doc/development.md#prerequisites). To start the macOS app from the repository root, run

```sh
cd app/pr3-app
npm ci
cargo tauri dev
```

For Android, run `script/build-android.sh --apk --target aarch64` from the repository root. Sign the APK before installing it.

```text
app/pr3-app/src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk
```

[Other platforms](doc/development.md#build-and-run) · [Model selection](doc/development.md#models) · [Browser setup](doc/development.md#browser-workspace) · [Test commands](doc/development.md#tests-and-checks)

</details>

## Documentation

[All guides](doc/README.md) · [Architecture](doc/architecture.md) · [Security](doc/security.md) · [Benchmarks and limitations](doc/benchmarks.md) · [Release criteria](doc/quality-gates.md)

## PR3?

The name is a tribute to my family. **P** is my initial. **R3** stands for my wife, my son and our dog, whose names all begin with R.

## Licence

- PR3 is licensed under [Apache-2.0](LICENSE).
- PDF scans and Photos to Excel use [Robert Knight’s Ocrs models](crate/pr3-photos/models/README.md) under CC BY-SA 4.0.