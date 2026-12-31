//! Host adapter: runs `pr3-core` inference requests on a bundled GGUF model.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use pr3_core::{GenerationInfo, InferenceRequest, ProposedToolCall};
use pr3_llamacpp::{ChatOutput, DeepWork, Engine, EngineConfig, EngineError, Progress};

use crate::host::{Backend, Generation, Phase, Room};
use crate::shaping::{Mode, chat, shape};
use crate::voice_call::notes;

mod effort;
pub(crate) use effort::can_talk;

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
        if shaped.mode != Mode::Chat && crate::voice_call::beside(request.id) {
            return self
                .engine
                .step(
                    &shaped.messages,
                    shaped.grammar(),
                    shaped.settings(),
                    on_token,
                )
                .map(|out| self.generation(out))
                .map_err(|e| e.to_string());
        }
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
                // The likeliest words, as in a call's direct answer: sampled, the
                // model named the right capital once and a wrong one the next time.
                temperature: Some(0.0),
                ..Default::default()
            });
            shaped.messages.retain(|message| {
                message.role != pr3_llamacpp::ChatRole::System
                    || message.content.starts_with(crate::voice_call::SPOKEN_GUIDE)
            });
        }
        // A spoken answer without tools says only what the model can know. In Arabic the
        // model notes the facts first.
        let noted = (choice.direct || request.id == crate::voice_call::REQUEST)
            && !choice.reason
            && notes::ask(&mut shaped.messages);
        let out = if noted {
            let mut settings = shaped.settings();
            settings.max_new_tokens = settings.max_new_tokens.map(|most| most + notes::TOKENS);
            let mut said = notes::Said::default();
            self.engine
                .answer(
                    &shaped.messages,
                    &shaped.tools,
                    Some(notes::GRAMMAR),
                    settings,
                    &mut |words| on_token(said.next(words)),
                )
                .map(|mut out| {
                    out.text = notes::answer(&out.text).to_owned();
                    out
                })
        } else if choice.reason {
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
        room: Option<Room>,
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
        let deep = room.map_or(deep, |room| within(deep, room));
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

    fn end_speech(&self) {
        self.engine.forget_steps();
    }

    fn end_reading(&self) {
        self.engine.end_reading();
    }

    fn read_ahead(&self, request: &InferenceRequest, opening: &str) -> Box<dyn FnOnce() + Send> {
        let (messages, tools) = chat(request);
        let reading = self.engine.read_ahead(&messages, &tools, opening);
        Box::new(move || {
            let _ = reading.wait();
        })
    }
}

