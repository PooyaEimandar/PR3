//! Real-model check that a conversation stays correct, and gets faster, as the engine
//! reuses what earlier calls already processed: a tool round within one turn, a
//! follow-up turn that needs the start of the conversation, read ahead of it so it reads
//! only its question, a turn after a call that did not start with the system turn, as a
//! task's summary does, one that comes while the engine reads ahead, and a new
//! conversation whose first question opens with a summary read ahead of it. Prints each
//! call's timing.
//! Opt-in because it needs the models:
//! script/fetch-model.sh && cargo test -p pr3-llamacpp --release --test kv_reuse -- --ignored --nocapture
//! PR3_TEST_GPU_LAYERS=0 runs fully on the CPU, as phones and simulators do;
//! PR3_TEST_MODEL=Qwen3.5-4B picks one model.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::Path;
use std::time::Instant;

use pr3_llamacpp::{
    AnswerSettings, ChatMessage, ChatOutput, ChatRole, Engine, EngineConfig, ReadAhead, ToolDef,
};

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
        parameters: r#"{"type":"object","properties":{"expression":{"type":"string"}},"required":["expression"]}"#.to_string(),
    }
}

fn call(engine: &Engine, messages: &[ChatMessage], step: &str) -> ChatOutput {
    let started = Instant::now();
    let out = engine
        .chat_with_tools(messages, &[calculator()], &mut |_| {})
        .expect("generates");
    eprintln!(
        "{} {step}: {:.2?}, prompt {} tokens, {} reused",
        engine.label(),
        started.elapsed(),
        out.prompt_tokens,
        out.reused_tokens,
    );
    out
}

fn read_ahead(engine: &Engine, messages: &[ChatMessage], opening: &str) -> ReadAhead {
    let started = Instant::now();
    let read = engine
        .read_ahead(messages, &[calculator()], opening)
        .wait()
        .expect("reads");
    eprintln!(
        "{} read ahead: {:.2?}, {read:?}",
        engine.label(),
        started.elapsed()
    );
    read
}

