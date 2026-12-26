//! Host adapter: runs `pr3-core` inference requests on a bundled GGUF model.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use pr3_core::{GenerationInfo, InferenceRequest, ProposedToolCall};
use pr3_llamacpp::{ChatOutput, DeepWork, Engine, EngineConfig, EngineError, Progress};

use crate::host::{Backend, Generation, Phase};
use crate::shaping::{Mode, chat, shape};

mod effort;
pub(crate) use effort::can_explain;

pub struct LlamaBackend {
    engine: Engine,
    /// How deep work is answered, for a model that offers it.
    deep: Option<DeepWork>,
    #[cfg(feature = "research-audit")]
    prompt_evidence: std::sync::Mutex<Vec<serde_json::Value>>,
    /// Dropped after `engine` (fields drop in order), whose drop frees the model, so
    /// whoever handed it over learns when the model's memory is free (`freeing`).
    freed: Option<Box<dyn Send + Sync>>,
}

impl LlamaBackend {
    pub fn load(path: &Path) -> Result<Self, EngineError> {
        Self::load_seeded(path, seed())
    }

    /// Drops `guard` only once the model's memory is free, after the engine.
    pub fn freeing(mut self, guard: impl Send + Sync + 'static) -> Self {
        self.freed = Some(Box::new(guard));
        self
    }

    /// Offers deep work in a window of `n_ctx` tokens (`deep_context` in config/pr3.toml).
    pub fn with_deep_work(mut self, n_ctx: Option<u32>) -> Self {
        self.deep = n_ctx.map(|n_ctx| DeepWork {
            n_ctx,
            ..DeepWork::default()
        });
        self
    }

    /// Like `load`, but sampling from `seed`, so a benchmark run can be repeated.
    pub fn load_seeded(path: &Path, seed: u32) -> Result<Self, EngineError> {
        Self::load_configured(path, seed, false)
    }

    /// Offline-fixture diagnostics only. Ordinary app loads never enable this.
    #[cfg(feature = "research-audit")]
    pub fn load_seeded_for_research_audit(path: &Path, seed: u32) -> Result<Self, EngineError> {
        Self::load_configured(path, seed, true)
    }

    #[cfg(feature = "research-audit")]
    pub fn take_prompt_evidence(&self) -> Vec<serde_json::Value> {
        self.prompt_evidence
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default()
    }

    fn load_configured(
        path: &Path,
        seed: u32,
        capture_prompt_evidence: bool,
    ) -> Result<Self, EngineError> {
        let config = EngineConfig {
            capture_prompt_evidence,
            // Metal on Macs and iPhones. CPU on Android until a Vulkan build is measured
            // per device class (docs Sec. 4.3), and in the iOS simulator, whose Metal
            // produces wrong results for llama.cpp's kernels.
            gpu_layers: if cfg!(any(target_os = "android", target_abi = "sim")) {
                0
            } else {
                999
            },
            // A phone reads a prompt on as many cores as a call speaks on: reading is
            // the work of more cores, and a call's answer with web results to read
            // took 8 to 11 seconds on four of a Galaxy S25 Ultra's eight.
            prompt_threads: cfg!(target_os = "android").then(|| {
                let cores = std::thread::available_parallelism().map_or(4, usize::from);
                u32::try_from(crate::voice_call::phone_threads(cores)).unwrap_or(4)
            }),
            seed,
            ..EngineConfig::default()
        };
        Ok(Self {
            engine: Engine::load(path, config)?,
            deep: None,
            #[cfg(feature = "research-audit")]
            prompt_evidence: std::sync::Mutex::new(Vec::new()),
            freed: None,
        })
    }
}

impl Backend for LlamaBackend {
    fn supports_search_routing(&self) -> bool {
        true
    }