/// Deep work in the room an ability asks for, and never in more than the model was
/// measured with. At least half the window stays for what the model reads.
fn within(deep: DeepWork, room: Room) -> DeepWork {
    let n_ctx = room.context.min(deep.n_ctx);
    let max_thinking = room.thinking.min(n_ctx / 4);
    DeepWork {
        n_ctx,
        max_new_tokens: room.answer.min(n_ctx / 4),
        max_thinking,
        max_step_thinking: max_thinking.min(deep.max_step_thinking),
        ..deep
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

    #[test]
    #[ignore = "needs the selected model in model/"]
    #[allow(clippy::print_stderr)]
    fn ordinary_messages_after_a_file_stay_in_the_chat() {
        // A file, what is asked about it, and what only shares words with it.
        const FILES: [(&str, &[&str], &[&str]); 5] = [
            (
                "Rental agreement\nThe tenant must write to the landlord before the end of the month.\nPlease leave a message at the office if there is a problem with the heating.\nThe deposit is 1,200 euros and is returned within thirty days.\nPets need approval. Good weather does not change the date of the garden work.\nQuiet hours last from 22:00 to 07:00. The tenant pays for water and electricity.",
                &[
                    "How much is the deposit?",
                    "When do I get the deposit back?",
                    "Can I keep pets?",
                    "What are the quiet hours?",
                    "Who pays for electricity?",
                    "What do I do about a heating problem?",
                    "By when must I write to the landlord?",
                    "Is the deposit returned within a week?",
                ],
                &[
                    "Write a birthday message for my sister",
                    "What's a good name for a cat?",
                    "How many days are there in a leap year?",
                    "Translate good morning to Spanish",
                    "Write a poem about the sea",
                    "Is there life on Mars?",
                    "What will the weather be like in spring?",
                    "Thanks, that was a good answer!",
                    "How does electricity work?",
                    "Write a short story about a garden",
                ],
            ),
            (
                "Espresso machine manual\nFill the water tank up to the line and press the power button once.\nDescale the machine every three months. The red light means that the tank is empty.\nUse coffee beans with a medium roast. Clean the milk pipe after each use.\nThe warranty covers two years from the day of purchase, but not limescale.",
                &[
                    "How often should I descale it?",
                    "What does the red light mean?",
                    "How long is the warranty?",
                    "Does the warranty cover limescale?",
                    "Which beans should I use?",
                    "How do I clean the milk pipe?",
                ],
                &[
                    "What is the red planet called?",
                    "How much water should I drink per day?",
                    "Tell me a joke about coffee",
                    "Who invented the light bulb?",
                    "Give me ideas for a two day trip",
                    "How do plants use light?",
                    "What does the word serendipity mean?",
                ],
            ),
            (
                "Travel request 2031-118\nMs Lind travels to the conference in Porto from 4 to 8 May.\nThe flight leaves at 09:40 from terminal 2. The hotel costs 95 euros per night.\nMeals are paid up to 40 euros per day. Receipts must be handed in within two weeks.\nThe head of the department approved the request on 3 March.",
                &[
                    "What time does the flight leave?",
                    "How much is the hotel per night?",
                    "Who approved the request?",
                    "By when do I have to hand in receipts?",
                    "How much may I spend on meals?",
                    "When is the conference?",
                ],
                &[
                    "Why does a plane fly?",
                    "What is the best time to plant tomatoes?",
                    "Write a request for a day off tomorrow",
                    "How many weeks does a year have?",
                    "What happens on the third of March in Bulgaria?",
                    "Suggest three meals for a cold day",
                    "Is a hotel cheaper than a holiday flat?",
                ],
            ),
            (
                "Swimming club rules\nTraining takes place on Tuesday and Friday at 18:30. Children under ten need a parent at the pool.\nThe yearly fee is 140 euros, or 90 euros for students. Lockers cost 2 euros and the coin is returned.\nWear a cap in the water. Food and glass bottles are not allowed.\nTo leave the club, send a letter before the first of November. The trainer is Tomas Berg.",
                &[
                    "What days is training?",
                    "Do students pay less?",
                    "Is my child allowed to come without a parent?",
                    "Can I bring food?",
                    "How do I leave the club?",
                    "Who is the trainer?",
                    "Do I need a cap?",
                    "What does a locker cost?",
                ],
                &[
                    "Which food is rich in iron?",
                    "How deep is the deepest water on earth?",
                    "Write a letter to my grandmother",
                    "Explain how a trainer differs from a teacher",
                    "Give me a training plan for a marathon",
                    "What do children learn in first grade?",
                    "Is glass a liquid?",
                    "What is a student loan?",
                ],
            ),
            (
                "Blood test report\nPatient: J. Moreau. Sample taken on 12 January at 08:15.\nIron 48, normal range 60 to 170. Vitamin D 31, normal range 30 to 100.\nCholesterol 182, normal range below 200. Glucose 91, normal range 70 to 99.\nThe doctor recommends iron tablets for eight weeks and a second test in March.",
                &[
                    "Is my iron normal?",
                    "What was the cholesterol value?",
                    "What does the doctor recommend?",
                    "When was the sample taken?",
                    "How long should I take the tablets?",
                    "When is the second test?",
                ],
                &[
                    "How is iron made into steel?",
                    "Tell me a doctor joke",
                    "What is the normal size of a football field?",
                    "Test my knowledge of capitals",
                    "Recommend a film for tonight",
                    "How many weeks are left in this year?",
                    "Is a tablet better than a laptop?",
                ],
            ),
        ];
        let path = std::env::var("PR3_TEST_MODEL").map_or_else(
            |_| repo_models().join("Qwen3.5-4B-Q4_K_M.gguf"),
            std::path::PathBuf::from,
        );
        let backend: Arc<dyn Backend> = Arc::new(test_backend(&path));
        let (mut taken, mut missed) = (Vec::new(), Vec::new());
        for (file, about, ordinary) in FILES {
            let db = Arc::new(Mutex::new(
                pr3_memory_sqlite::SqliteMemory::open_in_memory().unwrap(),
            ));
            db.lock()
                .unwrap()
                .import_document("file.txt", file)
                .unwrap();
            let tools = pr3_tool::documents::tools(db.clone());
            let host = Host::new(Arc::clone(&backend), tools)
                .unwrap()
                .with_tasks(db, 30)
                .unwrap();
            let messages = (about.iter().map(|text| (true, text)))
                .chain(ordinary.iter().map(|text| (false, text)));
            for (expected, text) in messages {
                let controls = crate::host::chat::ChatControls {
                    document_ids: vec![1],
                    ..Default::default()
                };
                let opening = host.send_chat("What is this file?".into(), controls, 0, |_| {});
                tauri::async_runtime::block_on(opening).unwrap();
                let (used, took) = tauri::async_runtime::block_on(host.goes_to_files(text));
                let place = if used { "file" } else { "chat" };
                eprintln!("{place} {:.1} s {text}", took.as_secs_f32());
                match (expected, used) {
                    (false, true) => taken.push(text),
                    (true, false) => missed.push(text),
                    _ => {}
                }
                host.new_topic().unwrap();
            }
        }
        // Answering an ordinary message from a file is worse than asking for the file.
        assert!(taken.is_empty(), "taken from the chat: {taken:?}");
        let all: usize = FILES.iter().map(|(_, about, _)| about.len()).sum();
        assert!(missed.len() * 8 <= all, "not looked up: {missed:?}");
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
