# PR3 documentation

[Download PR3](https://github.com/PooyaEimandar/PR3/releases) · [Install a build](development.md#dev-builds) · [Choose a model](development.md#models) · [Build from source](development.md#prerequisites)

## Use PR3

| I want to… | Start here |
| --- | --- |
| Talk to PR3 | [Call](development.md#calls) · [Push-to-talk](development.md#talking-with-pr3) · [Speech pack](development.md#speech-pack) |
| Work with a spreadsheet | [Convert photos](photos-to-excel.md) · [Ask questions, review and export a copy](excel-analysis.md) |
| Check an answer | [Search files and scanned PDFs](development.md#local-documents) · [Read a link](development.md#reading-web-pages) · [Search the web](development.md#research) |
| Resume a conversation | [Tasks and history](development.md#tasks) · [Review memory](development.md#memory) · [Correct a detail](development.md#correcting-memory) |
| Use my computer from my phone | [Pair devices](development.md#pairing-a-phone-with-a-computer) · [Share or move a task](development.md#phonecomputer-continuity) |
| Manage local data | [Encrypted storage](development.md#encrypted-local-storage) · [Recovery](storage-recovery.md) |

## Build and test

- **Native apps** · [Build and run](development.md#build-and-run) · [Configuration](development.md#configuration) · [Repository layout](development.md#repository-layout)
- **Other hosts** · [Browser](development.md#browser-workspace) · [Model server](development.md#running-pr3-node-with-sglang) · [Wasm tools](development.md#portable-wasm-tools) · [Embedded workbooks](excel-analysis.md#server-and-embedded-hosts)
- **Automated checks** · [Test commands](development.md#tests-and-checks) · [36 offline tasks](../bench/offline/README.md) · [CI and release gates](quality-gates.md)
- **Device checks** · [Android](android-acceptance.md) · [Documents and research](android-documents-checklist.md) · [Phone and computer](continuity-checklist.md)
- **Recorded runs** · [24 December](android-acceptance-2026-12-24.md) · [26 December](android-acceptance-2026-12-26.md) · [OpenJarvis comparison](openjarvis-parity.md)

## Section numbers

Code comments use the original section numbers. Use this map to follow a reference such as “docs Sec. 4.3”.

| Section | Guide |
| --- | --- |
| 0 | [Change log](changelog.md) |
| 1–3 | [Overview and principles](overview.md) |
| 4 | [Architecture](architecture.md) · [Inference](architecture.md#43-inference-strategy) · [Conversation continuity](architecture.md#48-tasks-and-conversation-continuity) |
| 5 | [Related work](related-work.md) |
| 6 | [Platform support](deployment.md#65-what-ships-where) |
| 7 | [Security and privacy](security.md) |
| 8 | [Benchmarks](benchmarks.md) · [Acceptance criteria](benchmarks.md#85-proposed-acceptance-gates-targets-not-measured-results) |
| 9–10 | [Applications and interoperability](applications.md) |
| 11, 14 | [Roadmap](roadmap.md) · [Open milestones](roadmap.md#milestone-register) |
| 12 | [Build and quality gates](quality-gates.md) |
| 13, 15 | [Risks and governance](risks-and-governance.md) |

<details>
<summary>Architecture decisions and proposals</summary>

| Decision records | Proposals |
| --- | --- |
| [ADR 001 · Rust core](adr/001-core-language.md) | [RFC 001 · Console support](rfc/001-console-cognition-tiers.md) |
| [ADR 002 · Trust architecture](adr/002-trust-architecture.md) | [RFC 002 · Reading web pages](rfc/002-reading-web-pages.md) |
| [ADR 003 · llama.cpp bindings](adr/003-llamacpp-binding.md) | [RFC 003 · Research findings](rfc/003-research-findings.md) |
| [ADR 004 · Wasm runtime](adr/004-wasm-tool-runtime.md) | [RFC 004 · Optional abilities](rfc/004-abilities.md) |

[How the original AI OS plan evolved](lineage.md)

</details>