    fn workbook_reply(
        &self,
        prompt: &pr3_workbook::Prompt,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<Result<String, String>> {
        Some(prompt.complete(&self.engine, cancel))
    }

    fn generate_memory_review(
        &self,
        request: &InferenceRequest,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<Result<Generation, String>> {
        use std::sync::atomic::Ordering;
        if cancel.load(Ordering::Acquire) {
            return Some(Err(crate::task::STOPPED.into()));
        }
        let (messages, _) = chat(request);
        let output = self.engine.chat_with_grammar_until(
            &messages,
            crate::memory::semantic::GRAMMAR,
            &mut |_| !cancel.load(Ordering::Acquire),
        );
        Some(if cancel.load(Ordering::Acquire) {
            Err(crate::task::STOPPED.into())
        } else {
            output
                .map(|out| self.generation(out))
                .map_err(|e| e.to_string())
        })
    }

    fn label(&self) -> String {
        self.engine.label().to_string()
    }

    fn stop(&self) {
        self.engine.stop();
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        self.generate_until(request, &mut |text| {
            on_token(text);
            true
        })
    }

    fn generate_until(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str) -> bool,
    ) -> Result<Generation, String> {
        let mut shaped = shape(request);
        let choice = if shaped.mode == Mode::Chat && self.engine.format().opens_think(true) {
            effort::choose(&self.engine, request, on_token).map_err(|e| e.to_string())?
        } else {
            effort::Choice::default()
        };
        if choice.direct {
            // Keep the host-provided voice instructions, memory and conversation.
            // Omit the discovery schemas and their routing hints for a plain
            // explanation. A tool continuation never takes this path.
            shaped.tools.clear();
            shaped.mode = Mode::Settings(pr3_llamacpp::AnswerSettings {
                max_new_tokens: Some(crate::voice_call::MAX_TOKENS),
                ..Default::default()
            });
            shaped.messages.retain(|message| {
                message.role != pr3_llamacpp::ChatRole::System
                    || message.content.starts_with(crate::voice_call::SPOKEN_GUIDE)
            });
        }
        let out = if choice.reason {
            effort::focus(&mut shaped.messages);
            self.engine.answer_with_reasoning(
                &shaped.messages,
                &shaped.tools,
                if effort::spoken(request) {
                    effort::SPOKEN_THINKING
                } else {
                    effort::MAX_THINKING
                },
                on_token,
            )
        } else {
            self.engine.answer(
                &shaped.messages,
                &shaped.tools,
                shaped.grammar(),
                shaped.settings(),
                on_token,
            )
        }
        .map_err(|e| e.to_string())?;
        if choice.direct && !out.tool_calls.is_empty() {
            return Err("The spoken explanation unexpectedly requested an action.".into());
        }
        let mut generation = self.generation(out);
        generation.info.prompt_tokens = generation
            .info
            .prompt_tokens
            .saturating_add(choice.prompt_tokens);
        generation.info.completion_tokens = generation
            .info
            .completion_tokens
            .saturating_add(choice.completion_tokens);
        Ok(generation)
    }

    fn offers_deep_work(&self) -> bool {
        self.deep.is_some()
    }

    /// Without the complexity check: the user has said that this one may take its time.
    fn generate_deep(
        &self,
        request: &InferenceRequest,
        on_token: &mut dyn FnMut(&str),
        on_progress: &mut dyn FnMut(Phase, u32, Option<u32>),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Generation, String> {
        use std::sync::atomic::Ordering;
        let shaped = shape(request);
        let Some(deep) = self
            .deep
            .filter(|_| !matches!(shaped.mode, Mode::Grammar(_)))
        else {
            return self.generate_on_device(request, on_token, cancel);
        };
        if cancel.load(Ordering::Acquire) {
            return Err(crate::task::STOPPED.into());
        }
        let out = self.engine.answer_deep(
            &shaped.messages,
            &shaped.tools,
            &deep,
            &mut |text| {
                if !text.is_empty() && !cancel.load(Ordering::Acquire) {
                    on_token(text);
                }
                !cancel.load(Ordering::Acquire)
            },
            &mut |progress| match progress {
                Progress::Reading { tokens, of } => on_progress(Phase::Reading, tokens, Some(of)),
                Progress::Thinking { tokens, of } => {
                    on_progress(Phase::Thinking, tokens, Some(of));
                }
                Progress::Writing { tokens } => on_progress(Phase::Writing, tokens, None),
            },
        );
        if cancel.load(Ordering::Acquire) {
            return Err(crate::task::STOPPED.into());
        }
        out.map(|out| self.generation(out))
            .map_err(|e| e.to_string())
    }

    fn end_deep_work(&self) {
        self.engine.rest();
    }

    fn read_ahead(&self, request: &InferenceRequest, opening: &str) -> Box<dyn FnOnce() + Send> {
        let (messages, tools) = chat(request);
        let reading = self.engine.read_ahead(&messages, &tools, opening);
        Box::new(move || {
            let _ = reading.wait();
        })
    }
}

impl LlamaBackend {
    fn generation(&self, out: ChatOutput) -> Generation {
        #[cfg(feature = "research-audit")]
        if let Ok(mut evidence) = self.prompt_evidence.lock() {
            evidence.extend(out.prompt_evidence.iter().map(|p| {
                serde_json::json!({
                    "prompt_tokens":p.prompt_tokens,
                    "answer_reservation":p.answer_reservation,
                    "source_views":p.source_views,
                })
            }));
        }
        Generation {
            content: out.text,
            tool_calls: out
                .tool_calls
                .into_iter()
                .map(|c| ProposedToolCall {
                    name: c.name,
                    arguments: c.arguments,
                })
                .collect(),
            info: GenerationInfo {
                model: self.engine.label().to_string(),
                engine: "llama.cpp".to_string(),
                prompt_tokens: out.prompt_tokens,
                completion_tokens: out.completion_tokens,
                truncated: out.truncated,
            },
        }
    }
}

/// The repository's `model/` folder, where debug builds also look for models. Debug
/// builds and tests only, so release builds carry no path from the build machine.
#[cfg(any(debug_assertions, test))]
pub fn repo_models() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../model")
}

/// Varies answers between launches; the core stays deterministic either way.
fn seed() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use pr3_core::Action;