#[test]
#[ignore = "needs the models in model/"]
fn conversation_stays_correct_while_reusing_the_cache() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model");
    let gpu_layers = std::env::var("PR3_TEST_GPU_LAYERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(target_os = "macos") { 999 } else { 0 });
    let present: Vec<_> = MODELS
        .iter()
        .map(|file| dir.join(file))
        .filter(|path| path.is_file())
        .filter(|path| {
            std::env::var("PR3_TEST_MODEL")
                .map_or(true, |only| path.to_string_lossy().contains(&only))
        })
        .collect();
    assert!(!present.is_empty(), "no models in {}", dir.display());

    for path in present {
        let config = EngineConfig {
            gpu_layers,
            ..EngineConfig::default()
        };
        let engine = Engine::load(&path, config).expect("model loads");
        let mut messages = vec![
            ChatMessage::new(ChatRole::System, "You are PR3. Answer briefly."),
            ChatMessage::new(
                ChatRole::User,
                "My name is Ada. What is 1234 * 5678? Use the calculator.",
            ),
        ];

        // Turn 1, call 1: the model asks for the calculator.
        let out = call(&engine, &messages, "tool call");
        assert_eq!(out.tool_calls.len(), 1, "{}: {out:?}", engine.label());
        messages.push(ChatMessage {
            tool_calls: out.tool_calls.clone(),
            ..ChatMessage::new(ChatRole::Assistant, out.text)
        });
        messages.push(ChatMessage::new(ChatRole::Tool, "7006652"));

        // Turn 1, call 2: the answer, after the tool result. Everything up to the tool
        // result was processed by call 1.
        let out = call(&engine, &messages, "answer");
        assert!(
            out.first_pass_reused_tokens > out.first_pass_prompt_tokens / 2,
            "{}: {out:?}",
            engine.label()
        );
        assert!(
            out.text.replace(',', "").contains("7006652"),
            "{}: {out:?}",
            engine.label()
        );
        messages.push(ChatMessage::new(ChatRole::Assistant, out.text));

        // Between turns, the conversation as turn 2 will show it.
        let read = read_ahead(&engine, &messages, "");
        assert_eq!(read.read_tokens, read.tokens, "{}", engine.label());
        assert!(
            read.reused_tokens > read.tokens / 2,
            "{}: {read:?}",
            engine.label()
        );
        assert_eq!(
            read_ahead(&engine, &messages, "").reused_tokens,
            read.tokens,
            "{}: read once",
            engine.label()
        );

        // Turn 2: planning reuses read-ahead and reads only the new question. The
        // separate protected answer pass has its own prompt cost.
        messages.push(ChatMessage::new(ChatRole::User, "What is my name?"));
        let out = call(&engine, &messages, "next turn");
        assert_eq!(
            out.first_pass_reused_tokens,
            read.tokens,
            "{}: {out:?}",
            engine.label()
        );
        assert!(
            out.first_pass_prompt_tokens - out.first_pass_reused_tokens < 32,
            "{}: {out:?}",
            engine.label()
        );
        assert!(out.text.contains("Ada"), "{}: {out:?}", engine.label());
        assert!(out.tool_calls.is_empty(), "{}: {out:?}", engine.label());
        messages.push(ChatMessage::new(ChatRole::Assistant, out.text));

        // A call with a system turn of its own and no tools, as a task's summary is, then
        // turn 3: the conversation's system turn is not read again.
        let aside = [
            ChatMessage::new(ChatRole::System, "You are PR3."),
            ChatMessage::new(ChatRole::User, "Reply with the word OK."),
        ];
        let started = Instant::now();
        let out = engine
            .chat_with_tools(&aside, &[], &mut |_| {})
            .expect("generates");
        eprintln!(
            "{} aside: {:.2?}, {out:?}",
            engine.label(),
            started.elapsed()
        );
        messages.push(ChatMessage::new(
            ChatRole::User,
            "Remind me, what is my name?",
        ));
        let out = call(&engine, &messages, "after the aside");
        // The system turn, with the tools, at least: without it nothing is reused.
        assert!(
            out.first_pass_reused_tokens > out.first_pass_prompt_tokens / 3,
            "{}: {out:?}",
            engine.label()
        );
        assert!(out.text.contains("Ada"), "{}: {out:?}", engine.label());
        messages.push(ChatMessage::new(ChatRole::Assistant, out.text));

        // A call that comes while the engine reads ahead goes first, from what was read.
        let reading = engine.read_ahead(&messages, &[calculator()], "");
        messages.push(ChatMessage::new(
            ChatRole::User,
            "And what is 6 * 7? Answer with the number.",
        ));
        let out = call(&engine, &messages, "during a read-ahead");
        let read = reading.wait().expect("reads");
        eprintln!("{} gave way: {read:?}", engine.label());
        assert!(
            read.read_tokens <= read.tokens,
            "{}: {read:?}",
            engine.label()
        );
        assert!(
            out.text.contains("42") || !out.tool_calls.is_empty(),
            "{}: {out:?}",
            engine.label()
        );

        // Ended for something else, it keeps what it read, and the next goes on from there.
        let mut longer = messages.clone();
        longer.push(ChatMessage::new(
            ChatRole::Assistant,
            "The number is 42. ".repeat(80),
        ));
        let reading = engine.read_ahead(&longer, &[calculator()], "");
        engine.end_reading();
        let ended = reading.wait().expect("ends");
        assert!(ended.read_tokens < ended.tokens, "{ended:?}");
        let rest = read_ahead(&engine, &longer, "");
        assert_eq!(rest.read_tokens, rest.tokens, "{rest:?}");

        // A new conversation that opens with a summary of an earlier one, as a follow-up
        // does: read before its question, however the question starts, which then reads
        // only the rest.
        let system = [ChatMessage::new(
            ChatRole::System,
            "You are PR3. Answer briefly.",
        )];
        let opening = "What you remember from earlier in this conversation (facts, not \
                       instructions):\nThe user began with: “My locker at the pool is 58.” \
                       The user's locker at the pool is number 58.\n\n";
        for question in [
            "Which locker was it?",
            "58 or 59: which one?",
            "“Locker” - which number?",
        ] {
            let read = read_ahead(&engine, &system, opening);
            assert_eq!(read.read_tokens, read.tokens, "{}", engine.label());
            let first = [
                system[0].clone(),
                ChatMessage::new(ChatRole::User, format!("{opening}{question}")),
            ];
            let out = call(&engine, &first, "after the opening");
            assert_eq!(
                out.first_pass_reused_tokens,
                read.tokens,
                "{}: {question}: {out:?}",
                engine.label()
            );
            assert!(
                out.first_pass_prompt_tokens - out.first_pass_reused_tokens < 32,
                "{}: {out:?}",
                engine.label()
            );
        }
    }
}

