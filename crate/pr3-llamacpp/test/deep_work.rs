//! Real-model check of deep work: a window larger than the engine's own opens for it and
//! closes after it, thinking stops at its allowance and still ends in an answer, a Stop
//! ends the reading of a long prompt, and ordinary answers stay what they were. Prints
//! the times and, on a Mac, the memory each window takes beside the model.
//! Opt-in because it needs the models:
//! script/fetch-model.sh && cargo test -p pr3-llamacpp --release --test deep_work -- --ignored --nocapture
//! PR3_TEST_MODEL=Qwen4-35B-A3B picks one model; PR3_TEST_CONTEXT=65536 the window.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::Path;
use std::time::Instant;

use pr3_llamacpp::{
    ChatMessage, ChatRole, DeepWork, Engine, EngineConfig, EngineError, Progress, ToolCallText,
    ToolDef,
};

const MODELS: [&str; 5] = [
    "Qwen3-0.6B-Q8_0.gguf",
    "Qwen3.5-2B-Q4_K_M.gguf",
    "Qwen3.5-4B-Q4_K_M.gguf",
    "Qwen3.8-27B-Q4_K_M.gguf",
    "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
];

/// What this process holds, without the mapped model file.
fn memory(when: &str) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let out = std::process::Command::new("footprint")
        .args(["-p", &std::process::id().to_string()])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
        .unwrap_or_default();
    if let Some(line) = out.lines().find(|l| l.contains("Footprint:")) {
        eprintln!("  memory {when}: {}", line.trim());
    }
}

/// Three steps of one task: each reads only what is new since the step before, and none of
/// what was thought is ever shown. Without tools, as for the answer to the user, the prompt
/// has none of it.
fn a_task_goes_on_from_its_own_reasoning(engine: &Engine, deep: &DeepWork) {
    let tools = [ToolDef {
        report: false,
        read_only: true,
        name: "read_page".to_string(),
        description: "Reads one page of the book. Each page says which page to read next."
            .to_string(),
        parameters:
            r#"{"type":"object","properties":{"page":{"type":"integer"},"book":{"type":"string"}},"required":["page","book"]}"#
                .to_string(),
    }];
    let mut messages = vec![
        ChatMessage::new(ChatRole::System, "You are PR3. Answer briefly."),
        ChatMessage::new(
            ChatRole::User,
            "Follow the pages of the book \"Maps\" from page 1 until one names a town. Read \
             one page at a time.",
        ),
    ];
    let thinks = engine.format().opens_think(true);
    let mut before: Option<pr3_llamacpp::ChatOutput> = None;
    for next in [4, 9, 2] {
        let out = engine
            .answer_deep(&messages, &tools, deep, &mut |_| true, &mut |_| {})
            .expect("takes a step");
        eprintln!(
            "  step: read {} of {}, wrote {}, {:?}",
            out.prompt_tokens - out.reused_tokens,
            out.prompt_tokens,
            out.completion_tokens,
            out.tool_calls
        );
        assert!(!out.text.contains("think"), "{out:?}");
        if out.tool_calls.is_empty() {
            assert!(before.is_some(), "it never called: {out:?}");
            break;
        }
        if let Some(before) = &before {
            // All of the last prompt and what was thought after it or, without thinking,
            // all but the opening of the last answer.
            let known = if thinks {
                before.prompt_tokens + 8
            } else {
                before.prompt_tokens - 8
            };
            assert!(out.reused_tokens >= known, "{before:?} then {out:?}");
        }
        messages.push(ChatMessage {
            tool_calls: out.tool_calls.clone(),
            ..ChatMessage::new(ChatRole::Assistant, "")
        });
        let page = format!("{}Go on with page {next}.", "Rivers and hills. ".repeat(40));
        for _ in &out.tool_calls {
            messages.push(ChatMessage::new(ChatRole::Tool, page.as_str()));
        }
        before = Some(out);
    }
    // Once deep work ended nothing of it is left, so the same prompt is shorter.
    let asked = |deep: &DeepWork| {
        engine
            .answer_deep(&messages, &tools, deep, &mut |_| true, &mut |_| {})
            .expect("takes a step")
            .prompt_tokens
    };
    let with = asked(deep);
    engine.rest();
    let without = asked(deep);
    eprintln!("  the same step's prompt: {with} tokens, {without} after deep work ended");
    assert_eq!(with > without, thinks);
}

