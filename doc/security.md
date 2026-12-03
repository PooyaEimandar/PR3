# Security, privacy and trust

Part of the [PR3 documentation](README.md). Section numbers are stable; code comments cite them as “docs Sec. N”.

## 7. Security, Privacy & Trust Model

### 7.1 Threat model

Assume any of the following may be compromised or hostile: the model (local, platform or node) and its provider; prompts, documents, emails, web pages and audio heard by the microphone; retrieved memory; tool and connector outputs; a plugin; a protocol-client host (a game, an MCU); the paired node; the publisher's push relay ([Sec. 6.3](deployment.md#63-private-hybrid-mobile--desktop)); the host OS or kernel; the network; peripheral firmware; a generated script; and the app's own UI layer when spoofing is attempted.

Protect against: prompt injection through any of those inputs, exfiltration through tool arguments, replayed or forged approvals, impersonation through a stolen personal model or voice, leaked OAuth tokens, insecure pairing, malformed protocol frames, model hallucination presented as fact, logging of personal data, corrupted or poisoned local memory, UI spoofing of a confirmation, and unauthorized message, payment or other consequential execution.

**Tool planning.** The shared engine guides the model to reuse known facts and group independent read-only lookups with known arguments. After at least one batch consumes the tool-round budget, the core appends temporary system context explaining that no rounds remain. It uses the host's actual counter, including refused batches, and stays out of saved conversation history. Earlier planning prompts remain unchanged. The final context asks for verified results and an explicit account of anything unresolved; an incomplete answer is not evidence of a completed task. The plain and confirm-all benchmark loops supply the same context. After at least one batch consumes the budget, the existing final answer opportunity offers no tools. The shared engine keeps its protected source boundary even with trailing host status; a model that returns a call anyway still hits the original round guard. No extra execution or inference round is granted.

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

### 7.2 Required controls

1. **Capabilities, not broad access:** read-mail, create-draft, send-mail, create-calendar-event and share-file are distinct grants. Protocol clients receive only the scopes their host was granted.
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
7. **Data handling:** local encryption, redacted logs, retention and deletion semantics, import/export, secure device removal; deletion of all physical backup remnants cannot be guaranteed without backup control.
8. **Supply chain:** pinned dependency versions and vendored llama.cpp commit, SBOM, signature verification, reproducible builds where feasible, periodic third-party review.
9. **Memory safety as a measured property, not a slogan:** `#![forbid(unsafe_code)]` on every crate except `pr3-llamacpp`, `pr3-ffi` and the `sys` modules of `pr3-platform-llm`, `pr3-vault` and `pr3-speech`, enforced in CI; cargo-fuzz on every parser (JSON, schema, protocol frames, model templates); Miri on `pr3-core`; panic-site allowlist check on the `no_std` artifact; fallible allocation at untrusted boundaries; ASan and libFuzzer on the audited `unsafe` code, UBSan on the C/C++ it wraps (llama.cpp and whisper.cpp shims) and on `pr3-client-c`; adversarial prompt-injection suites.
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