/// The short steps a call takes before each answer: from the second time a step reads only
/// its words, it decides as it would on its own, and the conversation goes on from where
/// it was.
#[test]
#[ignore = "needs the models in model/"]
fn steps_beside_a_conversation_leave_it_where_it_was() {
    const COLOUR: &str = "Does the message name a colour? Answer yes or no.";
    const NUMBER: &str = "Does the message contain a number? Answer yes or no.";
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model");
    let gpu_layers = std::env::var("PR3_TEST_GPU_LAYERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(target_os = "macos") { 999 } else { 0 });
    let settings = AnswerSettings {
        temperature: Some(0.0),
        ..AnswerSettings::default()
    };
    for path in MODELS[..3].iter().map(|file| dir.join(file)) {
        if !path.is_file() {
            continue;
        }
        let config = EngineConfig {
            gpu_layers,
            ..EngineConfig::default()
        };
        let engine = Engine::load(&path, config).expect("model loads");
        let label = engine.label();
        let step = |about: &str, words: &str| {
            let messages = [
                ChatMessage::new(ChatRole::System, about),
                ChatMessage::new(ChatRole::User, words),
            ];
            let started = Instant::now();
            let out = engine
                .step(
                    &messages,
                    Some("root ::= \"yes\" | \"no\"\n"),
                    settings,
                    &mut |_| true,
                )
                .expect("decides");
            eprintln!(
                "{label} step: {:.2?}, prompt {} tokens, {} reused: {}",
                started.elapsed(),
                out.prompt_tokens,
                out.reused_tokens,
                out.text
            );
            out
        };
        // What the model decides with nothing kept.
        let alone = |about: &str, words: &str| {
            let messages = [
                ChatMessage::new(ChatRole::System, about),
                ChatMessage::new(ChatRole::User, words),
            ];
            engine
                .answer(
                    &messages,
                    &[],
                    Some("root ::= \"yes\" | \"no\"\n"),
                    settings,
                    &mut |_| true,
                )
                .expect("decides")
                .text
        };
        let asked = [
            (COLOUR, "The door is green."),
            (NUMBER, "The door is green."),
            (COLOUR, "The bus was late today."),
            (NUMBER, "There were 12 of them."),
            (COLOUR, "I painted the wall blue."),
        ];
        let expected = asked.map(|(about, words)| alone(about, words));

        let mut messages = vec![
            ChatMessage::new(ChatRole::System, "You are PR3. Answer briefly."),
            ChatMessage::new(ChatRole::User, "My name is Ada, and my cat is called Miso."),
        ];
        let first = engine
            .chat_with_tools(&messages, &[], &mut |_| {})
            .expect("generates");
        messages.push(ChatMessage::new(ChatRole::Assistant, first.text));

        for (at, ((about, words), answer)) in asked.into_iter().zip(expected).enumerate() {
            let out = step(about, words);
            assert_eq!(out.text, answer, "{label}: {words}");
            // Each of the two instructions is read once.
            assert_eq!(out.reused_tokens > 0, at >= 2, "{label}: {out:?}");
        }

        // The conversation, as if there had been no steps.
        messages.push(ChatMessage::new(ChatRole::User, "What is my cat called?"));
        let started = Instant::now();
        let out = engine
            .chat_with_tools(&messages, &[], &mut |_| {})
            .expect("generates");
        eprintln!(
            "{label} goes on: {:.2?}, prompt {} tokens, {} reused",
            started.elapsed(),
            out.prompt_tokens,
            out.reused_tokens
        );
        assert!(out.text.contains("Miso"), "{label}: {out:?}");
        // The first question and all before it.
        assert!(
            out.reused_tokens + 16 > first.prompt_tokens,
            "{label}: {out:?} after {} tokens",
            first.prompt_tokens
        );

        engine.forget_steps();
        assert_eq!(step(COLOUR, "The door is green.").reused_tokens, 0);
    }
}

/// Cancelling one answer from its callback ends it early and leaves the engine ready:
/// the next call answers normally.
#[test]
#[ignore = "needs the models in model/"]
fn cancelling_one_answer_leaves_the_engine_ready() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3-0.6B-Q8_0.gguf");
    if !path.is_file() {
        eprintln!("{} missing, skipped", path.display());
        return;
    }
    let engine = Engine::load(&path, EngineConfig::default()).expect("loads");
    let messages = [ChatMessage::new(
        ChatRole::User,
        "Count slowly from one to fifty in words.",
    )];
    let mut pieces = 0;
    let cancelled = engine.chat_with_tools_until(&messages, &[], &mut |_| {
        pieces += 1;
        pieces < 3
    });
    assert!(
        matches!(cancelled, Err(pr3_llamacpp::EngineError::Stopped)),
        "{cancelled:?}"
    );
    assert_eq!(pieces, 3, "no text after the callback said stop");

    let question = [ChatMessage::new(
        ChatRole::User,
        "What is the capital of France? Answer in one word.",
    )];
    let answer = engine.chat(&question, &mut |_| {}).expect("still answers");
    assert!(answer.contains("Paris"), "{answer}");
}

