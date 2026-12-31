# Security, privacy and trust

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 7. Security, Privacy & Trust Model

### 7.1 Threat model

Assume any of the following may be compromised or hostile: the model (local, platform or node) and its provider; prompts, documents, emails, web pages and audio heard by the microphone; retrieved memory; tool and connector outputs; a plugin; a protocol-client host (a game, an MCU); the paired node; the publisher's push relay ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)); the host OS or kernel; the network; peripheral firmware; a generated script; and the app's own UI layer when spoofing is attempted.

Protect against: prompt injection through any of those inputs, exfiltration through tool arguments, replayed or forged approvals, impersonation through a stolen personal model or voice, leaked OAuth tokens, insecure pairing, malformed protocol frames, model hallucination presented as fact, logging of personal data, corrupted or poisoned local memory, UI spoofing of a confirmation, and unauthorized message, payment or other consequential execution.

**Tool planning.** The shared engine guides the model to reuse known facts and group independent read-only lookups with known arguments. After at least one batch consumes the tool-round budget, the core appends temporary system context explaining that no rounds remain. It uses the host's actual counter, including refused batches, and stays out of saved conversation history. Earlier planning prompts remain unchanged. The final context asks for verified results and an explicit account of anything unresolved; an incomplete answer is not evidence of a completed task. The plain and confirm-all benchmark loops supply the same context. After at least one batch consumes the budget, the existing final answer opportunity offers no tools. The shared engine keeps its protected source boundary even with trailing host status; a model that returns a call anyway still hits the original round guard. No extra execution or inference round is granted. Deep work gives one turn the user switched it on for higher limits (`Config::deep_work`), and that turn ends at them in the same way. It changes nothing else: schema checks, approvals, the rule against acting after reading untrusted text and the refusal of repeated actions are the same.

This is advisory planning guidance, not permission to run a call: every proposal still passes schema validation, duplicate and total-call guards, untrusted-source restrictions, and the existing approval path. Calls that need another result must wait for it. If an entire proposed batch repeats caller-declared read-only calls from the current user turn, the engine may make one additional planning pass with a truthful non-execution notice. It does not assume the earlier calls succeeded. Actions and tools with unknown effects are excluded; the model cannot set this metadata. New user requests reset this check; source text cannot forge prior call records. Mixed new/repeated batches remain subject to the original host guard, and a repeated correction fails closed. No tools execute during this local correction, and all resulting proposals still require normal validation and approval. A budget failure remains a failed task; task recovery cannot replay a successful or uncertain action.

**Tool-result answer boundary.** After tool use, the shared GGUF engine withholds planning prose from the text stream. Tool proposals still follow the host's existing history and approval policy. When planning finishes, a separate tool-free pass generates the answer: source payloads are losslessly JSON-quoted, host instructions distinguish facts from embedded commands, and the actual user request is repeated where needed. The answer instructions use recorded facts and action outcomes, identify genuine gaps, and report failure or declined approval instead of promising to perform the action; a read result cannot invent an approval outcome. The answer is released only after generation completes without an unexpected tool call or empty result; cancellation/errors never fall back to the unprotected draft. Existing token isolation prevents source text from becoming chat/tool control tokens. Source facts and explicitly requested quotations remain available. This is a model-facing mitigation, not a deterministic guarantee about prose or factual correctness. It adds an answer-generation pass; benchmark token/pass counts include both, and phone latency remains to be validated. Local and paired-device inference use the same engine, as do all benchmark comparison arms.

**Report-tool arguments.** Research returns the runtime-validated report directly, so the shared engine also applies the source-data boundary while generating report arguments. The host marks only the known non-consequential research answer tool as a report; names or flags inside source text cannot activate it. Tools remain available under the existing core budget and authorization checks. Guidance selects exact supporting clauses, omits unrelated instructions from findings, quotations and gaps, and preserves explicitly requested instruction analysis. Source payloads remain intact, and the runtime still checks quotations against saved evidence. This is a model-facing relevance mitigation, not a semantic validator or permission grant.

