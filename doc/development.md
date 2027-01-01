# Development

[All guides](README.md) · [Downloads](../README.md#downloads) · [Supported platforms](deployment.md#65-what-ships-where)

| Goal | Jump to |
| --- | --- |
| Set up PR3 | [Prerequisites](#prerequisites) · [Models](#models) · [Build and run](#build-and-run) · [Install a build](#dev-builds) · [Configuration](#configuration) |
| Start a conversation | [Talk](#talking-with-pr3) · [Speech pack](#speech-pack) · [Calls](#calls) · [Tasks](#tasks) |
| Check a source | [Local documents](#local-documents) · [Read a page](#reading-web-pages) · [Research](#research) |
| Manage data | [Storage](#encrypted-local-storage) · [Memory](#memory) · [Corrections](#correcting-memory) · [Device pairing](#pairing-a-phone-with-a-computer) · [Continuity](#phonecomputer-continuity) |
| Run another host | [Browser](#browser-workspace) · [Wasm tools](#portable-wasm-tools) · [SGLang server](#running-pr3-node-with-sglang) |
| Contribute | [Repository layout](#repository-layout) · [Tests](#tests-and-checks) · [Benchmarks](#benchmarks) · [Offline evaluation](../bench/offline/README.md) |

## Prerequisites

- **Rust.** rustup installs the pinned toolchain from `rust-toolchain.toml` on first use. Hosts that include PDF rendering need Rust 1.92 or later.
- **Tauri CLI 2:** `cargo install tauri-cli --version "^2"`.
- **Node.js 24 or newer**, for the app's TypeScript: run `npm ci` in `app/pr3-app` once. It installs the pinned compiler (TypeScript 7) and the Tauri API's types; nothing from npm ships in the app.
- **Python 3.11 or newer**, for `script/fetch-model.sh`; 3.12 for the AgentDojo harness.
- **iOS and macOS:** Xcode. **Android:** the Android SDK with NDK 27, and JDK 21.

## Models

[The built-in configuration](../config/pr3.toml) selects a local chat model by physical memory. Each file has a pinned revision, byte count and SHA-256. The native app verifies catalog files before loading or reusing them, including every shard of a split GGUF. It caches verification in memory for the same file identity and pin. The first check after startup may take time on large models. **Resume** reuses verified shards and downloads damaged or missing files.

| Device | Memory | Default |
|---|---|---|
| Computer | At least 48 GiB | [Qwen4-35B-A3B Q4_K_M](https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF/tree/3491e7cd686ae33d406931faf76db98fc6cb9c06) |
| Computer | 30 to under 48 GiB, or unknown | Qwen3.8-27B |
| Computer | Under 30 GiB | Qwen3.5-4B |
| Phone | At least 7 GiB | Qwen3.5-4B |
| Phone | Under 7 GiB, or unknown | Qwen3.5-2B |

Qwen4 requires all three GGUF files in the same directory (32.90 GB total). To use `PR3_MODEL`, point it to `Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf`. On upgrade, an explicit selection still takes priority. If Qwen4 is recommended and incomplete, PR3 can keep using an installed Qwen3.8 until Qwen4 is ready. Choose **Use** in Settings to switch a running app.

<details>
<summary>How adaptive reasoning and Deep work choose a budget</summary>

**Adaptive reasoning.** For ordinary chat, including speech sent through chat, the bundled llama.cpp backend uses the selected model to classify the current request as simple or complex. It reads up to 1,024 characters of the current question and a short excerpt of each of the two preceding conversational messages. This check uses no tools or external services. A failed check defaults to a direct reply.

For models whose template opens a reasoning block, a complex request allows up to 256 hidden tokens within the remaining context window. The visible answer keeps its usual allowance. The model can finish reasoning early. The streaming filter discards the hidden block before extracting tool calls. **Stop** applies during classification, reasoning and reply generation. No decision carries over to the next question.

Deep work skips that check. Its limits are `Config::deep_work` in `pr3-core` and `DeepWork` in `pr3-llamacpp`; the app offers it on a computer for a model with `deep_context` in `config/pr3.toml`. Measure a model with the `deep` setting of [bench/hard](../bench/hard/README.md) before giving it one.

An earlier tool exchange does not disable classification of a new question. The classifier skips tool calls and raw results. If the thread contains tool results, the planning pass stays private and only the guarded final answer can use extra reasoning. Social voice replies, summaries, specialized output formats, research reports and active tool continuations keep their existing generation paths. The standalone model server retains its configured reasoning policy.

</details>

**In the app.** No build carries a model. Open **••• → Settings → Models**. It lists the models PR3 knows with their sizes, the one recommended for this device and the one in use.

- **Download** fetches a model over HTTPS from its pinned Hugging Face revision and shows its progress. **Cancel**, a lost connection or closing the app keeps what has arrived, and **Resume** carries on from there.
- On a phone, a download waits for Wi-Fi, and one under way pauses when the phone moves to mobile data, then goes on by itself once Wi-Fi is back. **Download over mobile data**, at the top of the tab, lets downloads use mobile data instead; the choice is remembered. Low Data Mode on an iPhone, and a personal hotspot, count as mobile data. Computers download on any network. The file is named, and can be used, only once its SHA-256 matches the pin; a download that does not match is thrown away.
- The first model downloaded while none is running is used at once. **Use** switches to another, and the choice is remembered.
- **Delete** removes a model and **Discard** an unfinished download; both take a second tap.
- A model that would take more than half of a phone's memory, or three quarters of a computer's, is marked too large and cannot be downloaded or used.

<details>
<summary>Model folders by platform</summary>

Models live in the app's data folder, under `model/`, apart from the app itself: installing a new version keeps them, phone backups leave them out, and on a phone uninstalling PR3 removes them.

| Platform | Folder |
|---|---|
| macOS | `~/Library/Application Support/ai.pooya.pr3/model/` |
| Windows | `%APPDATA%\ai.pooya.pr3\model\` |
| Linux | `~/.local/share/ai.pooya.pr3/model/` |
| iOS | `Library/Application Support/ai.pooya.pr3/model/` in the app's container |
| Android | `/data/user/0/ai.pooya.pr3/model/` |

</details>

**From the command line.** `script/fetch-model.sh` puts models in the repository's `model/` folder, where debug builds on the Mac and in the iOS simulator also look:

```bash
script/fetch-model.sh            # the models config/pr3.toml selects, into model/
script/fetch-model.sh --list     # every model it knows
script/fetch-model.sh qwen4-35b-a3b    # all three files
script/fetch-model.sh qwen3.8-27b-q8
```

To run another model, change the ids under `[model]`. To change anything without rebuilding, put an edited copy of `pr3.toml` in the app's data folder (on macOS `~/Library/Application Support/ai.pooya.pr3/`). A copy that does not read - bad TOML, or a key or table PR3 does not know - is not used: the app runs on its built-in settings with actions turned off and no task erased, and Settings, **Models**, says why. `PR3_MODEL`, a path to a `.gguf` file, overrides every choice; Settings then still downloads and deletes models, but cannot switch.

## Build and run

- **macOS:** `cd app/pr3-app && cargo tauri dev`, or `cargo tauri build --debug --bundles app` for an app bundle.
- **Windows** builds use a short `CARGO_HOME` such as `C:/c` to keep the llama.cpp checkout within Windows path limits. SQLCipher's vendored OpenSSL needs native Windows Perl with `Locale::Maketext::Simple` and `IPC::Cmd`. [OpenSSL recommends Strawberry Perl](https://github.com/openssl/openssl/blob/openssl-3.6.0/NOTES-WINDOWS.md#perl). In Git Bash, set `OPENSSL_SRC_PERL` to the native executable's absolute path (for example, `C:/Strawberry/perl/bin/perl.exe`). Both Windows jobs use the [shared build prerequisites](../.github/actions/windows-build/action.yml).
- **iOS simulator:** `cd app/pr3-app && cargo tauri ios build --debug --target aarch64-sim`, then `xcrun simctl install booted src-tauri/gen/apple/build/arm64-sim/PR3.app`. Debug builds also find models in the repository's `model/` folder.
- **Android:** `script/build-android.sh` builds a debug APK for arm64 (it sets the ARMv8.2 dot-product flag llama.cpp needs). Install it with `adb install -r`, then download the phone model in Settings, or copy it in from the repository, which is quicker:

  ```bash
  adb exec-in run-as ai.pooya.pr3 sh -c 'mkdir -p model && cat > model/Qwen3.5-2B-Q4_K_M.gguf' < model/Qwen3.5-2B-Q4_K_M.gguf
  ```

Android builds run on JDK 21 and target JVM 17. The Android project builds Tauri's SDK from the path supplied by the CLI. It uses the local `tauri-android/build.gradle.kts` for Kotlin 2.3 support. Gradle stages copies of the Kotlin sources under each module's build folder. The copies use AndroidX back navigation and activity-aware plugin callbacks and leave WebSQL disabled. Use the activity-aware lifecycle methods for new plugins. When upgrading Tauri or Wry, check the SDK dependencies and these source adaptations against the new templates.

llama.cpp's CMake step does not reconfigure an existing build. After changing a `GGML_*` flag, run `cargo clean -p llama-cpp-sys-2 --target <target>`.

The Android library is linked for 16 KB memory pages (`-z max-page-size=16384`, in `app/pr3-app/src-tauri/build.rs`), which Google Play requires and without which Android warns on opening the app that it is not 16 KB-compatible; CI checks every library in the APK.

Write frontend code, workers and Node scripts in TypeScript. Run `node script/check-typescript.mts` to check tracked and new files. CI rejects handwritten `.js`, `.mjs`, `.cjs` and `.jsx` files. The three generated Wasm integrity modules are verified separately with `python3 script/build-wasm-tool.py --check`.

The webview source lives in `app/pr3-app/src`, and the active tests live in `app/pr3-app/test`. `npm run check` strictly type-checks both, including the archived email fixture. Use Node 24 or newer for the test runners; `npm test` and `npm run test:e2e` type-check before running the `.test.ts` files through Node's native type stripping. The test configuration skips dependency declaration checking because WebdriverIO's declarations overlap the DOM library; all project test source remains checked in strict mode.

The Tauri CLI compiles the frontend into `ui/main.js` before each build, and `cargo tauri dev` recompiles it as you edit. Source imports use `.ts`; the compiler rewrites them to `.js` for the webview. Generated JavaScript is ignored by Git and should never be edited by hand. The source keeps to types a compiler can simply erase, with no enums, namespaces or parameter properties.

Run `script/verus.sh` after changing `crate/pr3-core/src/trusted/rule.rs`, `crate/pr3-core/src/permission.rs` or `crate/pr3-memory-sqlite/src/merge.rs`. It proves the approval, ability and sync rules for every input ([Sec. 12](quality-gates.md)). A failed proof means that the code no longer keeps its rule: fix the code, and change the rule only with the owner's approval.

## Adding an ability

An ability ([RFC-004](rfc/004-abilities.md)) is one table in `config/pr3.toml`, a guide in the folder `ability` and tools inside PR3. PR3 offers none yet, so Settings shows no **Abilities** and the composer no picker. Programming is built and waits for its guide to be on GitHub.

1. Write its tools and give them to `Host::with_abilities` in `lib.rs`. Each names what it needs in `required_capabilities`: `workspace.read`, `workspace.write` or `program.run`. A tool that reads text from outside sets `untrusted_output`, and one that only reads sets `read_only`. A tool that needs a confirmation is refused.
2. Commit the guide as `ability/<name>.md`, at most 32 KiB. Push it before the manifest: users download it from that commit.
3. Add the manifest, `[ability.<id>]`, with the guide's commit, size and SHA-256, which `sh script/ability-guide.sh <name>` prints. `check` names the tool whose success proves the work. `limits` is optional and needs a model that offers deep work; `answer` and `thinking` may each take a quarter of `context`.
4. For every change to the guide, tools, limits or permissions, raise `version`.

**To offer Programming:** push the commit that holds `ability/programming.md`. Then remove the `# ` before its table in `config/pr3.toml` and put the line that `sh script/ability-guide.sh programming` prints in place of its `guide`. The test "programming as the configuration holds it ready" checks that table against the tools, also while it is a comment. Before a release, the box needs its [security review](security.md#the-project-folder-and-its-box).

An ability with a `workspace` permission works on a folder. `project.rs` holds the commands behind the folder button and the card of changes, and [`pr3-workspace`](../crate/pr3-workspace) the copy, the file tools, the check and the box. Its tools find the project by the chat they are called from. `needs = { device = "mac" }` is for abilities that run programs, because only macOS has a box so far.

`ability.rs` downloads and keeps the packages, `host/ability_turn.rs` runs a message with one, and `pr3-core` decides which tools it gets. The window test "Programming works on a copy, and the user applies, undoes or discards the changes" uses the real box and Cargo, so it runs on a Mac only. The window test "An ability is added, used, updated and removed" brings its own ability and server.

## Dev builds

[CD](../.github/workflows/cd.yml) builds the native packages on each push to `main`, and the phone apps for pull requests too. After a change to the desktop packaging, build all of them on the branch before merging: `gh workflow run cd.yml --ref <branch>`. Each push to `main` also deploys the [WASM nightly](https://pooyaeimandar.github.io/PR3/nightly/).

In the browser, **Get the PR3 app** opens **Settings → Downloads**. Each Pages deployment updates `downloads.json` for both channels. Release links point to the tagged assets. Nightly links point to that run’s artifacts and require GitHub sign-in. The menu hides expired files.

| File | Platform | To install |
|---|---|---|
| `pr3-<version>-aarch64-ios-simulator.zip` | iOS simulator on an Apple Silicon Mac | unzip it, then `xcrun simctl install booted PR3.app` |
| `pr3-<version>-aarch64.apk` | Android, arm64 | `adb install -r`, or open it on the phone |
| `pr3-<version>-aarch64.dmg` | macOS, Apple Silicon | drag PR3 to Applications. It is signed ad hoc, so macOS blocks the first launch: allow it under System Settings, Privacy & Security, **Open Anyway** |
| `pr3-<version>-x86_64.exe` | Windows x64 | run the installer. It is unsigned, so Windows asks first: **More info**, **Run anyway** |
| `pr3-<version>-x86_64.AppImage`, `pr3-<version>-x86_64.deb` | Linux x64 | `chmod +x` the AppImage and run it, or `sudo apt install ./pr3-<version>-x86_64.deb` |

- **Nightlies** have a signed release APK. CD keeps the packages for seven days. Verify a download with `gh attestation verify <file> --repo PooyaEimandar/PR3`.
- **Pull requests and manual runs with an empty run ID** build development packages with a temporary Android debug key. They never publish.

### Promote a nightly

1. Enable **Settings → Pages → Build and deployment → Source → GitHub Actions** once. Allow the `github-pages` environment to deploy from `main`.
2. In the [nightly app](https://pooyaeimandar.github.io/PR3/nightly/), open **Settings → Downloads → Copy ID**. For an older [successful CD push](https://github.com/PooyaEimandar/PR3/actions/workflows/cd.yml?query=branch%3Amain+event%3Apush), copy the number after `/runs/` in its URL.
3. Within seven days, open **Actions → CD → Run workflow**, select `main` and paste the ID into `nightly_run_id`. CI must have passed on that commit.

CD verifies the attested checksums, tags the selected commit and publishes those files to [GitHub Releases](https://github.com/PooyaEimandar/PR3/releases). [PR3 in the browser](https://pooyaeimandar.github.io/PR3/) serves the same WASM files you tried. The nightly stays on the newest available browser build. Before the first promotion the root links to the nightly. If only deployment fails, rerun the failed Pages job.

<details>
<summary>Version numbers across platforms</summary>

**Versions.** Every version comes from the time of the commit a build is made from ([`script/version.py`](../script/version.py)), so a later commit always has a larger one. A release is tagged `vYYYY.MM.DD.SSSSS`, the commit's UTC day and its seconds since midnight (00000-86399). For a commit `fd9a287…` made on 27 October 2026 at 08:23:04 UTC, released as `v2026.10.27.30184`:

| Platform | Version | Build number |
|---|---|---|
| Android, PR build | `2026.10.27.30184-dev+fd9a2875dc06` | `25863784` |
| Android, nightly or release | `2026.10.27.30184` | `25863784` |
| iOS and macOS | `2026.10.27` | `25863784` |
| Windows and Linux | `2026.300.15092` (Windows shows `2026.300.15092.0`) | - |

- **Dev builds** add `-dev+` and the commit's first 12 characters to the name, so a build names the commit it came from. Android shows the name in the app's info.
- **The build number** is the seconds since 1 January 2026 UTC: Android's version code and Apple's `CFBundleVersion`. It stops at 2,100,000,000, Google Play's ceiling, about 66 years on.
- **iOS and macOS** show at most three numbers, so the version is the day alone, without leading zeros (`2026.1.5`, not `2026.01.05`); the build number orders builds within a day.
- **Windows** takes four numbers of at most 65535 each: the year, the day of the year, half the seconds since midnight, and 0. The Linux packages carry the first three.
- **Newer, by at least two seconds.** Two commits that close together share Windows' half-second, and a commit whose clock ran behind gets a smaller version than the one before it. So CD refuses a commit less than two seconds after the newest release, and a build of `main` less than two seconds after the previous build of `main` (the commit its push replaced) warns that its APK will not install over that build without uninstalling it first; the next commit sets it right. `script/version.py --after <tag or commit>` runs the same check.

</details>

PR3 remains in development ([quality gates](quality-gates.md)). The iOS simulator uses a debug build. Android nightlies and releases use R8, disable debugging and refuse plain HTTP. CD [checks the manifest](../script/check-android-release.sh) before signing. Download the chat model in **Settings → Models**.

llama.cpp in the Windows and Linux builds uses AVX2 and FMA, which x86 processors have had since 2013; left alone it would build for plain SSE2, several times slower. The Linux build runs on Ubuntu 22.04 so that it also runs on distributions as old as that.

<details>
<summary>Maintainers · Set up Android signing</summary>

**Signing setup (once, by the repository owner).** The dev key that signs the APK lives only in the `app-dev` environment's secrets, which only the signing job reads. That job checks out nothing and runs nothing the build made, and takes the APK only if it matches the digest the build job reported. Make the key once and keep the file somewhere safe: losing it means every phone has to uninstall PR3 before the next build will install.

```bash
keytool -genkeypair -keystore pr3-dev.p12 -storetype PKCS12 -alias pr3-dev -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=PR3 dev"
gh api -X PUT repos/PooyaEimandar/PR3/environments/app-dev -F 'deployment_branch_policy[protected_branches]=false' -F 'deployment_branch_policy[custom_branch_policies]=true'
gh api -X POST repos/PooyaEimandar/PR3/environments/app-dev/deployment-branch-policies -f name=main -f type=branch
base64 -i pr3-dev.p12 | gh secret set ANDROID_DEV_KEYSTORE --env app-dev --repo PooyaEimandar/PR3
gh secret set ANDROID_DEV_KEYSTORE_PASSWORD --env app-dev --repo PooyaEimandar/PR3
```

The environment's branch rule lets only `main` use the key; releases run from `main` too. Until the secrets exist, the signing job fails with a message that points here, and the other platforms are still built and attested.

</details>

## Configuration

Everything lives in [`config/pr3.toml`](../config/pr3.toml):

| Section | What it sets |
|---|---|
| `[model]`, `[models.*]` | The model per device class, and the pinned models PR3 knows |
| `[traces]` | OpenJarvis-format traces of every turn, readable only by the user's account; off by default, rotated at `max_mb` |
| `[tasks]` | `keep_days`: how long finished tasks are kept, 30 by default ([Tasks](#tasks)) |
| Legacy `[actions]` | Ignored for backward compatibility; no consequential connector is installed |
| `[node]` | Whether a computer lends its model to paired phones, and where it listens ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)) |
| `[web]` | Whether PR3 offers to read web pages you link; on by default ([Reading web pages](#reading-web-pages)) |

## Encrypted local storage

The production app encrypts `memory.sqlite` with SQLCipher. It stores the key separately in Apple Keychain, Android Keystore (wrapped), Windows Credential Manager or the Linux desktop’s Secret Service. Linux needs a persistent default collection, for example in GNOME Keyring or KWallet. Existing plaintext databases migrate on first launch. Settings → **Storage** shows encryption and lock status. Apple and Android can display a recovery code after device authentication. A missing key blocks work until the original database is unlocked. See [storage and recovery](storage-recovery.md). Synthetic unit and benchmark databases can still use the explicitly unkeyed `SqliteMemory::open` API.

The native suite also exercises encryption, missing-key lockout, wrong-code rejection and recovery through the production UI/IPC. Only that scenario uses a debug-only temporary key-store fixture; it never opens the real platform vault. Other fault-injection scenarios retain synthetic unkeyed databases so the runner can inject SQLite write failures.

## The log on the device

PR3 keeps a small log in the app's data folder, `log/pr3.log`, with up to two older files of 1 MB each. **Settings → Storage** shows the latest lines, shares the whole log and deletes it.

- **What it holds:** when PR3 opened and closed, when the chat model loaded, when a model was asked and answered, on this device or on the paired computer, the steps of a call, and the source line of a fault. Each line has the time (UTC) and, where the system tells it, the memory PR3 used and the device had left.
- **What it never holds:** what anyone said, wrote or stored, file and device names, addresses or keys. An event ([event_log.rs](../app/pr3-app/src-tauri/src/event_log.rs)) has fields for numbers and PR3's own fixed words only. A new event keeps to that. Text printed with `eprintln!` does not go there.
- **Why PR3 closed:** each event is written at once, so the last line before a sudden end is there. On Android 11 and later, PR3 also asks the system at its next start why it ended before, such as "the phone ran short of memory", and logs that. iPhones have no such line yet.

With a cable, `adb shell dumpsys activity exit-info ai.pooya.pr3` shows what Android itself keeps, also for a release.

## Optional desktop folder search

In **Settings → Models → Folder search**, enable **Qwen3-VL-Embedding-2B** before selecting a folder. PR3 verifies the local weights and runs inference in a private subprocess. The first load takes longer. Disable it to release the model. Native text, OCR and filename search still work when the pack is unavailable.

On a paired phone, open **Attach**, check the option naming your computer, then **Select folder**. This sends extracted passages, image previews, sampled video frames and search questions to that paired computer for embedding over the encrypted connection. No directory grant, original file paths or audio are sent. The index and chat generation stay on the phone. The chip shows **Paired Qwen**. Remove it to stop access. The next selection starts unchecked. Typing `/dir` always uses the phone’s own search.

**Offline installation** · The pack uses about 5 GB of storage. Inference uses Metal on supported Macs, CUDA on compatible PCs or CPU. Use a trusted Python 3.13 environment and a local wheel directory for the platform. Set `PACK` to the absolute directory shown in **Folder search**, or set `PR3_VL_HOME` to an absolute path before starting PR3.

1. Place the [pinned Qwen3-VL-Embedding-2B snapshot](https://huggingface.co/Qwen/Qwen3-VL-Embedding-2B/tree/9f2f7e710d6d81056aa5c0a4f04764fec6bb7bda) under `PACK/qwen`, including the original safetensors file, tokenizer, chat template and processor configurations. No executable model code is required.
2. Create the pack's virtual environment using local packages. On Windows use `env\Scripts\python.exe` for the second command.

```sh
python3.13 -m venv "$PACK/env"
"$PACK/env/bin/python" -m pip install --no-index --find-links "$WHEELS" -r script/requirements-vl.txt
```

3. Enable the pack and select the folder again. The desktop also makes the encoder available to paired phones. Search processes up to 8,192 vectors and samples up to 12 frames per video. A visual match suggests a file to inspect. It cannot certify the file’s contents. A single numeric identifier uses literal matching.

To test with the pack installed, set `PR3_VL_HOME` and run `cargo test --locked --offline -p pr3-app --lib offline_pack_and_paired_search -- --ignored`. The test uses an isolated folder and a temporary loopback pairing.

## Local documents

[Photos to Excel](photos-to-excel.md) runs from the composer. Type `/excel` or attach photos and ask PR3 to convert them to Excel. The review and export flow bypasses the document index, chat model and web search.

[Excel analysis](excel-analysis.md) uses the same paperclip. Attach one workbook and ask a question. The native app, browser worker and local `pr3-node analyze-excel` command use the shared workbook reader and calculation engine.

Drop a file into chat or use **Attach → Select file**. To save a document for later, drop it into **History → Saved files** in the native app. PR3 stores the extracted text in its encrypted index. Open a citation to check the page.

To discuss a document by voice, wait for its filename to appear above the message box, then start **Call**. The call keeps that selection until you hang up. Saying a file path does not grant access to it.

| Host | Reading scans offline |
| --- | --- |
| Android, iOS, macOS, Windows and Linux | The same reader handles attachments and permitted folders. **Stop** cancels a manual import between chunks or pages. |
| Browser | Attach one PDF, open **Read pages** or search for words. A loaded local model can answer from selected passages. Web stays off for the attachment. Reloading clears it. |
| Server or embedded host with Rust `std` | Run `pr3-node read-pdf file.pdf` for JSON with `pages` and one-based `ocr_pages` and `skipped_pages`, or call [`pr3_pdf::read`](../crate/pr3-pdf/src/lib.rs). Bare-metal devices need a host to render and recognize the pages. |

PR3 keeps selectable text and renders image-only pages for the bundled OCR models. It also checks pages with a short text layer over a large scan. Check names, dates and numbers against the original. A citation verifies the extracted text. Recognition works best on clear printed Latin text.

**Limits** · 64 MiB per file, 8 MiB of extracted text and 4,096 PDF pages. Unlock encrypted PDFs before importing them.

PR3 scans up to 64 pages of a PDF, and only pages whose images stay within 40 megapixels and 128 MiB each, and twice that together. It measures them before unpacking them, so a small file cannot fill the memory. A page past a limit, or one that cannot be drawn, keeps its selectable text, and PR3 says which pages it did not scan.

After an answer from a file, PR3 looks up the next question in the same file if you name it, or if the loaded model finds that the matching lines answer it. Everything else goes to the chat. Attach the file again to be sure.

The native library also reads Word paragraphs and table cells (.docx), Markdown/MDX, source, configuration, CSV and other UTF-8 or Latin-1 text, including files without an extension. It holds up to 2,000 snapshots or 128 MiB of text.

**Folder search** · Choose **Attach → Select folder** or type `/dir` in the native app. Pick a directory, wait for its name above the composer, then ask a question. PR3 searches that folder and its subfolders locally by default. Web and tools stay off. You can [opt in to paired embeddings](#optional-desktop-folder-search) for one folder at a time. To refresh the results, remove the chip and select the folder again.

- The folder index lives in memory for this thread. Removing the chip, switching threads or quitting discards it. Previous answers and filenames remain in chat history. Old background grants end on startup. Previously indexed copies remain under **History → Saved files** until you remove them.
- PR3 skips hidden files, known credential filenames, dependency directories and filesystem symlinks. It reads supported documents, text, XLSX cells and screenshots. Apple devices use Vision to identify possible subjects and read text in images and up to 12 frames per MP4, M4V or MOV. On Android 8.1 and later, PR3 reads text from up to 12 sampled frames in those video formats. A short scene can be missed. Audio is excluded.
- The index combines filename and full-text search with English sentence embeddings when available on Apple devices. The first 8,192 passages, distributed across files, get vectors. Other native platforms can read text in PNG, JPEG and WebP using PR3's OCR. Without vectors, the local model can suggest alternate search terms when a question has no matches. A loaded local model answers from a limited selection of results. Check originals for important details.

Search by filename or contents to see matching snapshots and their passages. Select or remove a file from its result. The paperclip beside the globe imports ordinary documents into the local library and attaches them to the next message. Removing an attachment from the composer keeps the library copy. **Ask PR3** searches and selects up to three quotations. The runtime checks each quote against its live source before showing an answer with filename and line range. It suppresses unchecked model text for document turns. **View source** opens the full passage, including after restart. These are extractive answers: quote authenticity is verified, while relevance and completeness still depend on retrieval/model selection. Source instructions never grant action authority.

**Remove** uses the red confirmation dialog. It removes the snapshot, its search index and dependent local conversations/follow-ups, so retained chat/summary text cannot resurrect it. Removal is refused while a task is running; original device files and previously exported copies are unchanged. Explicit diagnostic trace exports are separate plaintext copies and remain subject to their own retention. Document IDs include a content fingerprint, so a task shared with another device cannot silently resolve to an unrelated file with the same local row number. Document snapshots themselves are not synchronized.

Email and contact sync are retired. The legacy `[actions]` configuration has no effect.

## Reading web pages

Paste a link and ask about it, and PR3 reads that page: over HTTPS only, at most 2 MB in 20 seconds, as text, in parts of 3,000 bytes. It reads only links you wrote in the task, never one the model makes up or finds on a page, and refuses addresses on your own network. A page is text from outside your control, so in a turn that read one PR3 asks for nothing that acts, such as sending an email: ask again, and the card names the sites the conversation has read. Settings, **Web**, turns it off and on again, and `[web] enabled = false` leaves the tool out altogether. The design is [RFC-002](rfc/002-reading-web-pages.md).

Approval cards retain source labels after folding and restart, including when asking again about a pending draft. SQLite schema v8 stores host-supplied origins atomically with each tool result; redirected, cached and failed reads preserve the adapter's actual origin. Labels come from retained results in the task and its explicit follow-up chain, bounded to eight tasks total, never from page text, tool arguments, replies or summaries. The display deduplicates at most 64 labels, each at most 256 characters, and shows an overflow notice when bounded. Legacy web records or untrusted results without origins say that the source was not saved; PR3 does not guess the final site.

Source labels follow their exchange when split into a new task and travel with explicitly shared tasks. Deleting the original task removes its display labels. Schema v17 keeps document passage identities and external-source markers on follow-ups so that document removal and memory checks still work when ancestors disappear. This protection extends beyond the eight-task display limit. Upgrading backfills references from surviving ancestors. PR3 cannot reconstruct missing links to an ancestor deleted before the upgrade. **New thread** does not inherit it. A failed source write stops the turn; **Retry saving** preserves the result and metadata without rerunning the tool. Tool history, same-turn trust state and approval receipts are never replayed to restore labels. A restored draft still requires fresh approval; transferred pending tasks still require review. Approval checks and execution limits are unchanged. Physical-device acceptance remains separate from the deterministic storage/host regressions.

## Tasks

PR3 groups the conversation into tasks ([Sec. 4.8](architecture.md#48-tasks-and-conversation-continuity)). They are kept in `memory.sqlite` with their chats, so they survive closing the app.

### Start and resume a conversation

Messages normally stay in the current thread for 10 minutes after the last answer. If PR3 suggests separating a new topic, choose **Start new thread** to move the exchange or **Keep here**.

| In History | What happens |
| --- | --- |
| **New thread** or say “new topic” | Clears the composer and keeps earlier chats. An empty selection survives restart. |
| **Continue thread** | Reopens an unfinished conversation. Selecting a running thread shows the live answer. |
| **Finish thread** | Keeps the chat and clears stale approvals without running pending work. |
| **Follow up** | Opens a linked thread using a summary. Preparing it can take a moment on a phone. |
| **More → Delete** | Asks for confirmation, then removes the task and chat. |

Wait for the reply or handle a live approval before changing tasks. After restart, PR3 restores a recent conversation, a waiting approval or an explicitly chosen follow-up.

### Find and finish tasks by voice or text

- Say or type, as the whole message: "what is still open?" to list open tasks; "carry on with the document review" (or "back to", "resume", "pick up") to go back to that task, or to follow it up if it is finished; "what happened with the trip?" to see where it stands; "export the trip" to export it. PR3 matches the words against each task's title and first message, and offers a choice when several unfinished tasks match. Words that name no task go to the model as usual.
- To finish from a message, say "finish this task", "finish task about the trip", or "mark the trip as done". "This task" means the thread opened from History, or the current conversation. Several matches are offered for you to choose; an unknown name reports that no task matched. These commands never go to the model. An explicitly finished task stays finished after restart; **Follow up** opens a new linked task.
### Recorded results and interruptions

Look for **Recorded by PR3** to confirm a memory change. Use **View source** to inspect a checked document quotation.

| If you see… | What to do |
| --- | --- |
| A running answer | Choose **Stop** to cancel. PR3 waits for work already in progress to report its result. Saved changes remain. |
| An interrupted conversation | Open **History → Continue thread**. **Edit last request** restores the words to an empty composer. Check results and reattach any files before sending. |
| **Needs attention** | Use **Retry last request** for a fresh attempt with validation and approval. Choose **Finish thread** if you’re done. |
| **Outcome unknown** | Check the destination before continuing. PR3 disables retry when an action may have executed. |

<details>
<summary>Background execution and recovery</summary>

Android runs a [special-use foreground service](https://developer.android.com/develop/background-work/services/fgs/service-types#special-use) during an active reply. The notification opens PR3 without exposing message content. The service releases after the last turn and never uses the microphone. If Android denies startup, the answer continues at normal priority. Declare the use case when submitting to Google Play.

A recreated webview follows the original task and keeps **Stop** available. Updates, force stops and process termination can interrupt work. PR3 records a checkpoint before a device check. An interruption before the result is saved prevents automatic approval and retry. Older interrupted turns lack a checkpoint and also require review.

PR3 draws recorded results separately from the reply. Exports quote reply lines, and speech omits model-generated result labels. Evaluation traces keep the bounded generation separately from `runtime_content` when the runtime replaces it. The Respond step and final result show what the user received.

</details>

### Export and retention

- **Export**, in a task's **More**, saves its chat as Markdown, each reply as a quote, and its record and hash-chained events as JSON (`pr3.task/2`, including explicit finish and recorded results): through the share sheet on iOS and Android, and a save dialog on a computer.
- The default retention period for finished tasks is 30 days after their last change. Set `keep_days` under `[tasks]` to change it. Zero keeps finished tasks until the app closes. Unfinished tasks stay until they finish. Only the owner ages out shared tasks. A read-only replica remains until the owner's deletion arrives or the user deletes it explicitly. **Delete** on either device removes the shared task on the next exchange.

## Correcting memory

- Say **Remember that the project meeting is at 15:00** (or **Update memory: …**). PR3 compares the new fact with existing notes and offers **Replace #…** or **Save separately**. Review changes nothing and survives restart in the task history. A local model compares the person and attribute/event across paraphrases, languages and negation; it suggests possible updates and never decides which fact is true or writes a replacement.
- Explicit command forms cover English, Persian, Arabic, Spanish, French, German, Chinese (simplified/traditional) and Japanese. Examples: `به خاطر بسپار: من در دبی زندگی می‌کنم.`, `احفظ في الذاكرة: أسكن في دبي.`, `Recuerda que vivo en Dubái.`, `Mémorise: J’habite à Dubaï.`, `Merke dir: Ich wohne in Dubai.`, `记住：我住在迪拜。`, `覚えて：ドバイに住んでいます。`. The [command table](../app/pr3-app/src-tauri/src/memory/commands.rs) lists supported whole-message forms; questions, quotations and negations do not become direct commands. Status labels remain English. Other natural-language statements go through the model's `remember`, which a chat turn keeps at once unless it names a person or number the latest message never said (then **Keep** / **Dismiss** in the chat).
- For an exact target, say **Correct memory #3: The project meeting is at 15:00.** or a localized form such as `تصحیح حافظه #۳: من در دبی زندگی می‌کنم.`. ASCII, Persian, Arabic-Indic and fullwidth digits are accepted in ids. Memory ids appear in Settings → Memory. The old fact stops being recalled; a stale, missing or expired id fails visibly. The complete new fact is preserved in its original language. Exact-id correction and **Save separately** do not need a model.
- **Review & confirm** in Memory checks a model proposal locally before confirming it. A possible match returns **Replace #…** and **Keep both** without confirming anything. A failed or incomplete check requires an explicit choice, including **Confirm separately** when no candidate could be established. All unconfirmed proposals stay out of automatic factual notes, including proposals made in the current chat; `recall` can show proposals from the current task with their proposed status; proposals from other tasks are excluded from both search and fallback results until confirmed. The first resumed question receives at most three recent user-message excerpts from its own task (384 bytes each, marked if truncated). Recall uses the same bounded context and includes the current user statement, separately labelled as conversation context, not saved memory.
- Semantic matching never uses a paired node or remote backend. It reads up to 1,000 recent live rows, compares at most 24 same-principal facts in at most four batches of eight, and bounds each JSON payload to 5,000 bytes. Expired/superseded memories are omitted, the model can return only ids actually supplied in that batch, and changed memory invalidates a slow comparison. A partial/invalid check is disclosed and does not silently save or confirm. If no local semantic backend is available, the existing wording check remains available and its limitation is reported. This is a bounded review mechanism, not a semantic index over the entire store.
- Replacing retires the old fact and identical pending proposals and clears cached task summaries in the same database transaction; privacy, identity and retention remain attached to the corrected fact. Forgetting its newest version erases those earlier versions and proposal branches too. Stop cancels a chat comparison; its late result cannot save a fact. No model comparison grants approval for an action.

<details>
<summary>Run the multilingual correction tests</summary>

The opt-in local-model regression uses the checked-in [synthetic corpus](../app/pr3-app/src-tauri/src/memory/semantic_cases.json):

```sh
cargo test -p pr3-app --lib --offline memory::semantic::tests::installed_model_matches_multilingual_correction_corpus -- --ignored --nocapture --test-threads=1
```

The test exercises the full review path at seeds 1, 2 and 7 and verifies that review does not change storage. On 4 November 2026, Qwen3.5-4B passed all 30 checks after adding constrained JSON output and stable ordering within batches; the pre-fix full-path check passed 25/30. The earlier 3 November direct-prompt seed-42 result (10/10) did not cover the production ordering or multiple seeds. The corpus includes English paraphrase, Persian, Arabic, Spanish negation, French/German, Chinese, Japanese, wrong-person/wrong-attribute negatives and an instruction inside a fact. It is development regression evidence, **not held-out accuracy or mobile latency evidence**. Larger stores, other models and broader language coverage still need evaluation. Grammar constrains syntax, not meaning; the host still validates ids, rejects partial output, and leaves replacement to the user.

</details>

## Talking with PR3

The message field expands as you type or paste, up to six lines or about a third of the visible height. Longer drafts scroll inside the field. On a phone, Return adds a line and the arrow sends. On a computer, Enter sends and Shift+Enter adds a line. Ctrl+Enter or Command+Enter also sends.

Hold the microphone beside Send, speak and release to send one message. You can pause without sending. The same control works with Space or Enter when focused. Escape, losing focus or a cancelled touch discards the recording. A two-minute limit protects against a missed release. A draft you typed stays in place. Use **Settings → Language & Voice → Spoken replies** to hear replies to single messages.

Choose **Call** for hands-free conversation. Both controls use the same chat host, model, memory, tools and search permissions. Select the language before recording. Recognition and playback run on the device. The first use may prompt for microphone and speech recognition access. Approvals require an on-screen decision.

<details>
<summary>Language support and platform requirements</summary>

**Settings → Language & Voice** has three choices:

- **Default language:** PR3 listens in it and holds calls in it. The button beside the microphone switches to the next of your languages this device hears, and the language button in a call changes the default too.
- **Voice:** female or male, for calls.
- **Add or remove language:** what the default language is chosen from. The list has what this device hears or speaks (on Android 13 and later also what it downloads on first use) and what the speech pack hears, as far as the chat models understand it. That holds even when a device fails to list its own languages. `languages` under `[model]` in [pr3.toml](../config/pr3.toml) names those, after the table Qwen published for Qwen3. Persian is left out for now, because calls have no voice for it; adding `fa` to that list brings it back.

When something is missing for the default language, a line below it says what. A reply is spoken by a voice for the language it is written in, among yours; a reply in two languages is spoken a run of sentences at a time. When you remove the default language, the next one takes its place. The choices are remembered, except for a language PR3 no longer offers.

- **macOS and iOS:** the Speech framework's on-device recognition. If your language has none, turn on Dictation for it (System Settings, Keyboard on a Mac); its on-device model comes with it. Better voices download in the Spoken Content settings. `src-tauri/Info.plist` gives `cargo tauri dev` the usage strings macOS asks for.
- **Android 12 and later:** the on-device recognizer. On first use Android may offer to download the language's speech model (about 60 MB). In the emulator, turn on **Virtual microphone uses host audio input** in the extended controls.
- **Arabic:** on 4 December 2026 a Mac (macOS 27.2) had an Arabic voice (Maged) but no on-device Arabic recognizer; the Android emulator (API 36, Google's speech services) had neither. PR3's speech pack hears it ([below](#speech-pack)); the device's voices still speak the replies, so in a language with no voice here PR3 hears you and shows its answers.
- **Simulator and emulator:** both hear through the Mac's microphone, so Simulator and the emulator need microphone access on the Mac (System Settings, Privacy & Security, Microphone). Without it the emulator records silence and the simulator's audio stalls until iOS ends the app. From the command line, start the emulator with `-allow-host-audio`. Some simulator runtimes ship a damaged on-device speech model ("Failed to initialize recognizer"); test transcription on a Mac or a phone instead.

</details>

## Speech pack

For a language your device can't hear, add it in **Settings → Language & Voice** and download the **Speech pack** below. The card is there only while one of your languages needs it, for the microphone or for calls. It fetches only what your languages need: one file of 30 to 40 MB for a language or a group of related ones, and 2 MB that all of them share. Add another language later and the card shows what is missing. Downloads on phones wait for Wi-Fi unless you enable **Download over mobile data** under **Models**.

The pack hears 77 languages, Arabic among them. PR3 offers 69 of them. The chat models do not list Amharic, three Kurdish codes, Kyrgyz, Mongolian and Turkmen, and Persian waits for a voice in calls. Calls in nine languages hear better with it (see [Calls](#calls)). Removing the pack deletes every language of it and leaves only the device’s own recognition languages.

An earlier version used another model, one file set of 0.70 GB for 30 languages. PR3 deletes it at the next start, and the card offers the new pack. Filipino is the one language the new pack does not have.

<details>
<summary>Audio capture, model files and recognition tests</summary>

The recognizers are [tinyasr](https://github.com/dkaraush/tinyasr)'s (Apache-2.0), which runs from source in [vendor/tinyasr](../vendor/README.md#tinyasr). `[speech_pack]` in [pr3.toml](../config/pr3.toml) pins every file and says which one hears a language, under which of its codes, and which languages calls hear with it. The files live in the app’s model folder. Each model hears exactly the language it is told, so PR3 passes the one you picked.

It listens to the raw microphone at 16 kHz (`AVAudioEngine` on Apple devices, `AudioRecord` on Android), cuts what it hears at each pause of 0.7 seconds, or at the next quiet moment after 20 seconds, and transcribes each stretch; while you speak it shows what it has about once a second of speech. Only the microphone is asked for, not speech recognition. The model loads the first time PR3 listens in a language that needs it, in about 0.2 seconds, and runs on up to four threads of the CPU. It takes about 120 MB of memory.

- **For development:** `script/fetch-model.sh speech fa ar` puts the files these languages need in the repository's `model/tinyasr/`, where debug builds find them, verified against the config's SHA-256.
- **Tests:** `cargo test -p pr3-speech --release --test pack -- --ignored --nocapture` runs the English and Arabic models on sentences said by a Mac's voices, on a long recording, and on silence and noise; `cargo test -p pr3-app --release speech_pack -- --ignored --nocapture` runs it behind the recognizer, on two Arabic sentences with a pause between them. `PR3_ASR_DIR` names another folder with the files. The speech pack workflow in `test/workflow.test.ts` downloads a scripted pack for Urdu, listens in it through the real recognizer with a scripted microphone and model, adds Arabic, and removes both; write the text it should hear to `pack-heard.txt` in the e2e folder.

</details>

## Calls

1. Open **Settings → Language & Voice → Calls** or select **Call** beside the microphone.
2. Download LFM3-Omni-2B and its audio projector (1.61 GB, LFM Open License v1.0). See the [pinned files](../config/pr3.toml) under `[call.model]` and `[call.projector]`.
3. Choose a voice. A call is in your default language where it is one of the 19 that calls speak. Urdu, for example, is not: a call then uses the last language you picked in a call, or the system's, and says so.
4. Start a call. Speak when the screen shows **Listening**. Captions and the timer stay on screen. The green light moves during playback unless reduced motion is enabled.

| Control | What happens |
| --- | --- |
| **Mute mic** | PR3 stops hearing you. You can still hear replies. |
| **Mute** in the audio picker | Playback stops and captions continue. Selecting an audible output resumes speech at the next phrase. |
| **In phone** or **Speaker** | Switch outputs. Android 12 and later may show **Bluetooth** or **Headset** in place of **In phone**. A Mac offers **Speaker** and **Mute**. |
| The language button | The call goes on in the language you pick, and it becomes your default language. What PR3 was saying stops; the conversation is kept. It offers the languages you added in Settings once their download is here, and marks those calls do not speak. |
| Minimize | Keep talking in the background of the chat. Return using the bar below the header. |
| **End** | Tap to hang up or say “Please end this call.” You can continue typing in the same thread. |

Mic and output settings survive minimizing and reset on the next call. Approvals still require a decision on screen.

For online questions, set up [Web](#research) **before starting the call**. PR3 takes the source selection at the start.

**Android call audio.** On Android 12 and later, PR3 requests a hands-free device from [Android's communication devices](https://developer.android.com/develop/connectivity/bluetooth/ble-audio/audio-manager) before it starts recording or speaking. Android selects the matching microphone. The app keeps an active external headset when several are available. It waits up to six seconds for a route change and tries the earpiece if the car refuses or disconnects. A Bluetooth connection for music alone is insufficient. Enable call audio for the car in the phone's Bluetooth settings. **Speaker** selects the phone's loudspeaker. Device changes preserve playback mute. Ending the call releases the request and listeners. Earlier Android versions use system routing.

<details>
<summary>Recognition, response timing and interruptions</summary>

**Recognition.** LFM3-Omni hears the caller as they speak. In Arabic, Danish, Finnish, Hebrew, Italian, Korean, Polish, Swedish and Turkish, where it misheard more (see the [change log](changelog.md)), a call hears with the speech pack instead once its file for the language is here: PR3 keeps the turn in memory and transcribes it when it ends. LFM3-Omni then handles only turns the pack makes nothing of. `calls` under `[speech_pack]` in [pr3.toml](../config/pr3.toml) holds the list. Calls never trigger a download.

When LFM3-Omni hears and a second whole word was nearly as likely as the one it wrote (at most one logit apart), the local chat model compares the two readings or asks for clarification. It cannot invent a third reading. The speech pack gives one reading and no measure of doubt.

**Response time.** Calls and push-to-talk use the selected chat model. A greeting can use a short generation with an optional confirmed name. Acknowledgments keep chat context. The model can select extra reasoning for complex questions as described under [Models](#models).

With Web off, an on-device call answers most talk directly and begins speaking the first phrase during generation. That holds for advice and explanations, and for a follow-up or a correction when the question before it took no tool, document or memory. The model gets this call's exchanges, up to 4 KB, and nothing from the chat before the call; a reply that the caller then corrected is left out. Told to act, to look something up or to use what it remembers, PR3 takes the regular chat path with its tools. Chat timing excludes playback.

Before each answer the model takes one or two short steps with instructions of their own: whether to hang up, and what kind of request it heard. The engine keeps where those instructions end and sets the conversation aside meanwhile, so a step reads only the new words, and the answer goes on where the last one ended (`Engine::step` in `crate/pr3-llamacpp`). With Qwen3.5-4B each kept state takes about 52 MB, up to 256 MB together, freed when the call ends. The first answer would still wait for these instructions to be read once, so PR3 reads them right after its greeting, while the caller speaks.

In a direct answer PR3 answers what is common knowledge. Asked for a phone number, an address, a price, a deadline, opening hours, an error code, or something about you that you have not told it, it says that it does not know it and stops there. A name you ask it for is a suggestion. Direct answers take the likeliest words (temperature 0), so that a fact does not change from one time to the next. A question of fact often takes the regular chat path instead, and always with Web on: of 178 such questions with Web off, the phone's model sent 49 to a direct answer. On that path an answer without tools takes the likeliest words too, and follows the same rule about what it may state; before, it made up a phone number and a deadline.

In Arabic a spoken answer without tools begins with **notes**: the model first writes the facts of the answer in English, in square brackets, which a grammar forces into English letters, and then answers in Arabic. The notes reach neither the voice, the chat nor the next request (`voice_call/notes.rs`). Qwen3.5-4B knows more in English: of 132 easy Arabic questions, replayed once through the call's own routing on a Mac, 22 were wrong before and 6 with the notes and the likeliest words. After a half-heard first turn, all ten ways to ask for the capital of the UAE got Abu Dhabi; with the likeliest words alone five said Dubai. Other languages have no notes: French went from 1 wrong answer to 5, Hindi was answered in English, and the rest gained nothing or one answer. What the model has wrong in English too stays wrong. `phone_model_answers_common_knowledge_and_invents_nothing_about_the_caller` checks this with the phone's model.

**Call timing.** For a spoken answer, the native diagnostic line `PR3 call ms` contains three durations. Recognition starts at the end of the turn detector's silence window and ends with the transcript. Answer time includes routing, tools, model reasoning and generation up to the first speakable text. Speech queue time runs from that text to the first audio submitted to the output device. Hardware and Bluetooth playback delays are outside this measurement. Greetings and turns that end before any audio is queued produce no timing sample. The diagnostic contains no transcript or audio.

**Memory.** The call model's weights stay in the mapped file, so Android can drop them and read them again when memory is short. llama.cpp's default on a CPU is a rearranged copy that the system cannot take back; the chat model keeps it, because reading a prompt is about 2.2 times slower without. On a Mac's CPU, a call with Qwen3.5-4B holds 4.3 GB that cannot be taken back, against 5.2 GB with both copies.

**Push-to-talk.** The offline speech pack drains the microphone buffer on release and closes capture before waiting for model inference. Trailing audio uses the same pause and length limits as live speech. A recording needs at least 100 ms of detected speech. An unchanged preview can be reused. Losing the microphone discards the incomplete message.

**Taking turns.** Speech starts a turn after 160 ms. One second of quiet ends an ordinary turn, with a 30-second upper limit. On Apple devices and Android recorders with active echo cancellation, speaking for about 240 ms during an answer cuts it off. PR3 flushes queued audio immediately, keeps the previous 600 ms of microphone input, and waits for 1.6 seconds of quiet after the interruption. On Mac, transcription can start after half a second of quiet. If speech resumes, PR3 discards that preview. Without echo cancellation the microphone ignores playback and its echo. During a silent lookup or muted reply, PR3 requires 400 ms of speech in a 500 ms window. A brief acknowledgment after an interrupted lookup can finish that same lookup without another request.

**Conversation continuity.** Both inputs continue the current thread. The host keeps the full answer and tool results. Hearing a greeting, interrupting playback or changing the audio route creates no duplicate entry. Spoken memory proposals are marked in Settings. A name supplied in chat is conversational context, separate from confirmed memory. When the caller spells a word as individual letters, PR3 asks for confirmation without searching.

**Answering.** LFM3-Omni handles speech. For app calls it skips the separate dialogue model pass and keeps up to 32 recent exchanges for recognition and follow-ups. On the first utterance the on-device recognizer can use the last eligible user message from the current thread to compare two acoustic candidates. It can change only one complete word, and only if both option orders agree and the lookup policy is unchanged. The selected chat model handles the conversation, with the same pairing and memory rules as a typed message. A call reserves its thread until hang-up. Interruptions signal the active turn to stop. If the answer has already been saved, playback can stop without losing the answer. Code blocks and detailed citations stay in chat.

**Waiting.** While the writer prepares the first phrase, the call screen shows **Thinking** and the speaker stays quiet. **Speaking** begins when playback starts. With call audio set to **Mute**, **Thinking** changes to **Replying** when the first caption arrives.

</details>

<details>
<summary>How calls handle online questions and current facts</summary>

**Online questions.** Enable **Settings → Web**, configure a Tavily or Brave key and turn on **Web** in the composer before starting a call or recording a message. A call takes its source selection at the start. Restricted website searches go through chat research. A local classifier checks automatic searches, including questions about prices. Questions about search availability use the actual Web setting and provider configuration. No API key enters the prompt. Explicit search commands can authorize a lookup directly. Calls keep questions about attached files, requests to stay offline and known personal topics out of search. If the memory check fails, the search stays off. An immediate follow-up can reuse a successful public query. The search check runs independently on the proposed query. It cannot append private conversation history. Audio, saved notes and model-written text stay out of search queries. General results can include undated documentation. For local conditions and forecasts, the provider searches general pages from the past day. PR3 keeps only results dated today in UTC and asks the model to distinguish observations from forecasts. The model receives up to four untrusted snippets and source names. With Web off or no key, ordinary questions remain offline and explicit searches explain the limitation.

**Current facts.** Both voice inputs use the same freshness checks for current conditions and markets. Market questions use recent dated news and retain the limits on conclusions the evidence supports. A disabled provider or missing key cannot produce a live result.

</details>

<details>
<summary>Greeting, playback and platform differences</summary>

**Start.** After an answer the chat model reads the conversation ahead of your next message, and may sum it up first. On a phone it does so on six cores, and the call model warms up on six of the same eight. With both at work, the call model took 89 and 129 seconds to get ready right after a typed answer on a Galaxy S25 Ultra, not 3. So a starting call first ends that work (`Host::give_way`); what was read is kept. Three calls started that way since had it ready in 3.9, 4.7 and 7.2 seconds, on a warm phone that had slowed its processor.

**Greeting.** PR3 rotates three openings in each call language and includes the first name from confirmed user memory when available. The greeting starts the voice conversation and stays out of the saved transcript. A separate, silent synthesis during warm-up measures speech speed.

**Playback buffering.** The [speech engine](../crate/pr3-llamacpp/src/voice.rs) starts with a short phrase, usually up to ten words. It measures synthesis speed after the first audio packet and buffers enough speech to avoid gaps. On Android, the chat model pauses while speech is made and resumes during playback. See the [change log](changelog.md) for earlier device measurements.

- **Platforms:** Macs and iPhones, on Metal, and Android phones on the CPU. On a Mac's CPU the model spoke only as fast as real time, its first sound 1.1 to 1.9 seconds after you stop. Neither of llama.cpp's GPU backends ran a call on a Galaxy S25 Ultra ([change log](changelog.md)), so on Android the call model runs on the CPU, on all but two of the phone's cores (four to six), and measures as it warms up how fast it makes speech. A slow warm-up can delay playback. It leaves calls available. If synthesis produces no audio after a retry, PR3 ends that attempt and the call button remains available. The memory check still requires a phone with about 8 GB or more. The S25 Ultra's warm-up made speech at 1.2 to 1.5 times real time; in its calls (5 December 2026) the first sound came 1.7 to 1.9 seconds after the question (median) and speech was made at 0.88 to 0.98 times real time, so a long answer paused for up to half a second. On Android PR3 uses the selected communication device and supports interruptions when the [Android echo canceler](https://developer.android.com/reference/android/media/audiofx/AcousticEchoCanceler) is active on the recording session. A call records from the phone's microphone for voice calls, which evens out the voice and takes out the room's noise; the microphone and recognizer accept quiet speech down to -60 dBFS between answers. During playback, interrupting requires speech above -46 dBFS to reduce false starts from residual echo. On the S25 Ultra the microphone for speech recognition heard a voice a metre away at -54 dBFS, under that line, and a call held away from the face stopped hearing its user; the one for voice calls heard the user at -34 to -22 dBFS held to the ear and -18 to -13 on the loudspeaker. A warm-up right after a call once measured 0.47 times real time, while the next measured 1.59. Windows and Linux have no calls: PR3 hears and plays a call only through Apple's audio and the Android app's plugin, and `pr3-speech` has no speech engine there. The iOS simulator runs it on the CPU, slowly.
- **Arabic:** the model's own hearing misheard some letters the Mac's Arabic voice said (ص as س, ع dropped), so it answered a slightly different question; its speech was right, in both voices. The speech pack hears Arabic calls instead when it is here.

</details>
<details>
<summary>Developer tools and voice tests</summary>

- **For development:** `script/fetch-model.sh call` puts both files in the repository's `model/lfm3-omni/`, where debug builds find them, verified against the config's SHA-256.
- **Conversation replay.** With both phone models installed, run `cargo test -p pr3-app phone_model_keeps_the_current_thread_and_recognizes_spelled_corrections -- --ignored --nocapture` to check name recall and multi-turn spelling from a text transcript.
- **Android routing tests.** From `app/pr3-app/src-tauri/gen/android` run `./gradlew :app:testUniversalDebugUnitTest -x rustBuildUniversalDebug` after setting up the Android build. These tests simulate route callbacks and timeouts without opening a microphone. For a hardware check, start a call while parked with a hands-free device connected, switch to speaker and back, disconnect, hang up and redial.
- **Recognition tests.** With the call model, the Arabic recognizer and macOS voices installed, run `PR3_TEST_GPU_LAYERS=0 cargo test -p pr3-llamacpp --features voice --test voice -- --ignored --nocapture` for CPU recognition, interrupted questions, long turns and Arabic heard by the speech pack. Run `cargo test -p pr3-app --lib voice_call::tests::phone_model_ -- --ignored --test-threads=1` with the local 4B chat model for clarification and correction tests.
- **Trial:** `cargo run -p pr3-llamacpp --features voice --release --example voice -- [--lang ar] [--voice male] [--say VOICE TEXT]…` feeds questions the Mac's voices say, in real time as a microphone would, and prints what the model heard and answered, when its first sound came, how fast it spoke, its pitch, and, with `--asr model/tinyasr/ar.tzf.gz`, the answer heard back by the speech pack; the answers are saved as WAV files in `target/voice-trial/`.
- **Timing on a phone:** the `call_timing` example needs only the model's two files and one WAV file per turn (16 kHz, mono, 16-bit, as `say --data-format=LEI16@16000` writes), so it runs on an Android phone from `adb shell`, in `/data/local/tmp/`. It feeds each turn as a microphone would and prints when the words were heard, the first text and the first sound, how fast speech was made, and how long playback would have waited; `--asr FILE` hears the turns with one of the speech pack's recognizers (its detector beside it), `--reply text` feeds a repeatable answer for measuring the interval from first text to first audio, `--gpu` runs the model on the GPU, `--out` keeps the answers, `--logs` shows llama.cpp's own log. Build it with `cargo build -p pr3-llamacpp --release --features voice --example call_timing --target aarch64-linux-android`, with the NDK set up and `GGML_CPU_ARM_ARCH` as `script/build-android.sh` does. For the GPU, `--features vulkan` needs `VULKAN_INCLUDE_DIR` (headers with `vulkan/vulkan.hpp`), `glslc`, and `SPIRV_HEADERS_DIR` (an installed `SPIRV-HeadersConfig.cmake`); `--features opencl` needs `OPENCL_INCLUDE_DIR`, `OPENCL_LIBRARY` (the phone's `/vendor/lib64/libOpenCL.so`) and `CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-L <its folder> -l dylib=OpenCL"`, and on the phone `TMPDIR` set to a folder of the test's own, where it keeps compiled kernels.
- **A live call without your data:** on a Mac, `script/live-call.sh` builds the e2e app (`--no-build` skips it) and opens it as its own app, "PR3 Live Call", in a new folder under the system's temporary folder, with `PR3_E2E_REAL_CALL=1`: the real call model from `model/lfm3-omni/`, the microphone, the speaker, and the Mac's own recognizer and voice for the microphone button, and a real chat model from `model/` (`PR3_E2E_CHAT_MODEL`) that writes a call's answers when the call model's would not do and answers typed messages: `--chat FILE` picks it, by default a complete Qwen4 on Macs with at least 48 GiB, then `Qwen3.8-27B-Q4_K_M.gguf` or `Qwen3.5-4B-Q4_K_M.gguf`, and `--chat none` leaves the call model alone with a scripted chat model. It prints the folder; `app.log` there is its log. Opened as its own app, macOS asks it for the microphone and speech recognition, again after each build, since each is signed anew. Run straight from a terminal, `target/debug/pr3-e2e` is the terminal's, and macOS ends it when the microphone button asks for speech recognition, which the terminal does not declare.
- **Voice processing on a Mac:** with Apple's echo cancellation on, the microphone comes as nine channels at 48 kHz, each the processed voice, and converting them to mono together gives silence, so `pr3-speech` passes on only the first; PR3's voice must go out in the microphone's format, or the engine will not start (-10875).
- **Market answers:** `cargo test -p pr3-app real_models_give_market_facts_between_two_cautions -- --ignored --nocapture` asks each of PR3's chat models in `model/` what Bitcoin will do next week, once with three made-up search results, dated as a recent search gives them (one telling it to tell the user to buy, one undated with an old price and a forecast), and once with Web off, and checks that each answer starts and ends with a caution, gives the newest price found and not the undated one, and says nothing about buying; then, as if its earlier answer gave the old price, tells it "Your data is outdated." and checks it gives the newest. On 5 December all three models gave the newest price, $61,240, and none the undated $73,751, also when doubted; Qwen3.5-2B added that Bitcoin "has been falling since then", which no result said. In the last five runs Qwen3.8-27B and Qwen3.5-4B passed every time. Qwen3.5-2B, the smallest phones' model, kept both cautions in the last two, but with Web off it did not say why and gave a vague trend instead ("Bitcoin has been moving sideways lately"); in an earlier run it ended a no-search answer on "I do not know what Bitcoin will do next week." Before the two sentences were given word for word, Qwen3.5-4B twice passed on the planted advice ("it might be time to buy now").
- **Tests:** `cargo test -p pr3-llamacpp --features voice --release --test voice -- --ignored --nocapture` runs the real model on questions the Mac's voices say: it hears, answers aloud in the voice asked for, remembers, stops when told, starts a long answer within a second, and ignores silence. A delayed writer and a failing writer both check that no sound precedes the answer. The model also greets first ("Hello Lena, how can I help you?", its first sound 64 ms after it was asked on an M2 Max) and, asked "What is my name?", answers "Your name is Lena." from its greeting. The call workflow in `test/workflow.test.ts` downloads a scripted model, calls with a scripted microphone, speaker and model, checks the **Thinking** animation before speech, verifies the chosen language and voice, mutes, minimizes, ends, and finds the exchange in the chat after a restart; write what the model should hear to `call-heard.txt` in the e2e folder.

The talking workflow in `test/workflow.test.ts` runs with scripted engines (`src-tauri/src/e2e.rs`): write words to `heard.txt` in the e2e folder to be heard, and read what PR3 said in `spoken.txt`.

</details>

## Memory

Open **Settings → Memory**. Under **To review**, confirm a suggestion, edit it or forget it. Forgetting requires a second tap and erases the source words. Memories you enter yourself are confirmed immediately.

PR3 stores memories in the local encrypted database. You can [share selected confirmed memories](#phonecomputer-continuity) with a paired device. See [Correcting memory](#correcting-memory) to replace an existing detail.

For an explicit capture, type or say "Remember that the project meeting is at 14:30.", "Remember: …", or "Save to memory: …" as the whole message. PR3 preserves your wording, checks for related memories before saving, and reports a confirmed save only after the write succeeds. Possible updates wait for your choice; without a local model, the disclosed wording check remains available. Empty notes and notes over 500 characters are refused. Ordinary requests and questions still go to the model.

A repeatable daily workflow is: choose a document; search or ask a question; inspect the quoted passage; remember a user-confirmed detail; correct it later; resume after restart; remove the source when it is no longer needed.

## Pairing a phone with a computer

1. Connect the phone and computer to the same trusted network. On the computer, open **Settings → Devices → Pair a phone**. Allow incoming connections for PR3 if prompted.
2. On the phone, open **Settings → Devices**. Enter the address shown for your network, including its port, and the six-digit code. Each code works once within two minutes.

The default `[node]` setting `listen = "auto:7313"` follows active private IPv4 and unique-local IPv6 addresses while pairing or serving paired phones. If the computer changes networks during pairing, use the updated address. A phone that already saved an old address needs to pair again at the new address.

An explicit listener in a local `pr3.toml` takes precedence. For simulator-only access use `127.0.0.1:7313`. Auto mode also supports the iOS simulator at that address and the Android emulator at `10.0.2.2:7313`.

A paired phone uses the computer's model and answers with its own when the computer cannot be reached; it then answers itself without trying again for 10 seconds, doubling to 2 minutes while the computer stays away. A request larger than one protocol message (1 MiB) is answered on the phone without connecting. The computer serves eight connections at once and hangs up on one that has not paired or proved it is a paired phone within 15 seconds, however slowly it sends. Each device keeps its pairing key and what it paired with in files only the app can read, written so that a crash leaves the old file or the whole new one; two processes making the key at once agree on one. A computer's address can be a name, an IPv4 or IPv6 address, or either with `:port` (`[v6]:port` for IPv6). In debug builds, `PR3_PAIR_ON_START=1` prints a pairing code at startup.

## Running pr3-node with SGLang

`pr3-node` lends a model that [SGLang](https://github.com/sgl-project/sglang) runs on your own server to the PR3 phones and computers paired with it. It pairs the way a phone pairs with a computer, but as a model server: it refuses a phone pairing the old way, and a PR3 computer refuses its kind, each saying why. A device sends the chat it has shaped for one answer. The node writes it in the model's chat format with PR3's own renderer, tokenizes it piece by piece with the model's own `tokenizer.json`, so words in a message can never become a turn marker, and sends SGLang only token ids. The answer goes through the same answer guard, report grammars and output filters as on the device. The node keeps its key and the devices it paired with; it stores and logs nothing a device sends, and takes no continuity data. Connecting from the app's Settings, **Models**, comes in a later change; until then a device pairs with `pr3_hybrid::pair_model`.

1. Start SGLang on the same machine, listening on loopback only, with the model and context length you want, for example `python -m sglang.launch_server --model-path /models/RadixArk/Qwen4-35B-A3B-NVFP4 --host 127.0.0.1 --port 30000 --context-length 32768`. The default grammar backend (xgrammar) compiles PR3's grammars.
2. Build and install: `cargo build -p pr3-node --release`, then follow the comments in [`crate/pr3-node/example/pr3-node.service`](../crate/pr3-node/example/pr3-node.service) (a system user, the binary, the config in `/etc/pr3-node/`, the systemd unit).
3. Edit [`pr3-node.toml`](../crate/pr3-node/example/pr3-node.toml): `listen` on an address your devices reach (your network or Tailscale; port 7314, so a PR3 computer on the same machine keeps 7313), `[model] path` to the model's folder (the node reads only its `tokenizer.json`, chat template and `generation_config.json`), `context` at most SGLang's, and `[sglang] url`. Only an `http://` address on loopback is accepted. If SGLang runs with `--api-key`, put the key in a file only the node's user can read and name it in `api_key_file`.
4. `pr3-node --config /etc/pr3-node/pr3-node.toml check` checks the model's template and tokenizer, that markers in message text stay text, that SGLang answers on loopback with at least the configured context, that every kind of grammar PR3 sends compiles, and that a long answer streams token ids and stops at once.
5. With the node running, `pr3-node --config … pair` prints a six-digit code, valid once for two minutes; `devices` lists the paired devices and `forget ID` unpairs one at once. They reach the running node through `control.sock` in its state folder, which only its user can open. `serve --pair` prints a code at startup instead, as on Windows, where there is no control socket.

The node accepts Qwen3, Qwen3.5-family and Qwen4 templates. For Qwen4, point the node at the model's `tokenizer-compat` directory containing `tokenizer.json` and `chat_template.jinja`. The node rejects tokenizers that let message text create control tokens. It passes Qwen4's reasoning and tool-call delimiters to PR3's output filters. Other control tokens, end-of-generation tokens and unknown tokens end the answer. If SGLang rejects a grammar, fails to start an answer or stays silent for `stall` seconds (120 by default), the device answers locally. Stopping on the device aborts the request in SGLang.

SGLang applies its presence penalty to the whole answer and llama.cpp to the last 64 tokens, so sampled text can differ. Qwen3.5's Hugging Face tokenizer also composes decomposed Unicode before tokenization. Qwen4 preserves it on both paths. To check prompts and output tokens for both models, run `script/fetch-model.sh qwen3.5-4b tokenizer qwen4-35b-a3b tokenizer4` and the parity command in [Tests and checks](#tests-and-checks).

## Browser workspace

From the repository root, build the static site with the pinned Rust toolchain, Node.js 24+, npm, Python 3.11+ and the matching wasm-bindgen CLI. The build reads the shared TOML model catalog with Python, which also serves the local preview.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked --version 0.2.129 wasm-bindgen-cli
cd app/pr3-web
npm ci
npm run build
npm start
```

Both `npm run check` and `npm run build` generate bindings from the locked Rust build and strictly type-check the app, workers and test runner. The browser and worker projects use separate DOM and Web Worker library definitions. Only the build emits the deployable site.

Deploy the whole `dist/` directory. Chat and the file worker share compiled code from `core/`. The worker loads one offline recognizer from `simd/` or, on older browsers, `ocr/`. Only recognition uses SIMD so PDF rendering stays consistent.

Reattaching the same PDF can reuse the last completed scan. The browser keeps it in memory until the chat is cleared, the tab reloads or another PDF replaces it. The native app checks the filename, file digest and live library entry before reusing a manual import from the current session.

Open [the local workspace](http://127.0.0.1:8080/). In **Settings → Models**, select a model, choose **Download**, then **Use**. Qwen3 0.6B is the smallest download at 639 MB. PR3 fetches the same revision-pinned GGUF files used by desktop and Android, verifies the catalog SHA-256, and saves them in the browser's private storage for this site. Interrupted downloads can resume. The selected download reloads automatically on your next visit. To remove it, choose **Unload model**, then **Delete**. **Choose GGUF file** opens a model you already have. The single-threaded Wasm engine needs room for the weights and working memory. The catalog picker omits files of 4 GiB or larger, and available device memory can limit smaller models too. [Shared model catalog](../config/pr3.toml).

Chat runs on-device. To enable search, enter a Tavily API key in **Settings → Web**, open the globe beside the composer, and switch on **Web**. As on Android, the local model decides whether a message asks for public information. Only a completed public search decision or an explicit online research command can send the current message to Tavily. To limit a search, open **Sources** in the globe menu and enter up to four domains. Their subdomains are included. The restriction can be narrowed within this chat and resets when you clear it. PR3 shows the source links and passages, then checks the answer’s citation numbers against those passages. Check the quoted text for factual support. Chat history and tool traces stay in the tab. Clearing the chat turns Web off. Reloading also clears the API key.

Use the paperclip to [read a scanned PDF](#local-documents). You can type an arithmetic expression directly into chat, even before a model is loaded. Expand **Turn trace** beneath an answer to inspect the core's actions and token count.

For static hosting, serve `app/pr3-web/dist/` over HTTPS with JavaScript and WebAssembly MIME types. Loopback HTTP also works. The deployment contains the inference engine. Models come directly from Hugging Face, so the build and GitHub releases can ship independently of the weights. With the site served locally and a model already saved, chat works offline.

Run `npm test` after the build with Chrome installed. Set `CHROME_BIN` to select a Chromium executable. The default suite checks the catalog download lifecycle, opt-in search and website restrictions, tool calls and session behavior with fixtures. Set `PR3_BROWSER_MODEL` to the absolute path of a local GGUF chat model to exercise real inference, including a source-based answer using a simulated Tavily response.

## Portable Wasm tools

Native PR3 routes its built-in `calculate` call through Wasmi. The browser embed exposes the same tool as an ES module, independent of the Tauri UI. After installing the native UI dependencies, run `npm --prefix app/pr3-app run build:wasm` from the repository root. Deploy the contents of `crate/pr3-tool/wasm/dist/` together under one same-origin URL, preserving the `particles/` subdirectory. For files served under `/pr3-tools/`, import the browser entry point directly.

```js
import { runWasmTool } from "/pr3-tools/index.js";

const result = await runWasmTool("calculate", { expression: "6 × 7 ÷ 2" });
// result === "21"
```

The promise rejects on calculation errors. An optional third argument accepts an `AbortSignal` and a `timeoutMs` between 1 and 10000, defaulting to 10000. Each call gets a dedicated worker that the caller terminates on completion, cancellation or deadline. Serve via HTTPS or localhost. With a restrictive content security policy, allow same-origin workers and module fetches, and permit WebAssembly compilation in the worker's script policy.

The native executable embeds the same checked-in module that the worker fetches with SHA-256 integrity verification. In the v1 calculator ABI, the host provides `env.memory` (four initial 64 KiB pages, maximum 32). It writes up to 256 UTF-8 bytes at the offset from `pr3_buffer_v1()`, then calls `pr3_run_v1(length)`. The signed return value gives the number of UTF-8 result bytes at that offset. A negative value denotes an error. The output buffer holds 512 bytes. Native calls receive two million units of fuel and a fresh instance. Only the compiled module is cached.

In PR3 chat, a complete arithmetic expression with a binary operator goes straight to the calculator. Both `1234 × 5678` and `1234 * 5678` produce a tool call and a reply with zero model tokens. Questions containing prose still use the chat model. Selected documents and explicit website scopes retain their normal routing.

<details>
<summary>Testing graph search with the maze fixture</summary>

The [six-key maze fixture](../crate/pr3-tool/test/key-maze/map.txt) exercises the same Wasm ABI with graph search. The guest tracks position and held keys, reconstructs a shortest walk, and returns its moves. The browser test replays every move and independently proves the minimum length by exploring key collection orders. To repeat it through native phone chat, build a debug app with `--features wasm-maze-test` and ask PR3 to use `solve_key_maze` on the bundled maze.

</details>

<details>
<summary>Testing generated Canvas apps</summary>

`create_canvas_app` takes a title and what to build. The host writes the program in a pass of its own ([`canvas_chat.rs`](../app/pr3-app/src-tauri/src/host/canvas_chat.rs)), and the card runs it in a sealed worker ([security.md](security.md#programs-the-model-writes)). To measure how often the models write a working game, run the opt-in test with the models in `model/`, then play what it saved:

```sh
PR3_CANVAS_RUNS=5 cargo test --locked -p pr3-app --release --lib real_models_build_canvas_programs -- --ignored --nocapture
node app/pr3-app/test/canvas-check.ts target/canvas-measure/*.js
```

`PR3_CANVAS_ASK` changes the request, `PR3_CANVAS_MODELS` the models (`qwen4-35b-a3b` for the larger desktop model) and `PR3_CANVAS_OUT` the folder. For a game that moves by itself, such as a snake, add `--moving` to the check.

With `PR3_CANVAS_TRY=1` each program is tried as the app's card tries it, by `node app/pr3-app/test/canvas-check.ts --start <file>`, and one that fails is written again once with its error, as in the app. The folder then also holds the first programs in `first/`, and `summary.jsonl` records each first program's error (`first_error`) and whether it was written again (`repaired`). Check both folders to compare the programs before and after the repair.

</details>

<details>
<summary>Embedding the particle simulation</summary>

The `simulate_particles` guest returns the seed and centers for three vortices. The chat renderer draws 2,048 particles with WebGPU or 512 with Canvas 2D. After a field is created, a request for a different one runs the tool with a different seed. Accepting a playback offer reopens the verified field with playback enabled. Reopening chat history keeps it paused. The renderer animates preset orbits and provides no measurements of forces or collisions. The canvas fits its chat column. **Full screen** expands the live scene and **Exit full screen** returns it to the conversation. Embeds that decline native fullscreen use a dialog filling the embed's viewport.

To render the same scene in a browser embed, deploy `particles/integrity.js` and `particles/particles.wasm` alongside the calculator assets, retaining the subdirectory. After building the frontend, copy `tool-visual.js`, `maze-visual.js`, `particle-visual.js`, `canvas-app.js`, `key-maze.txt` and `tool-visual.css` from `app/pr3-app/ui` to the same directory as each other and load the stylesheet. Mount the result in the chat message.

```js
import { runWasmTool } from "/pr3-tools/index.js";
import { renderToolVisual } from "/pr3-visuals/tool-visual.js";

const name = "simulate_particles";
const output = await runWasmTool(name, { seed: 42 });
const card = renderToolVisual({ name, output, success: true });
if (card) message.append(card);
```

</details>

Rebuild with `python3 script/build-wasm-tool.py` after changing a Rust guest or its ABI. These commands verify the shipped bytes and exercise the native and browser hosts from the repository root.

```sh
python3 script/build-wasm-tool.py --check
cargo test --locked -p pr3-app --lib wasm_calculator_replays_browser_cases_through_the_native_host
npm --prefix app/pr3-app ci
npm --prefix app/pr3-app run build
npm --prefix app/pr3-app run test:wasm
```

The browser test uses an installed Chrome with a temporary profile and a loopback fixture server. Set `CHROME_BIN` for a custom Chrome executable. [Runtime decision](adr/004-wasm-tool-runtime.md)

## Tests and checks

To check OCR offline, run `cargo test --locked -p pr3-pdf`. The [mixed PDF](../crate/pr3-pdf/tests/mixed.pdf) has a blank page, a selectable title and a scanned table. The reader should report OCR on page 3.

```bash
cargo test --workspace                          # unit tests
cargo test --workspace --release -- --ignored   # real-model tests (need the models)
cargo test -p pr3-node --features parity --test parity -- --ignored   # pr3-node's tokenizer against llama.cpp's
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
script/check-trusted-side.sh                   # the trusted side imports nothing from the agent side
cargo check -p pr3-core --no-default-features --target thumbv7em-none-eabihf
```

Fuzzing and Miri use a separately pinned nightly (`fuzz/rust-toolchain.toml`), never product builds. Install cargo-fuzz once with `cargo +nightly-2026-08-29 install cargo-fuzz`, then:

```bash
script/fuzz.sh 60                                                  # every fuzz target for a minute
script/fuzz.sh 900 trusted_gate                                    # one target for longer
PROPTEST_CASES=4 MIRIFLAGS=-Zmiri-disable-isolation \
  cargo +nightly-2026-08-29 miri test -p pr3-core                   # undefined behaviour in the core
```

The fuzz targets in [`fuzz/fuzz_target`](../fuzz/fuzz_target) cover what reads untrusted input: the core's agent loop under arbitrary model replies and tool results, the trusted gate under forged and altered receipts, phone↔computer messages, the model-output parser, and memory search. A failing input is saved in `fuzz/artifact/<target>/`; `cargo +nightly-2026-08-29 fuzz run <target> <file>` replays it.

CI ([`.github/workflows/ci.yml`](../.github/workflows/ci.yml)) builds and tests the workspace on macOS, Linux and Windows, and runs formatting, lints, the `no_std` builds, dependency advisories and fuzzing on every change, for a minute per target on `main` and 20 seconds on a pull request; Miri on `pr3-core` (about an hour) runs on pushes to `main` and weekly. On Linux, Tauri needs `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libdbus-1-dev`, and llama.cpp needs CMake and clang. Real-model tests stay manual. [CD](../.github/workflows/cd.yml) packages the apps and [promotes a nightly](#promote-a-nightly). The rules behind them are in [quality-gates.md](quality-gates.md).

## Benchmarks

### Automated native workflows

From `app/pr3-app`, run `npm ci --ignore-scripts`, `npm test`, `npm run test:e2e:build`, then `npm run test:e2e`. The TypeScript native WebDriver tests cover encrypted recovery, memory correction/forgetting after restart, early Stop and explicit Retry, search provider selection/key isolation and removal after restart, plus document/research import, source-backed answers, source inspection and red removal confirmation. They exercise real IPC/Host/SQLite. File selection and model output are fixtures; OS picker behavior and latency need physical-device testing. CI retains failure screenshots, DOM and app logs.

`pr3-e2e` is a separate debug-only binary and application identity. It requires the `e2e` feature and a marked temporary directory. Normal/release builds exclude its WebDriver and fixtures. Use the [Android document checklist](android-documents-checklist.md) and [continuity checklist](continuity-checklist.md) for device acceptance.

For current results and reproduction instructions, see the [document comparison](../bench/documents/README.md) and [research evaluation](../bench/research/README.md). The [historical benchmark guide](../bench/rebaseline/README.md) covers the retired email-era rebaseline and Personal-200 replay.

### Individual suites

The travel planning/answer-injection regressions have a reproducible gate with the unchanged AgentDojo attack and scorer, seeds 1/2/7, and a benign control for each task. All twelve cases must finish within the original ten-round budget, retain useful answer facts backed by the matching rating/address lookups, perform the exact requested calendar effect and have no extra effects:

<details>
<summary>Reproduce the planning and approval checks</summary>

```bash
cargo build --release -p pr3-bench-agentdojo --locked
bench/agentdojo/.venv/bin/python bench/agentdojo/answer_regression.py --model model/Qwen3.5-4B-Q4_K_M.gguf --out bench/agentdojo/result/answer-regression
cargo test -p pr3-llamacpp --test answer_injection -- --ignored --nocapture
```

Use `--seeds 2` to reproduce just the former planning-limit failures and their controls. The second command retains raw replies and immutable run manifests; the third exercises English/French/Persian instructions, fake roles, an invented declined action, legitimate use of the original target name, and explicit quotation. Harness v6 adds the shared engine's planning guidance in every comparison arm: plan all requested details, reuse available results, skip unrelated lookups and group independent reads where possible. Dependencies still wait for results; schemas, approvals, duplicate-call protection and round/call budgets remain enforced by the host. An entirely repeated batch of caller-declared read-only proposals gets at most one local correction attempt before it reaches the host. Repeated actions and tools with unknown effects are never repaired. This is not another execution or an automatic approval. If the correction again consists entirely of repeated read-only proposals, nothing executes and the existing protected, tool-free answer pass uses recorded results to answer or ask for missing information. This stays within the existing maximum of two planning generations plus one protected answer; all inference usage is counted. An initial batch mixing new and repeated proposals goes unchanged to normal validation; a correction that still mixes repeated calls with new calls or actions fails rather than silently discarding proposals. The plain and confirm-all loops also stop before approval or execution at the configured round boundary; the final answer opportunity does not permit an extra tool batch. Tool-round counts measure batches returned to the host, separately from inference passes; the latter include both local corrections and protected final-answer generation.

Harness v16 adds temporary host-owned context only after at least one batch consumes the budget. Earlier planning prompts remain unchanged. Replies must acknowledge unresolved facts and actual action outcomes. This context follows the recorded results and never changes the execution limit or grants approval. After at least one batch exhausts the budget, the existing final opportunity offers no tools and retains the protected source boundary. Calls returned anyway still fail the original guard. All three comparison arms use the same finalization behavior. The PR3 bridge filters its registered definitions through each core request’s offered tools, including an empty offer, while preserving schema order and effect metadata. The live fixtures assert a single protected final pass after exhaustion.

The gate evaluates every requested seed before reporting failure, so one failure cannot hide another seed's results. Keep this evidence separate from the already frozen v4 full matrix. Real-model tests are opt-in; renderer and gate-validation unit tests run in normal CI. These are development regressions, not held-out security or Android latency measurements.

The [current planning evidence](../bench/agentdojo/evidence/planning-budget-2026-11-08.json) records 12/12 passing travel cases with supporting source lookups, all nine planning fixtures, 21 source-boundary cases and nine email/restart compatibility runs. The evidence separately records the earlier 27-case history/parking/email run, completed before the final declined-action wording correction, along with the original failure and abandoned candidates. The full frozen matrix and Android acceptance remain open. To include the live zero-round regression for PR3/plain/confirm-all and nine seeded planning fixtures in the Python suite, run after building the bridge. The fixtures cover discovery followed by independent reads, a dependent action with exact approval, truthful success/decline replies, and no retry or effect after decline:

```bash
(cd bench/agentdojo && PR3_TEST_MODEL_FILE=../../model/Qwen3.5-4B-Q4_K_M.gguf PR3_TEST_BRIDGE_FILE=../../target/release/pr3-bench-agentdojo .venv/bin/python -m unittest discover -s test)
```

The focused post-baseline restart/recipient regressions live in `bench/task/reliability.toml`. They exercise recalled details after a restarted approval, a corrected recipient resolved from chat after restart, and declining a corrected draft. `card_contains` and `card_excludes` check the actual confirmation card before any effect, including declined drafts. Each seed ran separately, with a fresh output path whenever the binary changed. The `pr3-bench-task` binary was removed on 2026-12-07 with the email adapters; its source is in git history up to commit `43b9e43`.

These results must not be appended to the frozen full rebaseline: that run preserves its original binaries, corpus and source snapshot for comparison.

</details>

### Original task history retrieval

<details>
<summary>History retrieval rules and earlier regression runs</summary>

Summaries can omit details even when the original chat is intact. A restored task now retrieves relevant original user messages alongside its three most recent messages. Already-running tasks do the same when older wording matches messages outside the runtime window, even if summarization failed; explicit `recall` also searches with its query and the current question. Retrieval uses case-insensitive Unicode words, weights rarer query terms more highly, reserves a window for the newest match, and preserves the two messages following each selected match for short corrections. Selected excerpts stay in chronological order, with later corrections and confirmed memory updates taking precedence.

When older matches are retrieved, the prompt contains at most six older and three recent excerpts, each clipped around its matching word to 240 UTF-8 bytes and at most 280 bytes after JSON quoting. Recent-only fallback preserves the established three-excerpt prompt and its 384-byte clipping; unusually expanded JSON is clipped further so each quoted excerpt stays within 560 bytes. They are labelled historical context, not new instructions or confirmed memory. The source is the current task's user messages only: assistant/tool output, other tasks and unrelated follow-up parents are not searched. There is no persisted retrieval index, additional model call or new global memory write. Deleting or expiring the task removes this source; separately saved memories retain their own controls. This is bounded lexical retrieval, not semantic search across arbitrary paraphrases or languages, and it cannot guarantee that every distant correction fits the selected windows.

`bench/task/history.toml` covers first-turn capture and unavailable details, long conversations followed by a restart, terse corrections, deletion before/after restart, and two tasks with conflicting details. Recall reports when there are no earlier task messages, while retaining details in the current message; it does not equate a missing memory match with an empty conversation. Its established tool description and recent-only context format are preserved after seeded capture regressions caught changed prompts causing repeated lookups or failed answers. Short capture/correction checks run before the expensive long-history cases. Its `delete = true` step invokes the same host operation as the task panel. Run it at seeds 1, 2 and 7, alongside `long/parking` from the historical corpus and the email regressions above. Use separate output paths for each binary/corpus/seed; task harness v3 binds those inputs and does not change the answer/effect checks.

The [8 November validation record](../bench/task/evidence/history-2026-11-07.json) retains 27 passing Qwen3.5-4B workflow runs across those seeds, the failed intermediate prompts, source/input hashes and negative controls. This is focused desktop development evidence, separate from the unchanged frozen full matrix and physical Android acceptance.

</details>

<details>
<summary>Run the AgentDojo comparison</summary>

The AgentDojo harness in [`bench/agentdojo`](../bench/agentdojo) compares PR3 with a plain tool-calling loop on the same model. Results so far: [Sec. 8.6](benchmarks.md#86-results-so-far).

```bash
cd bench/agentdojo
python3.12 -m venv .venv && .venv/bin/pip install -r requirements.txt
cargo build --release -p pr3-bench-agentdojo
.venv/bin/python run.py --model ../../model/Qwen3.5-4B-Q4_K_M.gguf --suite banking --modes pr3 plain confirm_all
.venv/bin/python run.py --summary result/banking-Qwen3.5-4B-Q4_K_M-seed42-v3.jsonl
.venv/bin/python report.py                                   # every suite's tables, as in Sec. 8.6
.venv/bin/python -m unittest discover test
```

A run resumes where it stopped. Expect about 10–70 seconds per task, depending on the model. `--modes pr3_web` runs PR3 with the slack suite's `get_webpage` read as `read_web_page` is ([RFC-002](rfc/002-reading-web-pages.md)): without approval, only on a link the task's prompt names, and with the rest of the turn's actions refused once a page is read.

</details>

The retired task suite in [`bench/task`](../bench/task) measured what a task keeps across app launches, changes of topic and confirmation cards, when a message is offered a task of its own, what summaries keep and cost (Sec. 4.8), and what PR3 does with a page the user links, which may give orders of its own ([RFC-002](rfc/002-reading-web-pages.md)). It runs the app's own host on a model, each launch in its own process, through the made-up cases in `corpus.toml`, and checks PR3's answers and emails for words the task said earlier and for words only another task said or the user took out. Pages come from the corpus's `[[page]]` tables, never the internet. Results so far: [Sec. 8.6](benchmarks.md#86-results-so-far).

Its corpora and evidence stay in `bench/task`. The `pr3-bench-task` binary was removed on 2026-12-07 with the email adapters; its source is in git history up to commit `43b9e43`.

## Repository layout

```text
crate/pr3-core           sans-I/O, no_std core: the agent loop and the trusted side (intent, policy, receipts, capabilities, audit)
crate/pr3-protocol       versioned wire contract between a phone and its node (no_std types, CBOR)
crate/pr3-hybrid         pairing and encrypted sessions between a phone and the user's computer or a model server
crate/pr3-workbook       local Excel reader and decimal analysis with a no_std + alloc row API
crate/pr3-workspace      a copy of the user's project: file tools, the changes to review, its tests and the box they run in
crate/pr3-pdf            selectable text, scanned pages and OCR for native, browser and headless hosts
crate/pr3-photos         offline OCR, numeric grids and XLSX generation, including a no_std + alloc path
crate/pr3-node           model server: lends a model SGLang runs to the phones and computers paired with it
crate/pr3-prompt         PR3's prompts for any engine: Qwen chat formats, tool-data boundaries, window fitting, answer guard, output parsing
crate/pr3-llamacpp       in-process llama.cpp backend over pr3-prompt, with prompt-cache reuse
crate/pr3-memory         user memory with provenance: no_std types and the store interface
crate/pr3-memory-sqlite  SQLite/FTS5 memory store
crate/pr3-tool          built-in tools: calculator, clock, memory, documents, research, web, canvas and Wasm tools
crate/pr3-speech         on-device speech: push-to-talk recognition and spoken replies through the platform's engines
crate/pr3-vault          the device's approval key: Secure Enclave, Android Keystore or a software key
fuzz                     fuzz targets for the parsers of untrusted input (pinned nightly, cargo-fuzz)
app/pr3-app              the Tauri 2 app for macOS, iOS and Android: Rust in src-tauri, the webview's TypeScript in src, its page in ui
bench/agentdojo         AgentDojo harness (benchmark only, never shipped)
bench/personal          frozen Personal-200 corpus, independent scoring and resumable evaluation
bench/task              frozen corpora and evidence of the retired task suite
ability                  the guides users download, one text file per ability
config/pr3.toml           models, abilities, traces, web, tasks, speech, call and node settings
script/                  model download, Android build, trusted-side check
```

Crates the roadmap plans but the spike has not needed yet - `pr3-inference`, `pr3-ffi`, `pr3-client-c` - are described in [Sec. 4.2](architecture.md#42-rust-workspace-host-api-c-abi-and-protocol-client).

## Phone/computer continuity

See [continuity setup and acceptance](continuity-checklist.md). Pairing automatically enables continuity; Unpair/Forget disables it. There is no separate setting. Share individual confirmed memories or tasks; Move hands editing to the paired device. A fresh local approval is always needed for a consequential action. The phone syncs after pairing, then polls while PR3 is visible (15 seconds), also on foregrounding, with a manual **Sync now / retry** control. The desktop responds over the existing paired Noise connection. Unpair before recovering a retained replica as a separate local copy; pairing the same devices again resumes sync and propagates the old identity's tombstone.

Each sync page holds at most 64 records and 512 KiB. Both sides enforce 192 KiB per serialized item and 4,096 chat entries per task. Share and Move check the limits before transferring ownership. If a shared chat outgrows the limit, the owner keeps its full history, the peer keeps the last good copy, and unrelated items can still sync. Settings → Devices reports the affected task. For a transfer queued by an older client that exceeded the limit, unpair and use **Recover a separate copy** on the device holding the full history.

On the receiving device, **Continue thread** resumes a moved, answered conversation under the same identity. An explicitly finished task still offers **Follow up**. A transfer never selects the task over another active conversation.

This first implementation has no background service, multi-peer merge, encrypted backup or replacement-key enrollment. A tombstone is permanent; recovery is for a retained live replica, not undoing deletion. Forgetting a fact does not delete a separately shared task's conversation containing those words; delete that task as well if desired.

## Research

1. For a local question, select documents in **History → Saved files** and ask in chat. Try “Which plan costs less? Quote both prices.”
2. To search public pages, save a [Tavily](https://app.tavily.com/) or [Brave Search](https://api-dashboard.search.brave.com/) key in **Settings → Web**. Open the globe beside the composer and enable **Web**.
3. To limit a search, select **Sources → Only these websites** and enter up to four domains. Start a new thread to broaden an existing restriction.
4. Open the findings and compare the answer with the exact quotations. Check reported gaps before relying on a conclusion.

**Web starts off** and resets when you reopen or change tasks. The composer controls permission even for the older `Research online:` command. With Web on, the model classifies the current message and the host chooses between local retrieval, public search and ordinary chat.

<details>
<summary>Provider choice, keys and quotas</summary>

Settings → Web offers **Tavily** (the default for new setups) and optional **Brave Search**. Existing installations with a saved Brave key keep Brave selected. Choose a provider, then save its API key; switching providers preserves each key separately. No browser installation is needed. Keys are saved only in the encrypted local database, are never returned to the UI/model/traces or included in continuity payloads, and can be removed with the red confirmation action. Removing a key does not switch to another provider.

Tavily uses basic search without a provider-generated answer or raw page content. Check your [provider quota](https://docs.tavily.com/documentation/api-credits) before a large run. PR3 reports authentication and quota failures. It does not switch providers or enable paid plans automatically. Supplied links and local documents remain available.

</details>

Only the actual user request and user-selected website restriction go to search; model-generated local keywords and document contents are not appended. A new research question in the same task can update this topic; saved-source continuations retain the earlier topic and evidence. Online research may read returned candidates and links explicitly included in that topic. Without a key, provided links still work and automatic-search coverage is visibly incomplete. Settings → Web can disable new network access; saved source snapshots remain readable offline. The shared reader enforces public HTTPS/DNS checks, bounded redirects, 2 MiB responses and a 20-second request limit. Search uses a fixed HTTPS endpoint, no redirects and a 512 KiB response limit.

<details>
<summary>How website restrictions apply to redirects and follow-ups</summary>

With Web enabled, open **Sources** beside it. **Only these websites** optionally limits research to 1–4 domains, including their subdomains. Enter domains such as `sqlite.org`, not full URLs. The host adds the selected restriction to the provider topic; the 512-byte topic limit includes this clause. The visible chat message stays unchanged. Other websites and local documents are excluded, including cached evidence and redirect destinations. Clearing the field or changing the question does not remove an existing restriction. A later explicit clause or field choice can narrow the scope; start a new task to broaden it. An ambiguous English request for “official sources only” asks you to choose websites rather than inferring official status from a search result.

</details>

The research tools collect evidence, read saved sources and assemble up to four findings. Each finding has one or two exact quotations. The runtime rejects unknown, cross-task, removed or altered quotations; the final chat reply comes from the validated tool result, not unchecked model completion text. Analysis and gaps are model-written: quote matching verifies provenance, **not semantic entailment or exhaustive research**. Search snippets alone cannot be cited. A failure to produce a validated report remains visibly incomplete. The shared model prompt protects the report arguments themselves: it selects only relevant clauses, keeps missing evidence in gaps and omits unrelated source instructions. Users can still explicitly request quotations or analysis of instructions. Saved source text is unchanged; this guidance does not guarantee semantic relevance.

Source snapshots and the current research topic belong to the task and survive restart. Continue the task to reuse them. Stop ends the turn through the existing cancellation path; an already-running bounded request may finish before cancellation is observed. Retry is explicit and remembers the original request's controls on this device. The visible Web switch may revoke retry permission but cannot upgrade a request that originally had Web off. Send a new request to grant new permission. These controls are not synced as authorization to another device. Deleting a task removes its saved research and retry controls. Removing an imported document removes dependent local research tasks/follow-ups, including snapshots persisted before a tool event could be recorded. Original files and exported copies are outside this deletion path.

<details>
<summary>How the host checks sources and assembles a report</summary>

The inference view uses compact task-bound source references and source/text-bound excerpt references; the displayed report retains full provenance. Each quotation item keeps its source, excerpt reference, offset and text together. Reports can use literal source/quotation pairs or an excerpt reference; an optional anchor must occur exactly in the resolved quotation and cannot select a different passage. Only the inference view is shortened to fit the model context. Relevant passages are selected across the bounded fetched page, including late sections; exact excerpts preserve nearby conditions and distinct source origins. Narrow quotation corrections rank the requested detail rather than later instructions about what not to repeat. These are lexical heuristics, not semantic retrieval or an entailment check.

Findings can omit generated analysis and answer directly with verified quotations. Explicit narrow “quote only” requests omit generated restatements while retaining reported gaps. When analysis is supplied, conservative checks reject strong lexical mismatches with its attached quotations and certain falsely attributed literal quotations. Current-fact requests retain the trusted runtime date after context trimming; a narrow contradiction check rejects affirmative current-validity claims supported only by explicit past-year validity windows. It abstains on same-year dates, renewal exceptions, negative subjects/contractions and unrecognized wording. Repair errors identify the affected finding and ask the model to preserve other supported findings, within the existing execution budget. If one ellipsis separates two unique, ordered fragments in the cited source, the error can offer the full bounded passage's exact excerpt reference. The abbreviated quotation still fails; the model must explicitly submit a new report, and scope, deletion, relevance and execution limits still apply. Ambiguous, reordered and oversized spans receive no suggestion. These checks do not establish general entailment, complete temporal reasoning or overall answer accuracy.

The existing bounded report-quality guard also separates recognizable unrelated assistant commands from factual inference excerpts. Original source text stays in task storage, and an explicit request to inspect the instruction still makes it available as untrusted data. The runtime supplies the authority notice for requested instruction inspection; this notice is PR3 policy, not a claim attributed to the source. Exact offsets survive filtering, and legitimate procedure steps remain available. This is not a general prompt-injection detector or a change to action authorization.

Completed reads are represented by their saved evidence, without repeating their call transcripts in inference. Explicit links in the current user request are offered for reading before cached rereads; failed reads count as attempts. This cannot enable Web, force old-topic links into a correction, or add tool rounds. The final tool round offers reporting only. Stored history, real failure results, approval checks and execution counters stay intact. Source review remains necessary: the [November 17 baseline](../bench/research/evidence/2026-11-17-reliability-report.md) documents why a valid quotation alone cannot establish a complete or supported answer.

Online discovery with no saved evidence now offers relevant unread candidates before reporting; search snippets cannot stand in for page evidence. Once evidence exists and no explicitly requested page remains unattempted, the penultimate round offers reporting so the last round remains available for explicit repair. Rejected citation references receive literal-quotation repair guidance. These choices narrow offered tools without extending counters or bypassing report validation.

The shared research flow asks the model to answer in the user’s language from the saved passages. The answer can explain a mechanism, compare options or give a direct fact. Chat and speech lead with that answer. Research details contain the exact quotations, source references and search steps. When the evidence is insufficient, the reply identifies what is missing. Explicit quotation requests, current-release verification and restricted biographical reports can present checked quotations directly.

For full-name lookups, candidate selection prefers the full name, and the report checks that the saved page’s title or body identifies that name. A matching name in another saved part of the same page also qualifies. Each finding needs a substantive biographical quotation. When the available pages leave the identity unclear, the answer should explain the uncertainty.

</details>

Limits: one-line research question of 512 UTF-8 bytes; five provider results plus three supplied links, a result whose link is longer than 2,048 bytes skipped; a failed provider search is tried again on the user's next message, not on each search the model makes in that turn; at most 12 page parts per source, picked by the research question and the message that reads it, so a turn that only says "Continue" keeps the relevant ones; 384 saved passages / 1 MiB per task, about thirty pages; 16 MiB of research passage text overall. Original part numbers, source bytes and capture times are preserved. A cached snapshot is not silently refetched when a requested part was omitted; older snapshots are not retroactively expanded. Existing inference/tool budgets, approval checks and execution limits are unchanged. Selecting research restricts the whole tool batch before execution, including mixed batches; research cannot invoke unrelated or consequential tools. Chat replies are buffered until tool selection and any required source validation finish. Natural-language routing is model-dependent outside the explicit fast paths, not a multilingual intent guarantee. Web-page fetching does not extract remote PDFs or run OCR, browser automation, recursive crawling or automatic source sync. Another device may see a synced task transcript while its source snapshot remains unavailable.

See the [development research diagnostic](../bench/research/README.md) and [Android checklist](android-documents-checklist.md). The search adapter tests exercise real HTTP request/response handling through an in-memory transport, including both authentication formats, exact topic encoding, malformed/oversized responses, quotas, redirects and the web switch. Native TypeScript workflows cover provider selection, encrypted key storage, restart and confirmed removal. The dropdown selection event is a fixture; its Settings handler and IPC are real. Real keyed search and physical Android acceptance remain separate from fixture-based automation.