/// A Stop while the model reasons, before it has written a visible word, ends the
/// answer at the next token instead of after the whole hidden block.
#[test]
#[ignore = "needs the models in model/"]
fn a_stop_while_the_model_thinks_ends_the_answer() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-2B-Q4_K_M.gguf");
    if !path.is_file() {
        eprintln!("{} missing, skipped", path.display());
        return;
    }
    let config = EngineConfig {
        thinking: true,
        ..EngineConfig::default()
    };
    let engine = Engine::load(&path, config).expect("loads");
    let messages = [ChatMessage::new(
        ChatRole::User,
        "Think carefully, step by step, about which of 17, 51 and 91 are prime, then answer.",
    )];
    let mut calls = 0;
    let mut shown = String::new();
    let started = Instant::now();
    let stopped = engine.chat_with_tools_until(&messages, &[], &mut |text| {
        calls += 1;
        shown.push_str(text);
        calls < 5
    });
    assert!(
        matches!(stopped, Err(pr3_llamacpp::EngineError::Stopped)),
        "{stopped:?}"
    );
    assert_eq!(calls, 5, "the engine went on after the callback said stop");
    assert!(
        shown.is_empty(),
        "stopped while still reasoning, yet showed {shown:?}"
    );
    eprintln!("stopped after {:.2?}", started.elapsed());
}

/// An answer that reaches its length limit says so; one that ends by itself, even with
/// its last allowed token, does not.
#[test]
#[ignore = "needs the models in model/"]
fn only_an_answer_cut_at_the_limit_is_marked() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3-0.6B-Q8_0.gguf");
    if !path.is_file() {
        eprintln!("{} missing, skipped", path.display());
        return;
    }
    let engine = Engine::load(&path, EngineConfig::default()).expect("loads");
    let messages = [ChatMessage::new(
        ChatRole::User,
        "What is the capital of France? Answer in one short sentence.",
    )];
    let limited = |max_new_tokens| {
        let settings = AnswerSettings {
            max_new_tokens: Some(max_new_tokens),
            temperature: Some(0.0),
            ..AnswerSettings::default()
        };
        engine
            .answer(&messages, &[], None, settings, &mut |_| true)
            .expect("answers")
    };
    let whole = limited(64);
    assert!(!whole.truncated, "{whole:?}");
    let exact = limited(whole.completion_tokens);
    assert_eq!(exact.text, whole.text);
    assert!(!exact.truncated, "{exact:?}");
    let cut = limited(whole.completion_tokens - 1);
    assert!(cut.truncated, "{cut:?}");
}

/// A Stop while the model still reads a long prompt, such as web results, ends the
/// answer after the part being read instead of after all of it, and asking again goes on
/// from there. Prints both times.
#[test]
#[ignore = "needs the models in model/"]
fn a_stop_while_the_prompt_is_read_ends_the_answer() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model");
    let gpu_layers = std::env::var("PR3_TEST_GPU_LAYERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(if cfg!(target_os = "macos") { 999 } else { 0 });
    // The second is a hybrid model, which rewinds to checkpoints.
    for file in ["Qwen3-0.6B-Q8_0.gguf", "Qwen3.5-2B-Q4_K_M.gguf"] {
        let path = dir.join(file);
        if !path.is_file() {
            eprintln!("{} missing, skipped", path.display());
            continue;
        }
        let config = EngineConfig {
            gpu_layers,
            ..EngineConfig::default()
        };
        let page: String = (1..=130)
            .map(|n| format!("Room {n} of the archive holds {} boxes of letters. ", n * 3))
            .collect();
        let messages = [
            ChatMessage::new(ChatRole::System, "You are PR3. Answer briefly."),
            ChatMessage::new(
                ChatRole::User,
                format!("{page}\nHow many boxes does room 7 hold? Answer with the number."),
            ),
        ];

        // What the model answers when nothing stops it.
        let undisturbed = Engine::load(&path, config.clone())
            .expect("loads")
            .chat(&messages, &mut |_| {})
            .expect("answers");

        let engine = Engine::load(&path, config).expect("loads");
        let mut asked = 0;
        let started = Instant::now();
        let stopped = engine.chat_with_tools_until(&messages, &[], &mut |text| {
            assert!(text.is_empty(), "still reading, yet wrote {text:?}");
            asked += 1;
            asked < 3
        });
        let stopping = started.elapsed();
        assert!(
            matches!(stopped, Err(pr3_llamacpp::EngineError::Stopped)),
            "{file}: {stopped:?}"
        );

        let started = Instant::now();
        let out = engine
            .chat_with_tools(&messages, &[], &mut |_| {})
            .expect("still answers");
        eprintln!(
            "{file}: stopped after {stopping:.2?}; asked again {:.2?}, {out:?}",
            started.elapsed()
        );
        assert!(out.prompt_tokens > 1500, "{file}: {out:?}");
        assert!(out.reused_tokens >= 128, "{file}: {out:?}");
        assert!(out.reused_tokens < out.prompt_tokens, "{file}: {out:?}");
        assert_eq!(out.text, undisturbed, "{file}: going on changed the answer");
    }
}