#[test]
#[ignore = "needs the models in model/"]
fn deep_work_opens_a_larger_window_and_leaves_the_engine_as_it_was() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model");
    let wanted = std::env::var("PR3_TEST_MODEL").ok();
    let n_ctx = std::env::var("PR3_TEST_CONTEXT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16_384);
    let present: Vec<_> = MODELS
        .iter()
        // The two largest only when asked for.
        .take(if wanted.is_some() { 5 } else { 3 })
        .filter(|file| wanted.as_ref().is_none_or(|w| file.starts_with(w.as_str())))
        .map(|file| dir.join(file))
        .filter(|path| path.is_file())
        .collect();
    assert!(!present.is_empty(), "no model in {}", dir.display());
    for path in present {
        let config = EngineConfig {
            gpu_layers: if cfg!(target_os = "macos") { 999 } else { 0 },
            seed: 7,
            ..EngineConfig::default()
        };
        let engine = Engine::load(&path, config).expect("loads");
        eprintln!("{}", engine.label());
        let system = ChatMessage::new(ChatRole::System, "You are PR3. Answer briefly.");
        let short = [
            system.clone(),
            ChatMessage::new(ChatRole::User, "Name the capital of France."),
        ];
        let before = engine.chat(&short, &mut |_| {}).expect("answers");
        memory("in its own window");

        // Far longer than the engine's own window.
        let page: String = (1..=500)
            .map(|n| format!("Room {n} of the archive holds {} boxes of letters. ", n * 3))
            .collect();
        let long = [
            system.clone(),
            ChatMessage::new(
                ChatRole::User,
                format!("{page}\nHow many boxes does room 407 hold?"),
            ),
        ];
        assert!(matches!(
            engine.chat(&long, &mut |_| {}),
            Err(EngineError::ContextFull { .. })
        ));
        let deep = DeepWork {
            n_ctx,
            max_new_tokens: 512,
            max_thinking: 96,
            max_step_thinking: 48,
            ..DeepWork::default()
        };

        // Stop while it reads.
        let started = Instant::now();
        let mut asked = 0;
        let stopped = engine.answer_deep(
            &long,
            &[],
            &deep,
            &mut |_| {
                asked += 1;
                asked < 4
            },
            &mut |_| {},
        );
        assert!(matches!(stopped, Err(EngineError::Stopped)), "{stopped:?}");
        eprintln!("  stopped while reading after {:.2?}", started.elapsed());

        // Asked again, it goes on from what it read, thinks within its allowance and
        // still answers.
        let started = Instant::now();
        let mut progress = Vec::new();
        let mut visible = String::new();
        let out = engine
            .answer_deep(
                &long,
                &[],
                &deep,
                &mut |text| {
                    visible.push_str(text);
                    true
                },
                &mut |p| progress.push(p),
            )
            .expect("answers");
        eprintln!("  answered in {:.2?}: {out:?}", started.elapsed());
        memory("in the larger window");
        assert!(out.prompt_tokens > 4096, "{out:?}");
        assert!(out.reused_tokens >= 512, "{out:?}");
        assert_eq!(visible.trim(), out.text);
        assert!(
            !out.text.is_empty() && !out.text.contains("think"),
            "{out:?}"
        );
        assert!(matches!(progress.first(), Some(Progress::Reading { .. })));
        assert!(matches!(progress.last(), Some(Progress::Writing { .. })));
        for step in &progress {
            match *step {
                Progress::Reading { tokens, of } => assert!(tokens <= of, "{step:?}"),
                Progress::Thinking { tokens, of } => {
                    assert!(of == 96 && tokens <= of, "{step:?}");
                }
                Progress::Writing { .. } => {}
            }
        }
        if engine.format().opens_think(true) {
            let thought = |p: &&Progress| matches!(p, Progress::Thinking { .. });
            assert!(progress.iter().filter(thought).count() > 0, "{progress:?}");
        }

        // A step after a tool result: it may call again or answer, never end in nothing.
        let tools = [ToolDef {
            report: false,
            read_only: true,
            name: "count_boxes".to_string(),
            description: "Counts the boxes in one room.".to_string(),
            parameters:
                r#"{"type":"object","properties":{"room":{"type":"integer"}},"required":["room"]}"#
                    .to_string(),
        }];
        let step = [
            system,
            ChatMessage::new(ChatRole::User, "How many boxes does room 12 hold?"),
            ChatMessage {
                tool_calls: vec![ToolCallText {
                    name: "count_boxes".to_string(),
                    arguments: r#"{"room":12}"#.to_string(),
                }],
                ..ChatMessage::new(ChatRole::Assistant, "")
            },
            ChatMessage::new(ChatRole::Tool, "36"),
        ];
        let mut most = 0;
        let out = engine
            .answer_deep(&step, &tools, &deep, &mut |_| true, &mut |p| {
                if let Progress::Thinking { of, .. } = p {
                    most = most.max(of);
                }
            })
            .expect("decides");
        eprintln!("  after a tool result: {out:?}");
        assert!(most <= 48, "a later step thinks for less: {most}");
        assert!(
            !out.tool_calls.is_empty() || out.text.contains("36"),
            "{out:?}"
        );

        a_task_goes_on_from_its_own_reasoning(&engine, &deep);

        // An ordinary question meanwhile, and after, is answered as before.
        assert_eq!(engine.chat(&short, &mut |_| {}).expect("answers"), before);
        engine.rest();
        assert_eq!(engine.chat(&short, &mut |_| {}).expect("answers"), before);
        memory("after it");
        assert!(matches!(
            engine.chat(&long, &mut |_| {}),
            Err(EngineError::ContextFull { .. })
        ));
    }
}