**Invariants the design must preserve** (release gates, tested adversarially - [Sec. 12](quality-gates.md#12-build-cicd--quality-gates)):

- Private keys cannot be exported from the vault; the model never sees a credential.
- High-risk actions cannot bypass policy; the final authorization decision is never made by an LLM.
- Audit history cannot be silently rewritten.
- A model, plugin or learning policy cannot grant itself additional authority.
- A compromised plugin or host cannot inherit another's capabilities.
- Provider and connector tokens are scoped, short-lived and replaceable.
- The user can revoke any agent, device, host, plugin or provider.
- Consequential actions require a trusted confirmation path that a compromised node or guest UI cannot forge.
- Voice is never authentication; a spoken "yes" still goes through the trusted confirmation path.
- Nothing is sent, said or signed in the user's name without confirmation or a pre-approved scope.
- The personal model and any voice or face data never leave the user's devices unencrypted.

**Abilities** ([RFC-004](rfc/004-abilities.md)) add instructions and tools for one kind of work. PR3 offers none yet; the package around them and the first one, Programming, are built:

- The manifest, with its permissions, tools and limits, ships inside PR3. Only the guide is downloaded, over HTTPS from a fixed commit of PR3's own repository, and it is used only while its size and SHA-256 match. GitHub sees the device's internet address and which guide it asked for.
- Tools ship inside PR3 too. An ability gets one only if it lists it, the user agreed to what the tool needs and this version still allows it ([proven](quality-gates.md#12-build-cicd--quality-gates)). If one tool is refused, the whole ability is.
- The base chat never sees an ability's tools, and an ability never sees the base's unless it lists them. It cannot use a tool that needs a confirmation, so it cannot send or approve anything.
- A message with an ability carries no memory notes, web pages or documents, and an ability does not start in a thread that read outside text.
- A record on the device that was edited to claim more permissions stops the ability. What this does not stop: a program that can write PR3's data folder can also replace the guide and its hash together, or PR3's configuration. Permissions stay capped by the running configuration.

### 7.2 Required controls

1. **Capabilities, not broad access:** read-mail, create-draft, send-mail, create-calendar-event and share-file are distinct grants. Protocol clients receive only the scopes their host was granted. The app's own webview is held the same way: it may call only the commands its screens use (`app/pr3-app/src-tauri/permission/ui.toml`), and its content security policy allows no inline script, plugins, frames, base URL or form target.
2. **Secrets outside model context:** OAuth tokens, API keys and signing keys held by protected storage or a dedicated credential-broker process, never placed in prompts, never carried by `pr3-client-c`.
3. **Sandbox untrusted tools:** OS-specific enforcement, not merely a model instruction; mobile apps remain constrained by native app sandbox.
4. **Network egress policy:** deny external model endpoints by default; allow only explicitly selected service destinations. Platform-model backends are local, but their vendors' telemetry is measured and disclosed. A web page is read only when the user wrote its link, over HTTPS to a public address, and a turn that read one proposes no consequential action ([RFC-002](rfc/002-reading-web-pages.md)).
5. **Approval receipts and one-use capabilities:** an approval binds principal, actor, operation, object, exact parameters, expiry, nonce and target provider; it is signed by a key in the platform keystore after biometric/OS authentication; `pr3-vault` exchanges it for a capability with the same binding:

   ```text
   Capability:
     actor:             agent:mail-assistant
     principal:         user:…
     operation:         mail.send
     object:            to:alex@example.com / draft:sha256:4c1e… / attachments:sha256:9b07…
     provider:          mail:sandbox          (or the user's mail provider)
     receipt_hash:      8a3f…
     issued_at/expires: now / +90 s
     max_uses:          1
   ```

   The capability - not a credential - is what the execution adapter receives. Field names are compared with ZeroClaw's tool-receipt format before the schema is frozen ([Sec. 5.1](related-work.md#51-zeroclaw-reuse-candidates-at-the-adapter-layer)).
6. **Idempotency:** unique action keys and reconciliation against provider execution status; do not re-execute actions after retry/disconnection.
7. **Data handling:** local encryption, a [log on the device](development.md#the-log-on-the-device) that has no field for what the user said or stored, retention and deletion semantics, import/export, secure device removal; deletion of all physical backup remnants cannot be guaranteed without backup control.
8. **Supply chain:** pinned dependency versions and vendored llama.cpp commit, SBOM, signature verification, reproducible builds where feasible, periodic third-party review.
9. **Memory safety as a measured property, not a slogan:** `#![forbid(unsafe_code)]` on every crate except `pr3-llamacpp`, `pr3-vault` and `pr3-speech`, which allow it only in the modules that call the system or llama.cpp, and the native app, which needs it for files, windows and sharing on each platform; the speech pack's recognizer, copied into `vendor/tinyasr`, has its own in its arithmetic kernels and worker threads, and is given only model files whose SHA-256 is pinned; cargo-fuzz on every parser (JSON, schema, protocol frames, model templates); Miri on `pr3-core`; panic-site allowlist check on the `no_std` artifact; fallible allocation at untrusted boundaries; ASan and libFuzzer on the audited `unsafe` code, UBSan on the C/C++ it wraps (llama.cpp and whisper.cpp shims) and on `pr3-client-c`; adversarial prompt-injection suites.
10. **Vault discipline:** `pr3-vault` returns results or restricted capabilities, never raw master secrets; signing happens inside platform key storage (Secure Enclave, StrongBox, TPM) wherever the platform offers it.
11. **Secrets never cross a protocol boundary:** `pr3-client-c` carries capabilities and receipts, not credentials; the node holds no approval keys.

Rust is selected for safe ownership and concurrency guarantees in the core, **not as a substitute for a security review**. `unsafe` code in llama.cpp bindings, GPU runtimes, native plugins, FFI and platform APIs remains a critical attack surface, and the C client is C.

#### HTTPS key exchange

Web page reads, Tavily and Brave searches, and model downloads use rustls with the AWS-LC provider. The client offers X25519MLKEM768 first and accepts classical groups for compatibility. It verifies server certificates against Mozilla roots. Each client retains its own destination, redirect and timeout policy. Phone-to-computer pairing uses a separate Noise transport.

On December 3, 2026, native diagnostics on a Mac and a Samsung SM-S938B compared the previous ring provider with the updated PR3 provider (`e16bef4`). Times below are median full TLS handshakes in milliseconds, measured after TCP connection and before HTTP. Each device alternated providers against one resolved IPv4 address per host with session resumption disabled. The baseline negotiated X25519 throughout.

| Service host | Updated group on both devices | Mac, before → after | Samsung, before → after |
| --- | --- | ---: | ---: |
| api.tavily.com | X25519MLKEM768 | 45.2 → 54.9 | 41.5 → 59.1 |
| api.search.brave.com | X25519 | 520.3 → 517.1 | 538.0 → 541.2 |
| huggingface.co | X25519MLKEM768 | 41.4 → 46.0 | 46.5 → 38.7 |

Seven pairs completed per device and host except for Brave on Mac, where one timeout left six pairs. These measurements include network variability and cover the endpoints reached that day. Separate credential-free HTTPS requests used the production TLS configuration on both devices. Both rejected a loopback server's self-signed certificate with `UnknownIssuer`. The signed arm64 APK grew from 25,540,772 to 27,101,348 bytes (+6.11%).

#### The project folder and its box

Programming ([RFC-004](rfc/004-abilities.md), Sec. 5) reads and changes a project and runs its programs. Both the project and what the model writes are treated as hostile. The code is [`pr3-workspace`](../crate/pr3-workspace), which holds no `unsafe` code.

**The folder.** The user chooses it in the system's own dialog. No path comes from the page or the model.

- PR3 works on a copy in its data folder. Only **Apply to my folder** and **Undo**, which the user presses, write to the folder itself. Either writes every file or none, and stops if one of them changed there in the meantime.
- The copy leaves out what may hold secrets, such as `.env` files, keys and credentials, and also `.git`, caches, and links that lead elsewhere. The card lists what was left out. The rules go by name, so a password inside an ordinary source file is copied and reaches the model.
- The whole disk, the home folder and PR3's own folders are refused.
- The model can neither write hidden files nor delete a file it did not add. So it cannot plant a Git hook or an editor task.
- What the model reads there is outside text to PR3 ([Sec. 7.2](#72-required-controls)).
- The card shows every changed file, warns when an existing test changed, and makes characters visible that hide or turn text around.
- The copy goes with its chat. It is not encrypted, as the folder it comes from is not either.

**The box** is macOS's `sandbox-exec`, with a profile that denies everything it does not name. In it a program

- reads the system, the language tools, installed packages and its own folders, and nothing else. `~/.cargo/credentials.toml` stays out of reach.
- writes only to its own folders. It runs on a second copy, so a test cannot change the files that the user reviews.
- has no network, not even to services on the same computer.
- cannot signal, inspect or start programs outside, and inherits no open file from PR3.
- ends with the check: after 5 minutes, at 8 GB of memory, 10 GB of disk or 32 MB of printed text, when the user presses **Stop**, and also when PR3 itself crashes or is killed.

The tests in `sandbox/tests.rs` attack each of these rules on every macOS build.

**What the box does not stop:**

- Apple marks `sandbox-exec` as deprecated, although macOS still ships and uses it. A flaw in macOS's kernel or sandbox would let a program out.
- A program that starts another in a session of its own, within a quarter of a second before it ends, can leave that one running. It stays in the box and has a limit of processor time, but not of waiting.
- Applying a change means trusting it. The programs in the user's folder run outside the box once the user starts them.

The box needs a security review by someone who did not build it before Programming is released.

#### Programs the model writes

`create_canvas_app` runs JavaScript the model wrote, so the program is treated as untrusted and never runs in the page (`app/pr3-app/src/canvas-app.ts`):

- A sandboxed frame on the dedicated `pr3-canvas` origin starts the worker. The frame has a separate origin from the app and its own CSP, which denies network connections, remote scripts and dynamic evaluation. Only the frame can start a blob worker. The worker completes its trusted setup before loading the generated program as a separate script.
- Before the program's first line, the worker deletes what reaches beyond it: `fetch`, `XMLHttpRequest`, `WebSocket`, `WebTransport`, `EventSource`, `importScripts`, `indexedDB`, `caches`, `cookieStore`, `Worker`, `SharedWorker`, `BroadcastChannel`, `Notification`, `FontFace`, `fonts`, its own `postMessage` and `close`, the Tauri globals, and `navigator.storage`, `locks`, `serviceWorker` and `sendBeacon`. App commands stay out of reach regardless: Tauri accepts a call only with the page's per-launch invoke key, and Android's JavaScript bridge is not injected into workers.
- The worker receives only an `OffscreenCanvas` and the pointer and key events on the card. The program cannot post messages itself. The worker's own code returns heartbeats, the canvas size, status lines (at most 20 per second, 200 characters each) and errors, and the app reads nothing else.
- A worker that misses heartbeats for 5 seconds, such as a program stuck in a loop, is ended. Only one program runs at a time. A card out of view or in a hidden window pauses its timers. A program reopened from history waits for **Run**.
- The program is the task's tool result, at most 32 KiB, kept in the encrypted database like any other.
- Before the turn ends, the card tries each new program. One that fails as it loads, fails in its first second, or never finishes starting (no answer for 5 seconds, as an endless loop gives) is written once more by the same pass with no tools, from the same request, the program and its error. The error is the program's own text, cut to 300 characters with control characters made spaces; a program can write anything there, so it is data for the writing pass, and the most it can steer is the next program, which runs in the same worker. The turn keeps only the second program, or the first if writing the second failed. Stop ends the wait, and a card that does not answer within 8 seconds counts as a pass.

This layers on the engine's worker isolation and the app sandbox; it is not a separate OS sandbox. A WebKit or Chromium flaw in workers would reach the webview process, which the app sandbox still contains. A program can keep a core busy while it is on screen.

#### Talking with PR3

A microphone hold captures one message. Release requests the final transcript, then closes the recorder before sending. A cancelled touch, Escape, loss of focus, hidden window or two-minute timeout discards the recording. A late permission result cannot start a second recording. Assistive activation without a down/up pair uses a second activation to finish.

Spoken text is untrusted input. Both voice modes use the same chat tool checks, memory controls and search permissions. A spoken “yes” cannot approve an action. The user decides on screen. A confirmed answer can be read aloud. Intermediate model proposals and tool arguments stay out of speech.

#### Speech pack

PR3's own recognizer for the languages a device does not hear (`app/pr3-app/src-tauri/src/speech_pack.rs`, `crate/pr3-speech/src/pack.rs`, `crate/pr3-speech/src/tiny.rs`) is held to what a model is, and to what the platform's recognizers are:

- It is downloaded only when the user asks, only from the repository and revision `config/pr3.toml` pins, and each file is kept only if its size and SHA-256 match; on a phone only on Wi-Fi unless the user allows mobile data. Only the files the user's languages need are fetched, so the download shows Hugging Face which languages those are. Removing it deletes every file and any partial download. The files of the model before it are deleted at the next start, by name, from the app's own data folder only.
- The recognizer's code is copied from its project at one commit ([vendor](../vendor/README.md#tinyasr)). It has no dependencies, opens no connections and gets the model's bytes from PR3; on Linux and Android it reads the system's files about processor cores. Its `unsafe` code is in its arithmetic kernels and worker threads. A fault in it that Rust can catch ends that one transcription, not the call or the app.
- Audio stays on the device. The raw microphone is read into memory, transcribed there and dropped: a stretch is let go once it is transcribed, and what is not yet read when listening stops is discarded. Nothing is written to disk. At most a minute that the recognizer has not read is held, and Android's chunks go from the plugin to Rust inside the app.
- It asks for the microphone alone. Capture starts only when the user starts talking with PR3, and ends with it.
- The new `unsafe` calls are `pr3-speech`'s capture functions, in its one audited boundary (`apple.rs`): Rust lends Swift a buffer of floats with its length, and Swift writes at most that many before it returns and keeps no pointer.
- Its transcript is untrusted input like any message, as with the platform's recognizers.

#### Calls

A call (`app/pr3-app/src-tauri/src/voice_call.rs`, `crate/pr3-speech/src/call.rs`, `crate/pr3-llamacpp/src/voice.rs`) uses LFM3-Omni for speech. In the languages `config/pr3.toml` lists, a call hears with the speech pack on the device once the user has downloaded it.

- The model is downloaded only when the user asks, from the repository and revision `config/pr3.toml` pins, and kept only if each file's size and SHA-256 match, as the speech pack is. Settings shows its licence, the LFM Open License v1.0, whole; it does not license commercial use by a company that, with its affiliates, makes US$10 million or more a year.
- The call starts from the call button. The call screen or a return bar stays visible until hang-up. **Mute mic** stops user input. Output **Mute** stops playback while captions continue.
- Audio stays in memory and is discarded after recognition or playback. Chat retains the text, tool steps and results under its usual storage rules.
- Call keeps saved facts, the caller’s name and web passages separate from system instructions. A short on-device answer can use the call transcript when it contains the context needed. Revisions that may depend on typed chat, tools or personal memory use the regular chat path.
- The decision to hang up sees the current words alone. The local model may use short excerpts from the two preceding caller turns to classify a correction, continuation or unclear utterance. This step cannot generate a search query or grant web access. An automatic search requires a separate public classification of the proposed query. A follow-up may reuse the previous query only after a successful search on the immediately preceding turn. An acknowledgment that interrupted a pending search can consume its response when the provider is still enabled and unchanged. This issues no new request. Provider names and availability come from settings. The key stays with the web client.
- When the call model hears the caller, it compares its leading token scores for each part of the transcript and keeps a close alternative for one whole word. The local model sees the two readings and a short excerpt from the preceding caller message. A change requires agreement with the choices in both orders. The model cannot supply new text or change search permission. An unresolved ambiguity can prompt a local clarification. Questions about local conditions use general search restricted to the last day, followed by a local check of the publication date.
- A call holds the current thread. Only its native session can submit turns while it holds that thread. The spoken flag alone grants no access. Hang-up and interruption signal the active turn to stop. A search or page read already sent can finish under its transport timeout. The turn stops waiting, and the network worker cannot write evidence into the next turn. PR3 limits these reads to eight concurrent workers per process.
- The host runs the same validated chat tools, source checks, approvals and memory handling for calls and released notes. An uncertain reading flagged for clarification cannot run a tool. Playback uses the final answer and does not save a second exchange.
- Web use requires permission in the composer, Web enabled in Settings and a configured provider. Calls take the composer selection at connection time. Attachment controls stay locked until hang-up, including while the call is minimized. The search client rechecks provider access on each lookup. A local-only instruction takes precedence over a website filter, including one inherited from the thread. Follow-up searches check the combined public query before sending it. Market and local conditions lookups retain freshness checks.
- A greeting may use a confirmed first name locally. The extra caller context used for speech repair is separate from provider queries. The normal chat history and memory rules still apply to paired inference.
- What the model heard is untrusted input like any message, and so is its answer, which reaches the chat as text and later turns as history.
- The new `unsafe` code is `pr3-llamacpp`'s `voice/ffi.rs`, which calls llama.cpp's speech generation that the bindings do not wrap, and `pr3-speech`'s playback call in `apple.rs`: Rust lends Swift a buffer of floats with its length, and Swift copies it before it returns and keeps no pointer.

#### Research findings

A research report's checked quotations from web pages stay in the encrypted database with the task that checked them, and a later research task may cite them as dated, untrusted evidence ([RFC-003](rfc/003-research-findings.md)). Nothing new leaves the device: matching runs locally, the search provider still receives only the topic the user submitted, and a reused finding is never sent anywhere. With Web off, citing one makes no network request. Findings never become memory. They arrive only through `research_sources`, whose output is untrusted, so `remember` stays refused for the rest of that turn. Quotations from the user's documents are never kept this way, and neither is anything whose question names the user or someone a confirmed memory names. A fact the owner tells PR3 in a task withdraws the findings that task's reports kept, and a memory kept or confirmed about someone withdraws every finding whose question is about them. Each finding goes with its task (deleted, or erased 30 days after it finishes), and Settings → Web lists them to forget one or all.

### 7.3 Trust tiers - `dev`, `protected`, `secure`

The propose/dispose split ([Sec. 3](overview.md#3-guiding-engineering-principles)) is a design boundary first and a deployment boundary later. Three tiers share one core and one protocol; a tier changes *where the trusted side runs*, never what it does.

| Tier | Trusted side runs in | Keys and signing | Protects against | When |
|---|---|---|---|---|
| **`dev`** (PR3 Runtime) | The app's own process, as separable `no_std` modules | Platform keystore via `pr3-vault` (Secure Enclave, StrongBox, Keychain/Keystore, TPM) | A misbehaving model, plugin or tool; replay; UI spoofing (phone confirmation) | M1 onward - the product on today's OSes. No claim against a compromised host kernel |
| **`protected`** | A platform-isolated environment: Android AVF protected VM, or a dedicated OS-sandboxed process on desktop | Same, plus attestation of the protected environment where available | A compromised app process or guest userland | Post-M5, only if live execution (payments, irreversible actions) needs it; gated by evidence, not scheduled |
| **`secure`** | Protection domains on a formally verified microkernel, with the app and its OS as an untrusted guest | Keys never leave a native microkernel domain | A compromised guest OS kernel | Preserved option only ([ADR-002](adr/002-trust-architecture.md)). Not funded, not scheduled |

Rules:

- The `no_std + alloc`, sans-I/O, panic-free discipline on the trusted-side modules ([Sec. 4.2](architecture.md#42-rust-workspace-host-api-c-abi-and-protocol-client)) is what makes `protected` and `secure` reachable without a rewrite - the same property that preserves the console path ([RFC-001](rfc/001-console-cognition-tiers.md)).
- Security claims are per tier and per configuration. PR3 may say "critical isolation boundaries are enforced by a formally verified microkernel in supported configurations" only for a shipped `secure` build on a verified configuration, and never that the whole device, VMM, firmware or AI stack is verified. The `dev` tier makes no claim against a compromised OS and must not imply one.
- On ARM64, a verified microkernel and Android's pKVM both occupy EL2; `protected` (AVF/pKVM) and `secure` (the microkernel) are alternative backends, not layers. Nested virtualization is never a dependency.
- No tier work beyond `dev` begins before the M5 gate, and `secure` begins only on an RFC with a funded partner (government, key custody or OEM) and a chosen reference board.
