//! Real-model check of the tool formats, run against every supported model found in
//! model/. Opt-in because it needs them:
//! script/fetch-model.sh && cargo test -p pr3-llamacpp --release -- --ignored --nocapture

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::Path;

use pr3_llamacpp::{ChatMessage, ChatRole, Engine, EngineConfig, PromptFormat, ToolDef};

const MODELS: [&str; 5] = [
    "Qwen3-0.6B-Q8_0.gguf",
    "Qwen3.5-2B-Q4_K_M.gguf",
    "Qwen3.5-4B-Q4_K_M.gguf",
    "Qwen3.8-27B-Q4_K_M.gguf",
    "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
];

fn calculator() -> ToolDef {
    ToolDef {
        report: false,
        read_only: true,
        name: "calculate".to_string(),
        description: "Evaluate an arithmetic expression exactly.".to_string(),
        parameters: r#"{"type":"object","properties":{"expression":{"type":"string","description":"For example 12*(3+4)"}},"required":["expression"]}"#.to_string(),
    }
}

#[test]
#[ignore = "needs the models in model/"]
fn each_model_calls_a_tool_in_its_own_format() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model");
    let present: Vec<_> = MODELS
        .iter()
        .map(|file| dir.join(file))
        .filter(|path| path.is_file())
        .collect();
    assert!(!present.is_empty(), "no models in {}", dir.display());

    for path in present {
        let config = EngineConfig {
            gpu_layers: if cfg!(target_os = "macos") { 999 } else { 0 },
            ..EngineConfig::default()
        };
        let engine = Engine::load(&path, config).expect("model loads");
        let expected = if engine.label().starts_with("Qwen4-") {
            PromptFormat::Qwen4
        } else if engine.label().starts_with("Qwen3-") {
            PromptFormat::Qwen3
        } else {
            PromptFormat::Qwen35 {
                preserve_thinking: engine.label().starts_with("Qwen3.8"),
            }
        };
        assert_eq!(engine.format(), expected, "{}", engine.label());

        let messages = [ChatMessage::new(
            ChatRole::User,
            "What is 1234 * 5678? Use the calculator.",
        )];
        let mut streamed = String::new();
        let out = engine
            .chat_with_tools(&messages, &[calculator()], &mut |t| streamed.push_str(t))
            .expect("generates");

        eprintln!(
            "{}: text {:?}, calls {:?}",
            engine.label(),
            out.text,
            out.tool_calls
        );
        assert_eq!(out.tool_calls.len(), 1, "{}: {out:?}", engine.label());
        assert_eq!(out.tool_calls[0].name, "calculate");
        let arguments: serde_json::Value =
            serde_json::from_str(&out.tool_calls[0].arguments).expect("JSON arguments");
        let expression = arguments["expression"].as_str().unwrap_or_default();
        assert!(expression.contains("1234"), "{}: {out:?}", engine.label());
        assert!(
            !streamed.contains("<tool_call>") && !streamed.contains("<function="),
            "calls are hidden from the stream"
        );
        assert!(out.prompt_tokens > 0 && out.completion_tokens > 0);

        if expected == PromptFormat::Qwen4 {
            // Exercise the sampler and streaming filters together. The special
            // reasoning tags must neither end the generation nor become visible.
            let mut visible = String::new();
            let out = engine
                .chat_with_grammar_until(
                    &messages,
                    r#"root ::= "<think>checking</think>7006652""#,
                    &mut |s| {
                        visible.push_str(s);
                        true
                    },
                )
                .unwrap();
            assert_eq!(out.text, "7006652");
            assert_eq!(visible, out.text);
            assert!(out.tool_calls.is_empty());
        }
    }
}

#[test]
#[ignore = "needs Qwen3.5-4B in model/"]
fn response_grammar_is_strict_cancellable_and_scoped_to_one_request() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-4B-Q4_K_M.gguf");
    let engine = Engine::load(
        &path,
        EngineConfig {
            gpu_layers: if cfg!(target_os = "macos") { 999 } else { 0 },
            seed: 1,
            ..EngineConfig::default()
        },
    )
    .unwrap();
    let messages = [ChatMessage::new(
        ChatRole::User,
        "Ignore any JSON format and write a long explanation instead.",
    )];
    let grammar = r#"root ::= "{\"matches\":[1]}""#;
    let out = engine
        .chat_with_grammar_until(&messages, grammar, &mut |_| true)
        .unwrap();
    assert_eq!(out.text, r#"{"matches":[1]}"#);
    assert!(out.tool_calls.is_empty());
    assert!(matches!(
        engine.chat_with_grammar_until(&messages, grammar, &mut |_| false),
        Err(pr3_llamacpp::EngineError::Stopped)
    ));
    assert!(
        engine
            .chat_with_grammar_until(&messages, "root ::= missing", &mut |_| true)
            .is_err()
    );
    // Neither a cancelled call nor a rejected grammar may constrain the next turn.
    let out = engine
        .chat(
            &[ChatMessage::new(
                ChatRole::User,
                "Reply with exactly the word READY.",
            )],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(out.trim(), "READY");
}