    use super::*;
    use crate::config::Config;
    use crate::host::{Backend, Host, TurnEvent};

    fn test_backend(path: &Path) -> LlamaBackend {
        LlamaBackend::load_seeded(path, 7).unwrap()
    }

    fn host(path: &Path) -> Host {
        Host::new(Arc::new(test_backend(path)), pr3_tool::builtin()).unwrap()
    }

    fn turn(host: &Host, text: &str) -> (String, Vec<TurnEvent>) {
        turn_watching(host, text, |_| {})
    }

    /// `turn`, with `watch` seeing each event as it comes.
    fn turn_watching(
        host: &Host,
        text: &str,
        watch: impl Fn(&TurnEvent) + Send + 'static,
    ) -> (String, Vec<TurnEvent>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let actions = tauri::async_runtime::block_on(host.send(text.to_string(), 0, move |e| {
            watch(&e);
            sink.lock().unwrap().push(e)
        }))
        .unwrap();
        let [Action::Reply { content, .. }] = actions.as_slice() else {
            panic!("expected one reply, got {actions:?}");
        };
        // As the app does next: the model reads the conversation ahead of the next turn.
        tauri::async_runtime::block_on(host.settle(|_| {})).unwrap();
        let events = events.lock().unwrap().clone();
        (content.clone(), events)
    }

    fn tool_names(events: &[TurnEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                TurnEvent::Tool { name, .. } => Some(name.as_str()),
                TurnEvent::Token { .. }
                | TurnEvent::Result { .. }
                | TurnEvent::Approval { .. }
                | TurnEvent::TaskOpened(_)
                | TurnEvent::Started { .. }
                | TurnEvent::NewTask
                | TurnEvent::Progress { .. }
                | TurnEvent::Step { .. }
                | TurnEvent::Program { .. }
                | TurnEvent::Summary { .. } => None,
            })
            .collect()
    }

    /// Runs real turns through core, host, Qwen and the built-in tools, for each model
    /// config/pr3.toml selects (desktop, mobile, small mobile) that is in model/.
    /// Opt-in because it needs them:
    /// script/fetch-model.sh && cargo test -p pr3-app --release -- --ignored --nocapture
    #[test]
    #[ignore = "needs the selected models in model/"]
    fn real_models_answer_and_use_the_tools() {
        let config = Config::built_in().unwrap();
        let choice = &config.model;
        let mut tested = 0;
        for id in [&choice.desktop, &choice.mobile, &choice.mobile_small]
            .into_iter()
            .chain(&choice.desktop_medium)
        {
            let path = repo_models().join(&config.models[id].file);
            if !config.models[id].installed_in(&repo_models()) {
                eprintln!("{id}: model missing or incomplete, skipped");
                continue;
            }
            let host = host(&path);
            let (answer, _) = turn(&host, "What is the capital of France? Answer in one word.");
            assert!(answer.contains("Paris"), "{id}: {answer}");
            assert!(!answer.contains("<think>") && !answer.contains("<tool_call>"));

            let (answer, events) = turn(&host, "What is 1234 * 5678?");
            let used_calculator = events.iter().any(|e| {
                matches!(e, TurnEvent::Tool { name, output, success: true, .. }
                    if name == "calculate" && output == "7006652")
            });
            assert!(used_calculator, "{id}: {events:?}");
            assert!(
                answer.replace(',', "").contains("7006652"),
                "{id}: {answer}"
            );

            let (answer, events) = turn(&host, "What's today's date?");
            assert_eq!(tool_names(&events), ["get_time"], "{id}: {answer}");
            eprintln!("{id}: ok ({answer})");
            tested += 1;
        }
        assert!(
            tested > 0,
            "no selected model in {}",
            repo_models().display()
        );
    }

    /// Deep work through the host with a real model: more tool rounds than an ordinary
    /// turn has, its steps shown, and Stop taking effect while it reads, thinks and
    /// writes. PR3_DEEP_MODEL=qwen3.5-2b picks another model of config/pr3.toml.
    /// Opt-in because it needs the model:
    /// cargo test -p pr3-app --lib real_model_works_deep -- --ignored --nocapture
    #[test]
    #[ignore = "needs the selected model in model/"]
    fn real_model_works_deep() {
        use crate::host::Phase;
        use crate::host::chat::ChatControls;
        let config = Config::built_in().unwrap();
        let id = std::env::var("PR3_DEEP_MODEL").unwrap_or(config.model.desktop.clone());
        let model = test_backend(&repo_models().join(&config.models[&id].file))
            .with_deep_work(config.models[&id].deep_context.or(Some(16_384)));
        let store = pr3_memory_sqlite::SqliteMemory::open_in_memory().unwrap();
        let host = Host::new(Arc::new(model), pr3_tool::builtin())
            .unwrap()
            .with_tasks(Arc::new(Mutex::new(store)), 30)
            .unwrap();
        let host = Arc::new(host);
        let ask = |text: String, stop_in: Option<Phase>| {
            let events = Arc::new(Mutex::new(Vec::new()));
            let (sink, control) = (Arc::clone(&events), Arc::clone(&host));
            let mut task = 0;
            let stopped = Arc::new(Mutex::new(None));
            let asked_to = Arc::clone(&stopped);
            let controls = ChatControls {
                deep: true,
                ..ChatControls::default()
            };
            let result =
                tauri::async_runtime::block_on(host.send_chat(text, controls, 0, move |e| {
                    match &e {
                        TurnEvent::Started { task: id } => task = *id,
                        TurnEvent::Step { phase, .. } if Some(*phase) == stop_in => {
                            let mut stopped = asked_to.lock().unwrap();
                            if stopped.is_none() {
                                *stopped = Some(std::time::Instant::now());
                                control.stop_task(pr3_core::SessionId(task)).unwrap();
                            }
                        }
                        _ => {}
                    }
                    sink.lock().unwrap().push(e);
                }));
            let waited = stopped.lock().unwrap().map(|at| at.elapsed());
            let events = events.lock().unwrap().clone();
            (result, events, waited)
        };

        let page: String = (1..=600)
            .map(|n| format!("Shelf {n} holds {} jars. ", n * 7 % 90))
            .collect();
        for phase in [Phase::Reading, Phase::Thinking, Phase::Writing] {
            let text = format!("{page}\nWrite a long story about shelf 11.");
            let (result, _, waited) = ask(text, Some(phase));
            let waited = waited.expect("the phase came");
            eprintln!("{id}: stopped while {phase:?} after {waited:.2?}");
            assert!(
                !matches!(result.as_deref(), Ok([Action::Reply { .. }])),
                "{result:?}"
            );
            assert!(waited.as_secs() < 5, "{phase:?}: {waited:?}");
        }

        let (result, events, _) = ask(
            "Use the calculator for one multiplication at a time, each on the result of the \
             one before: start with 3, then multiply by 7, by 11, by 13, by 17, by 19 and by \
             23. What do you get?"
                .into(),
            None,
        );
        let steps = events.iter().filter_map(|e| match e {
            TurnEvent::Step { step, .. } => Some(*step),
            _ => None,
        });
        let steps = steps.max().unwrap_or(0);
        eprintln!("{id}: {steps} steps, {result:?}");
        let Ok([Action::Reply { content, .. }]) = result.as_deref() else {
            panic!("{result:?}");
        };
        assert!(
            content.replace([',', ' '], "").contains("22309287"),
            "{content}"
        );
        assert!(
            steps >= 2,
            "it used the calculator: {:?}",
            tool_names(&events)
        );
    }

    /// What the app's trial would report for the program in `file`, from
    /// `test/canvas-check.ts --start`.
    fn start_error(file: &std::path::Path) -> Option<String> {
        let check =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../test/canvas-check.ts");
        let out = std::process::Command::new("node")
            .arg("--no-warnings")
            .arg(check)
            .arg("--start")
            .arg(file)
            .output()
            .expect("node runs test/canvas-check.ts");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let verdict: serde_json::Value =
            serde_json::from_str(stdout.trim().lines().last().unwrap_or("{}")).unwrap();
        verdict["error"].as_str().map(str::to_owned)
    }

    /// How often each phone model builds what `PR3_CANVAS_ASK` asks for (tic-tac-toe by
    /// default): it must call create_canvas_app and the writing pass must give a
    /// program. Each program is saved for the app's check (`test/canvas-check.ts`).
    /// With `PR3_CANVAS_TRY=1` each program is tried as the app tries it, through
    /// `test/canvas-check.ts --start`, and one that fails is written again once; the
    /// first program is saved in `first/`. Opt-in because it needs the models:
    /// PR3_CANVAS_RUNS=10 cargo test -p pr3-app --release real_models_build_canvas_programs -- --ignored --nocapture
    #[test]
    #[ignore = "needs the selected models in model/"]
    fn real_models_build_canvas_programs() {
        let config = Config::built_in().unwrap();
        let runs: u32 = std::env::var("PR3_CANVAS_RUNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3);
        let ask =
            std::env::var("PR3_CANVAS_ASK").unwrap_or_else(|_| "Make a 2D tic-tac-toe".into());
        let out = std::env::var_os("PR3_CANVAS_OUT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| repo_models().join("../target/canvas-measure"));
        std::fs::create_dir_all(&out).unwrap();
        let trying = std::env::var("PR3_CANVAS_TRY").is_ok_and(|v| v == "1");
        if trying {
            std::fs::create_dir_all(out.join("first")).unwrap();
        }
        // PR3_CANVAS_MODELS=qwen4-35b-a3b measures the computer's model instead.
        let ids: Vec<String> = std::env::var("PR3_CANVAS_MODELS")
            .map(|v| v.split(',').map(|id| id.trim().to_string()).collect())
            .unwrap_or_else(|_| {
                vec![
                    config.model.mobile.clone(),
                    config.model.mobile_small.clone(),
                ]
            });
        let mut tested = 0;
        for id in &ids {
            let path = repo_models().join(&config.models[id].file);
            if !config.models[id].installed_in(&repo_models()) {
                eprintln!("{id}: model missing or incomplete, skipped");
                continue;
            }
            for seed in 1..=runs {
                let backend = LlamaBackend::load_seeded(&path, seed).unwrap();
                let host = Host::new(Arc::new(backend), pr3_tool::builtin()).unwrap();
                let host = Arc::new(if trying {
                    host.with_program_trials()
                } else {
                    host
                });
                // The first program and what its trial found.
                let first = Arc::new(Mutex::new(None::<Option<String>>));
                let (control, found) = (Arc::clone(&host), Arc::clone(&first));
                let file = out.join("first").join(format!("{id}-{seed}.js"));
                let started = std::time::Instant::now();
                let (answer, events) = turn_watching(&host, &ask, move |e| {
                    if let TurnEvent::Program { check, code, .. } = e {
                        std::fs::write(&file, code).unwrap();
                        let error = start_error(&file);
                        *found.lock().unwrap() = Some(error.clone());
                        control.program_checked(*check, error).unwrap();
                    }
                });
                let ms = started.elapsed().as_millis();
                let first_error = first.lock().unwrap().clone();
                let program = events.iter().find_map(|e| match e {
                    TurnEvent::Tool {
                        name,
                        success: true,
                        output,
                        ..
                    } if name == pr3_tool::canvas::NAME => pr3_tool::canvas::parse(output),
                    _ => None,
                });
                if let Some((_, code)) = &program {
                    std::fs::write(out.join(format!("{id}-{seed}.js")), code).unwrap();
                }
                let line = serde_json::json!({
                    "model": id, "seed": seed, "ask": ask, "ms": ms,
                    "tools": tool_names(&events), "bytes": program.as_ref().map(|(_, code)| code.len()),
                    "answer": answer,
                    "tried": first_error.is_some(), "first_error": first_error.flatten(),
                    "repaired": events.iter().any(|e| matches!(e, TurnEvent::Progress { text } if text == "Fixing the program…")),
                });
                eprintln!("{line}");
                use std::io::Write as _;
                let mut summary = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(out.join("summary.jsonl"))
                    .unwrap();
                writeln!(summary, "{line}").unwrap();
            }
            tested += 1;
        }
        assert!(tested > 0, "no phone model in {}", repo_models().display());
    }

    /// Tells one conversation a fact and asks for it in a new one that shares only the
    /// memory store, so only long-term memory can carry it across.
    #[test]
    #[ignore = "needs the selected models in model/"]
    fn real_models_remember_across_conversations() {
        let config = Config::built_in().unwrap();
        let choice = &config.model;
        let mut tested = 0;
        for id in [&choice.desktop, &choice.mobile, &choice.mobile_small]
            .into_iter()
            .chain(&choice.desktop_medium)
        {
            let path = repo_models().join(&config.models[id].file);
            if !config.models[id].installed_in(&repo_models()) {
                eprintln!("{id}: model missing or incomplete, skipped");
                continue;
            }
            let file =
                std::env::temp_dir().join(format!("pr3-memory-{id}-{}.sqlite", std::process::id()));
            let _ = std::fs::remove_file(&file);
            let store: pr3_tool::SharedMemory = Arc::new(Mutex::new(
                pr3_memory_sqlite::SqliteMemory::open(&file).unwrap(),
            ));
            let backend: Arc<dyn Backend> = Arc::new(test_backend(&path));
            let conversation = || {
                let mut tools = pr3_tool::builtin();
                tools.extend(pr3_tool::memory_tools(Arc::clone(&store)));
                Host::new(Arc::clone(&backend), tools)
                    .unwrap()
                    .with_memory(Arc::clone(&store))
            };

            let (_, events) = turn(
                &conversation(),
                "Please remember that my favourite colour is green.",
            );
            let saved = store
                .lock()
                .unwrap()
                .recent(10, crate::host::now())
                .unwrap();
            assert!(
                saved.iter().any(|m| m.text.to_lowercase().contains("green")
                    && m.status == pr3_memory::Status::Confirmed),
                "{id}: {events:?}"
            );

            // The host finds the memory and shows it to the model; the model may also
            // call recall itself.
            let (answer, _) = turn(&conversation(), "What is my favourite colour?");
            assert!(answer.to_lowercase().contains("green"), "{id}: {answer}");
            eprintln!("{id}: remembered ({answer})");
            let _ = std::fs::remove_file(&file);
            tested += 1;
        }
        assert!(
            tested > 0,
            "no selected model in {}",
            repo_models().display()
        );
    }
}
