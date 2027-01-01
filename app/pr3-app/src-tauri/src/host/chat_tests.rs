use super::chat::ChatControls;
use super::*;
use pr3_tool::research::{ANSWER, READ, SEARCH};
use serde_json::json;

#[test]
fn particle_replays_keep_new_scenes_other_tools_and_invalid_calls() {
    let particle = pr3_tool::ParticleSimulation::NAME;
    let calls = |entries: &[(&str, &str)]| Generation {
        tool_calls: entries
            .iter()
            .map(|(name, args)| ProposedToolCall {
                name: (*name).into(),
                arguments: (*args).into(),
            })
            .collect(),
        ..Generation::default()
    };
    let mut first = calls(&[(particle, "{}"), (particle, r#"{"seed":42}"#)]);
    chat::coalesce_particle_calls(&mut first, &Default::default());
    assert_eq!(first.tool_calls.len(), 1);
    assert!(first.content.is_empty());

    let fresh = (particle, r#"{"seed":43}"#);
    let invalid = (particle, r#"{"seed":-1}"#);
    let extra = (particle, r#"{"unexpected":1}"#);
    let clock = ("get_time", "{}");
    let rendered = [(42, false)].into_iter().collect();
    for other in [
        fresh,
        (particle, r#"{"seed":42,"play":true}"#),
        invalid,
        extra,
        clock,
    ] {
        let mut mixed = calls(&[(particle, r#"{"seed":42}"#), other]);
        chat::coalesce_particle_calls(&mut mixed, &rendered);
        assert_eq!(mixed.tool_calls, calls(&[other]).tool_calls);
        assert!(mixed.content.is_empty());
    }
    let mut repeated = calls(&[(particle, "{}")]);
    chat::coalesce_particle_calls(&mut repeated, &rendered);
    assert!(repeated.tool_calls.is_empty() && repeated.content.contains("Play"));
}

struct ChatModel {
    db: pr3_tool::documents::Library,
    mixed: bool,
    calls: std::sync::atomic::AtomicUsize,
}
impl Backend for ChatModel {
    fn label(&self) -> String {
        "chat routing fixture".into()
    }
    fn generate(
        &self,
        r: &InferenceRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let text = r
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .unwrap()
            .content
            .rsplit("\n\n")
            .next()
            .unwrap()
            .to_string();
        let call = |name: &str, args: Value| ProposedToolCall {
            name: name.into(),
            arguments: args.to_string(),
        };
        if text == "Hello" {
            return Ok(Generation {
                content: "Hello!".into(),
                ..Generation::default()
            });
        }
        if text == "What is this?" {
            assert!(r.tools.is_empty());
            assert!(
                r.messages
                    .iter()
                    .any(|m| m.role == Role::Assistant && m.content == "Hello!")
            );
            assert!(
                !r.messages
                    .iter()
                    .any(|m| m.content.contains("private invoice"))
            );
            return Ok(Generation {
                content: "A greeting.".into(),
                ..Generation::default()
            });
        }
        if text == "Repeat the greeting" {
            assert!(
                r.messages
                    .iter()
                    .any(|m| m.role == Role::Assistant && m.content == "Hello!")
            );
            assert!(
                !r.messages
                    .iter()
                    .any(|m| m.role == Role::Tool || m.content.contains("Alpha price is 25."))
            );
            return Ok(Generation {
                content: "Hello!".into(),
                ..Generation::default()
            });
        }
        if text == "What time is it?" {
            assert!(!r.tools.iter().any(|t| t.name == ANSWER));
            assert!(
                !r.messages
                    .iter()
                    .any(|m| m.content.contains("Research findings"))
            );
            return Ok(if r.messages.iter().any(|m| m.role == Role::Tool) {
                Generation {
                    content: "The clock returned the time.".into(),
                    ..Generation::default()
                }
            } else {
                Generation {
                    tool_calls: vec![call("get_time", json!({}))],
                    ..Generation::default()
                }
            });
        }
        assert_ne!(r.id, super::canvas_chat::REQUEST, "a program was written");
        if self.mixed && !r.tools.iter().any(|t| t.name == ANSWER) {
            return Ok(Generation {
                tool_calls: vec![
                    call("get_time", json!({})),
                    call(
                        pr3_tool::canvas::NAME,
                        json!({"title":"Board","request":"A tic-tac-toe board"}),
                    ),
                    call(SEARCH, json!({"query":"price"})),
                ],
                ..Generation::default()
            });
        }
        let sources = self
            .db
            .lock()
            .unwrap()
            .research_sources(r.session.0)
            .unwrap();
        let tools = r.messages.iter().filter(|m| m.role == Role::Tool).count();
        let fresh = text.starts_with("Research ")
            && r.tools.iter().any(|t| t.name == SEARCH)
            && !r
                .messages
                .iter()
                .any(|m| m.tool_calls.iter().any(|c| c.name == SEARCH));
        let next = if r.tools.len() == 1 && r.tools[0].name == READ {
            let parameters: Value = serde_json::from_str(&r.tools[0].parameters).unwrap();
            call(
                READ,
                json!({"source":parameters["properties"]["source"]["enum"][0]}),
            )
        } else if fresh
            || !r.tools.iter().any(|t| t.name == ANSWER)
            || (sources.is_empty() && tools == 0)
        {
            call(
                SEARCH,
                json!({"query":if fresh || sources.is_empty(){"price"}else{""}}),
            )
        } else {
            call(
                ANSWER,
                json!({"findings":sources.iter().take(2).map(|s|json!({"text":s.text,"citations":[{"source":s.source,"quote":s.text}]})).collect::<Vec<_>>(),"gaps":if sources.is_empty(){"No supporting source was available."}else{""}}),
            )
        };
        Ok(Generation {
            tool_calls: vec![next],
            ..Generation::default()
        })
    }
}
#[derive(Default)]
struct SearchLog(Mutex<Vec<String>>);
impl pr3_tool::research::SearchWeb for SearchLog {
    fn search(&self, topic: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
        self.0.lock().unwrap().push(topic.into());
        Ok(vec![])
    }
}
fn make_host(
    db: pr3_tool::documents::Library,
    search: Arc<dyn pr3_tool::research::SearchWeb>,
    mixed: bool,
) -> Host {
    let mut tools = pr3_tool::research::tools(db.clone(), None, Some(search));
    tools.push(Box::new(pr3_tool::Clock));
    if mixed {
        tools.push(Box::new(pr3_tool::canvas::CanvasApp));
    }
    Host::new(
        Arc::new(ChatModel {
            db: db.clone(),
            mixed,
            calls: Default::default(),
        }),
        tools,
    )
    .unwrap()
    .with_tasks(db, 30)
    .unwrap()
}
fn library() -> pr3_tool::documents::Library {
    let mut db = SqliteMemory::open_in_memory().unwrap();
    db.import_document("alpha.md", "Alpha price is 25.")
        .unwrap();
    Arc::new(Mutex::new(db))
}
fn chat(host: &Host, text: &str, controls: ChatControls) -> (String, Vec<TurnEvent>) {
    let events = Arc::new(Mutex::new(vec![]));
    let sink = events.clone();
    let actions =
        tauri::async_runtime::block_on(host.send_chat(text.into(), controls, 0, move |e| {
            sink.lock().unwrap().push(e)
        }))
        .unwrap();
    let reply = actions
        .into_iter()
        .find_map(|a| {
            if let Action::Failed { reason, .. } = &a {
                panic!("chat failed: {reason}");
            }
            if let Action::Reply { content, .. } = a {
                Some(content)
            } else {
                None
            }
        })
        .unwrap();
    let events = events.lock().unwrap().clone();
    (reply, events)
}

#[test]
fn incomplete_source_selection_keeps_local_tools_and_never_queries_the_provider() {
    struct TruncatedRoute(std::sync::atomic::AtomicUsize);
    impl Backend for TruncatedRoute {
        fn label(&self) -> String {
            "truncated route fixture".into()
        }
        fn supports_search_routing(&self) -> bool {
            true
        }
        fn generate(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            if request.id == chat::ROUTE_REQUEST {
                self.0.fetch_add(1, Ordering::Relaxed);
                assert!(request.tools.is_empty());
                assert_eq!(request.messages.len(), 2);
                assert_eq!(request.messages[0].content, chat::ROUTE_PROMPT);
                assert_eq!(request.messages[1].content, "What time is it here?");
                return Ok(Generation {
                    content: "Intent: public".into(),
                    ..Default::default()
                });
            }
            assert!(!request.tools.iter().any(|t| t.name == SEARCH));
            if request.messages.iter().any(|m| m.role == Role::Tool) {
                Ok(Generation {
                    content: "The clock answered.".into(),
                    ..Default::default()
                })
            } else {
                assert!(request.tools.iter().any(|t| t.name == "get_time"));
                Ok(Generation {
                    tool_calls: vec![ProposedToolCall {
                        name: "get_time".into(),
                        arguments: "{}".into(),
                    }],
                    ..Default::default()
                })
            }
        }
    }
    let db = library();
    let search = Arc::new(SearchLog::default());
    let mut tools = pr3_tool::research::tools(db.clone(), None, Some(search.clone()));
    tools.push(Box::new(pr3_tool::Clock));
    let model = Arc::new(TruncatedRoute(Default::default()));
    let host = Host::new(model.clone(), tools)
        .unwrap()
        .with_tasks(db, 30)
        .unwrap();
    let (reply, _) = chat(
        &host,
        "What time is it here?",
        ChatControls {
            web: true,
            ..Default::default()
        },
    );
    assert_eq!(reply, "The clock answered.");
    assert_eq!(model.0.load(Ordering::Relaxed), 1);
    assert!(search.0.lock().unwrap().is_empty());
}

#[test]
fn natural_research_and_ordinary_tools_share_a_task_and_saved_sources_survive_reopen() {
    let dir = std::env::temp_dir().join(format!("pr3-chat-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("db.sqlite");
    let db = Arc::new(Mutex::new(SqliteMemory::open(&path).unwrap()));
    db.lock()
        .unwrap()
        .import_document("alpha.md", "Alpha price is 25.")
        .unwrap();
    let search = Arc::new(SearchLog::default());
    let host = make_host(db.clone(), search.clone(), false);
    assert_eq!(chat(&host, "Hello", ChatControls::default()).0, "Hello!");
    let id = host.current_task().unwrap().unwrap().card.id;
    assert!(db.lock().unwrap().research(id).unwrap().is_none());
    assert!(
        chat(&host, "Compare these documents", ChatControls::default())
            .0
            .contains("Alpha price is 25.")
    );
    assert_eq!(
        chat(&host, "What time is it?", ChatControls::default()).0,
        "The clock returned the time."
    );
    assert_eq!(
        chat(&host, "Repeat the greeting", ChatControls::default()).0,
        "Hello!"
    );
    assert_eq!(host.current_task().unwrap().unwrap().card.id, id);
    assert_eq!(host.task_cards().unwrap().len(), 1);
    drop(host);
    drop(db);
    let db = Arc::new(Mutex::new(SqliteMemory::open(&path).unwrap()));
    let host = make_host(db.clone(), search.clone(), false);
    host.continue_task(SessionId(id)).unwrap();
    let (answer, events) = chat(&host, "Now quote the saved price", ChatControls::default());
    assert!(answer.contains("Alpha price is 25."));
    assert!(!events.iter().any(
        |e| matches!(e,TurnEvent::Tool{name,..}if name==SEARCH||name==pr3_tool::research::READ)
    ));
    assert!(search.0.lock().unwrap().is_empty());
    host.new_topic().unwrap();
    chat(&host, "Hello", ChatControls::default());
    let other = host.current_task().unwrap().unwrap().card.id;
    assert_ne!(id, other);
    assert!(
        db.lock()
            .unwrap()
            .research_sources(other)
            .unwrap()
            .is_empty()
    );
    host.delete_task(SessionId(id)).unwrap();
    assert!(
        db.lock()
            .unwrap()
            .chat_request(id, "Now quote the saved price")
            .unwrap()
            .is_none()
    );
    drop(host);
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn model_selection_enters_research_before_any_mixed_batch_tool_runs() {
    let db = library();
    let host = make_host(db, Arc::new(SearchLog::default()), true);
    let (answer, events) = chat(
        &host,
        "Which plan suits this budget?",
        ChatControls::default(),
    );
    assert!(answer.contains("Alpha price is 25."));
    // Research runs no other tool, a program included: the fixture fails the test if
    // one is written.
    for name in ["get_time", pr3_tool::canvas::NAME] {
        assert!(
            events
                .iter()
                .any(|e| matches!(e, TurnEvent::Tool { name: n, success: false, .. } if n == name)),
            "{name}"
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, TurnEvent::Tool { name: n, success: true, .. } if n == name)),
            "{name}"
        );
    }
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, TurnEvent::Approval { .. } | TurnEvent::Token { .. }))
    );
}
#[test]
fn web_requires_composer_permission_and_uses_only_the_actual_message() {
    let db = library();
    let search = Arc::new(SearchLog::default());
    let host = make_host(db.clone(), search.clone(), false);
    chat(
        &host,
        "Research online: Compare prices",
        ChatControls::default(),
    );
    assert!(search.0.lock().unwrap().is_empty());
    let id = host.current_task().unwrap().unwrap().card.id;
    chat(
        &host,
        "Research the latest plans",
        ChatControls {
            web: true,
            websites: String::new(),
            ..Default::default()
        },
    );
    assert_eq!(*search.0.lock().unwrap(), ["Research the latest plans"]);
    assert_eq!(host.current_task().unwrap().unwrap().card.id, id);
    chat(
        &host,
        "Now quote the saved price; do not fetch",
        ChatControls {
            web: true,
            websites: String::new(),
            ..Default::default()
        },
    );
    assert_eq!(search.0.lock().unwrap().len(), 1);
    assert!(!db.lock().unwrap().research(id).unwrap().unwrap().web);
}

#[test]
fn interrupting_a_slow_search_frees_the_thread_before_the_response() {
    use std::sync::mpsc;
    use std::time::Duration;
    struct Slow {
        started: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
    }
    impl pr3_tool::research::SearchWeb for Slow {
        fn search(&self, _: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
            self.started.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            Ok(vec![pr3_tool::research::SearchHit {
                url: "https://example.org/late".into(),
                title: "Late result".into(),
                snippet: "From the interrupted request".into(),
                published: None,
            }])
        }
    }
    let (started, running) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    let db = library();
    let host = make_host(
        db.clone(),
        Arc::new(Slow {
            started,
            release: Mutex::new(wait),
        }),
        false,
    );
    std::thread::scope(|threads| {
        threads.spawn(|| {
            let result = tauri::async_runtime::block_on(host.send_chat(
                "What is the latest Rust version?".into(),
                ChatControls {
                    web: true,
                    spoken: true,
                    ..Default::default()
                },
                0,
                |_| {},
            ))
            .unwrap();
            finished.send(result).unwrap();
        });
        running.recv_timeout(Duration::from_secs(5)).unwrap();
        let id = host.current_task().unwrap().unwrap().card.id;
        host.stop_task(SessionId(id)).unwrap();
        let result = done
            .recv_timeout(Duration::from_secs(2))
            .expect("still waiting for the provider");
        assert!(
            matches!(result.as_slice(), [Action::Failed { reason, .. }] if reason == task::STOPPED)
        );
        assert!(
            db.lock()
                .unwrap()
                .research_candidates(id)
                .unwrap()
                .is_empty()
        );
        assert_eq!(chat(&host, "Hello", ChatControls::default()).0, "Hello!");
        release.send(()).unwrap();
    });
}

#[test]
fn website_restrictions_never_override_a_local_only_turn() {
    let db = library();
    let search = Arc::new(SearchLog::default());
    let host = make_host(db.clone(), search.clone(), false);
    let mut controls = ChatControls {
        web: true,
        spoken: true,
        websites: "rust-lang.org".into(),
        ..Default::default()
    };
    // The restricted speech path passes the original controls to chat.
    for question in [
        "What is the latest Rust version? Do not search the web.",
        "What is the newest Rust release? Don’t, please, go online.",
        "What is the latest version of my private model?",
    ] {
        chat(&host, question, controls.clone());
        let id = host.current_task().unwrap().unwrap().card.id;
        let run = db.lock().unwrap().research(id).unwrap().unwrap();
        assert!(!run.web, "{question}");
        assert!(run.topic.contains("rust-lang.org"));
        assert!(search.0.lock().unwrap().is_empty());
        // The following turns inherit the restriction from the thread.
        controls.websites.clear();
    }
    controls.spoken = false;
    chat(
        &host,
        "What is the latest Rust release without searching?",
        controls.clone(),
    );
    assert!(search.0.lock().unwrap().is_empty());
    controls.spoken = true;
    chat(&host, "What is the latest Rust release?", controls);
    let calls = search.0.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].contains("rust-lang.org"));
}

#[test]
fn release_questions_require_evidence_even_if_the_model_guesses() {
    struct Guess;
    impl Backend for Guess {
        fn label(&self) -> String {
            "unsupported release guess".into()
        }
        fn generate(
            &self,
            _: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            Ok(Generation {
                content: "An obsolete version is the latest.".into(),
                ..Default::default()
            })
        }
    }
    let first = "How far are u from ChatGPT and their latest Dot?";
    let followup = "Make sure about their latest model.";
    for online in [false, true] {
        let db = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
        let search = Arc::new(SearchLog::default());
        let tools = pr3_tool::research::tools(db.clone(), None, Some(search.clone()));
        let host = Host::new(Arc::new(Guess), tools)
            .unwrap()
            .with_tasks(db, 30)
            .unwrap();
        let controls = ChatControls {
            web: online,
            ..Default::default()
        };
        let (reply, events) = chat(&host, first, controls.clone());
        assert_eq!(reply, pr3_tool::research::unverified_release(online));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, TurnEvent::Tool {name, success:true, ..} if name==SEARCH))
        );
        assert!(!events.iter().any(|e| matches!(e, TurnEvent::Token { .. })));
        let (reply, _) = chat(
            &host,
            followup,
            ChatControls {
                web: true,
                ..Default::default()
            },
        );
        let expected = if online {
            assert_eq!(reply, pr3_tool::research::unverified_release(true));
            vec![first.to_owned(), format!("{first} {followup}")]
        } else {
            assert!(reply.contains("Which company or product"));
            vec![]
        };
        assert_eq!(*search.0.lock().unwrap(), expected);
    }
    assert!(pr3_tool::research::release_question(
        "Which is the newest version of Cedar?"
    ));
    for ordinary in [
        "What time is it currently?",
        "Rewrite my latest draft",
        "What is your current model?",
        "Which version is installed?",
        "What was the first model released?",
    ] {
        assert!(
            !pr3_tool::research::release_question(ordinary),
            "{ordinary}"
        );
    }
}
#[test]
fn inline_scope_is_validated_before_task_creation_and_survives_changed_questions() {
    let db = library();
    let host = make_host(db.clone(), Arc::new(SearchLog::default()), false);
    assert!(
        tauri::async_runtime::block_on(host.send_chat(
            "Research plans".into(),
            ChatControls {
                web: true,
                websites: "https://example.org".into(),
                ..Default::default()
            },
            0,
            |_| {}
        ))
        .is_err()
    );
    assert!(host.task_cards().unwrap().is_empty());
    chat(
        &host,
        "Research plans",
        ChatControls {
            web: true,
            websites: "example.org".into(),
            ..Default::default()
        },
    );
    let id = host.current_task().unwrap().unwrap().card.id;
    chat(
        &host,
        "Research support terms",
        ChatControls {
            web: true,
            websites: "docs.example.org".into(),
            ..Default::default()
        },
    );
    assert_eq!(host.chat_scope().unwrap(), ["docs.example.org"]);
    chat(
        &host,
        "Research pricing again",
        ChatControls {
            web: true,
            websites: String::new(),
            ..Default::default()
        },
    );
    assert_eq!(host.chat_scope().unwrap(), ["docs.example.org"]);
    assert!(
        db.lock()
            .unwrap()
            .research(id)
            .unwrap()
            .unwrap()
            .topic
            .starts_with("Research pricing again Sources only: docs.example.org")
    );
    let failed = tauri::async_runtime::block_on(host.send_chat(
        "Research other plans".into(),
        ChatControls {
            web: true,
            websites: "other.example".into(),
            ..Default::default()
        },
        0,
        |_| {},
    ));
    assert!(failed.is_err());
    assert_eq!(host.chat_scope().unwrap(), ["docs.example.org"]);
}
#[test]
fn retry_restores_only_the_controls_of_that_request() {
    let db = library();
    let search = Arc::new(SearchLog::default());
    let host = Arc::new(make_host(db.clone(), search.clone(), false));
    let control = host.clone();
    let actions = tauri::async_runtime::block_on(host.send_chat(
        "Research prices".into(),
        ChatControls {
            web: true,
            websites: String::new(),
            ..Default::default()
        },
        0,
        move |event| {
            if matches!(event,TurnEvent::Tool{ref name,..}if name==SEARCH) {
                let id = control.current_task().unwrap().unwrap().card.id;
                control.stop_task(SessionId(id)).unwrap();
            }
        },
    ))
    .unwrap();
    assert!(matches!(actions.as_slice(), [Action::Failed { .. }]));
    let id = host.current_task().unwrap().unwrap().card.id;
    drop(host);
    let host = make_host(db.clone(), search.clone(), false);
    let actions = tauri::async_runtime::block_on(host.retry(SessionId(id), 0, |_| {})).unwrap();
    assert!(
        actions.iter().any(
            |a| matches!(a,Action::Reply{content,..}if content.contains("Alpha price is 25."))
        )
    );
    assert!(db.lock().unwrap().research(id).unwrap().unwrap().web);
    assert!(
        db.lock()
            .unwrap()
            .chat_request(id, "Different message")
            .unwrap()
            .is_none()
    );
    chat(&host, "Hello", ChatControls::default());
    assert!(
        db.lock()
            .unwrap()
            .chat_request(id, "Research prices")
            .unwrap()
            .is_none()
    );
}

#[test]
fn retry_web_control_can_revoke_but_cannot_upgrade_permission() {
    for original_web in [false, true] {
        let db = library();
        let search = Arc::new(SearchLog::default());
        let host = Arc::new(make_host(db.clone(), search.clone(), false));
        let control = host.clone();
        tauri::async_runtime::block_on(host.send_chat(
            "Research prices".into(),
            ChatControls {
                web: original_web,
                websites: String::new(),
                ..Default::default()
            },
            0,
            move |event| {
                if matches!(event,TurnEvent::Tool{ref name,..}if name==SEARCH) {
                    let id = control.current_task().unwrap().unwrap().card.id;
                    control.stop_task(SessionId(id)).unwrap();
                }
            },
        ))
        .unwrap();
        let id = host.current_task().unwrap().unwrap().card.id;
        let searched = search.0.lock().unwrap().len();
        let actions = tauri::async_runtime::block_on(host.retry_with_controls(
            SessionId(id),
            Some(ChatControls {
                web: !original_web,
                websites: String::new(),
                ..Default::default()
            }),
            0,
            |_| {},
        ))
        .unwrap();
        assert!(actions.iter().any(
            |a| matches!(a,Action::Reply{content,..}if content.contains("Alpha price is 25."))
        ));
        assert!(!db.lock().unwrap().research(id).unwrap().unwrap().web);
        assert_eq!(search.0.lock().unwrap().len(), searched);
    }
}

#[test]
fn automatic_spoken_lookup_reads_evidence_before_reporting_and_limits_repair() {
    const QUESTION: &str = "How does a turbine work?";
    const FACT: &str = "A turbine converts fluid energy into rotational motion.";
    struct Turbine(bool);
    impl pr3_tool::research::SearchWeb for Turbine {
        fn search(&self, topic: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
            assert_eq!(topic, QUESTION);
            Ok((1..=4)
                .map(|i| pr3_tool::research::SearchHit {
                    url: format!("https://example.org/turbine/{i}"),
                    title: "Turbines".into(),
                    snippet: "Incorrect preview.".into(),
                    published: None,
                })
                .collect())
        }
    }
    impl pr3_tool::web::Fetch for Turbine {
        fn fetch(&self, url: &str) -> Result<pr3_tool::web::Fetched, String> {
            assert_eq!(url, "https://example.org/turbine/1");
            Ok(pr3_tool::web::Fetched {
                url: url.into(),
                media_type: "text/plain".into(),
                body: FACT.as_bytes().into(),
            })
        }
    }
    impl Backend for Turbine {
        fn label(&self) -> String {
            "Turbine".into()
        }
        fn supports_search_routing(&self) -> bool {
            true
        }
        fn generate(
            &self,
            r: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            if r.id == chat::ROUTE_REQUEST {
                return Ok(Generation {
                    content: "Intent: public knowledge".into(),
                    ..Generation::default()
                });
            }
            assert_eq!(r.tools.len(), 1);
            assert_eq!(r.tools[0].name, ANSWER);
            let saved = r
                .messages
                .iter()
                .find(|m| m.tool_call_id.as_deref() == Some(research_context::SAVED_EVIDENCE))
                .unwrap();
            let packet: Value = serde_json::from_str(&saved.content).unwrap();
            let excerpt = &packet["sources"][0];
            assert_eq!(excerpt["text"], FACT);
            // Two different invalid quotations exercise the repair budget.
            // An identical retry is already refused by the core's loop guard.
            let quote = if self.0 {
                FACT
            } else if r
                .messages
                .iter()
                .any(|m| m.role == Role::Tool && m.content.contains(ANSWER))
            {
                "Another invented claim."
            } else {
                "Incorrect preview."
            };
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: ANSWER.into(),
                    arguments: json!({"findings":[{"citations":[{"source":excerpt["source"],"quote":quote}]}],"gaps":""}).to_string(),
                }], ..Generation::default()
            })
        }
    }
    for valid in [true, false] {
        let db = library();
        let model = Arc::new(Turbine(valid));
        let host = Host::new(
            model.clone(),
            pr3_tool::research::tools(db.clone(), Some(model.clone()), Some(model)),
        )
        .unwrap()
        .with_tasks(db, 30)
        .unwrap();
        let (reply, events) = chat(
            &host,
            QUESTION,
            ChatControls {
                web: true,
                spoken: true,
                ..Default::default()
            },
        );
        let count = |tool| {
            events
                .iter()
                .filter(|e| matches!(e,TurnEvent::Tool{name,..} if name==tool))
                .count()
        };
        assert_eq!(count(READ), 1, "{reply}");
        assert_eq!(count(ANSWER), if valid { 1 } else { 2 }, "{reply}");
        assert!(!reply.contains("Incorrect preview."));
        assert!(!reply.contains("Another invented claim."));
        assert_eq!(reply.contains(FACT), valid, "{reply}");
    }
}

#[test]
fn online_full_name_lookup_spends_one_model_round_on_a_single_matching_page() {
    struct Profile {
        question: &'static str,
        name: &'static str,
        quote: &'static str,
        summary: &'static str,
        calls: std::sync::atomic::AtomicUsize,
    }
    impl pr3_tool::research::SearchWeb for Profile {
        fn search(&self, topic: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
            assert_eq!(topic, self.question);
            Ok(["Other author", self.name]
                .into_iter()
                .enumerate()
                .map(|(i, name)| pr3_tool::research::SearchHit {
                    url: format!("https://example.org/p{i}"),
                    title: name.into(),
                    snippet: "Unverified preview.".into(),
                    published: None,
                })
                .collect())
        }
    }
    impl pr3_tool::web::Fetch for Profile {
        fn fetch(&self, url: &str) -> Result<pr3_tool::web::Fetched, String> {
            assert_eq!(url, "https://example.org/p1");
            Ok(pr3_tool::web::Fetched {
                url: url.into(),
                media_type: "text/plain".into(),
                body: self.quote.as_bytes().into(),
            })
        }
    }

    impl Backend for Profile {
        fn label(&self) -> String {
            "biography fixture".into()
        }
        fn generate(
            &self,
            r: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            let [tool] = r.tools.as_slice() else {
                panic!("expected the final reporting round")
            };
            assert_eq!(tool.name, ANSWER);
            let schema: Value = serde_json::from_str(&tool.parameters).unwrap();
            assert_eq!(
                schema["required"],
                json!(["conclusion", "findings", "gaps"])
            );
            let saved = r
                .messages
                .iter()
                .find(|m| m.tool_call_id.as_deref() == Some(research_context::SAVED_EVIDENCE))
                .unwrap();
            let packet: Value = serde_json::from_str(&saved.content).unwrap();
            let excerpt = &packet["sources"][0];
            assert_eq!(excerpt["text"], self.quote);
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: tool.name.clone(),
                    arguments: json!({"conclusion": self.summary, "findings": [{"citations": [{"quote_ref": excerpt["quote_ref"]}]}], "gaps": ""}).to_string(),
                }],
                ..Generation::default()
            })
        }
    }
    for (question, name, quote, summary) in [
        (
            "Who is Mira Vale?",
            "Mira Vale",
            "Mira Vale is an illustrator and author.",
            "Mira Vale writes and illustrates books.",
        ),
        (
            "مینا پارسا کی هست؟",
            "مینا پارسا",
            "مینا پارسا هستم و نقشه‌های تاریخی را طراحی می‌کنم.",
            "مینا پارسا طراح نقشه‌های تاریخی است.",
        ),
    ] {
        let db = library();
        let model = Arc::new(Profile {
            question,
            name,
            quote,
            summary,
            calls: Default::default(),
        });
        let host = Host::new(
            model.clone(),
            pr3_tool::research::tools(db.clone(), Some(model.clone()), Some(model.clone())),
        )
        .unwrap()
        .with_tasks(db, 30)
        .unwrap();
        let (answer, events) = chat(
            &host,
            question,
            ChatControls {
                web: true,
                websites: String::new(),
                ..Default::default()
            },
        );
        assert!(
            answer.starts_with(&format!("Research findings\n\nAnswer: {summary}\n\n"))
                && answer.contains(quote)
                && answer.contains("[research:")
                && !answer.contains("Unverified preview")
        );
        let calls: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                TurnEvent::Tool {
                    name,
                    success: true,
                    ..
                } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(calls, [SEARCH, READ, ANSWER]);
        assert_eq!(model.calls.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn only_standalone_names_qualify_for_direct_web_lookup() {
    assert_eq!(
        chat::lookup_name("Who is Mira Vale?").as_deref(),
        Some("mira vale")
    );
    for other in [
        "Who is my doctor?",
        "Who is My Friend?",
        "Who is Mira Vale? Compare both profiles.",
        "Who is Mira Vale, using my documents?",
        "What time is it?",
    ] {
        assert!(chat::lookup_name(other).is_none(), "{other}");
    }
}

#[test]
fn bare_this_after_a_topic_change_refers_to_the_chat() {
    let db = library();
    db.lock()
        .unwrap()
        .import_document("invoice.pdf", "A private invoice")
        .unwrap();
    let mut tools = pr3_tool::documents::tools(db.clone());
    tools.extend(pr3_tool::research::tools(db.clone(), None, None));
    let host = Host::new(
        Arc::new(ChatModel {
            db: db.clone(),
            mixed: false,
            calls: Default::default(),
        }),
        tools,
    )
    .unwrap()
    .with_tasks(db, 30)
    .unwrap();
    assert!(
        chat(
            &host,
            "What is this?",
            ChatControls {
                document_ids: vec![2],
                ..Default::default()
            }
        )
        .0
        .contains("private invoice")
    );
    chat(&host, "Hello", ChatControls::default());
    let (reply, events) = chat(&host, "What is this?", ChatControls::default());
    assert_eq!(reply, "A greeting.");
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, TurnEvent::Tool { .. }))
    );
}

#[test]
fn persian_web_followup_searches_the_named_person_and_cites_a_web_page() {
    const NAME: &str = "مینا پارسا";
    const FACT: &str = "مینا پارسا پژوهشگر زبان است.";
    struct Profile;
    impl pr3_tool::research::SearchWeb for Profile {
        fn search(&self, topic: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
            assert_eq!(topic, NAME);
            Ok(vec![pr3_tool::research::SearchHit {
                url: "https://example.org/profile".into(),
                title: NAME.into(),
                snippet: "preview".into(),
                published: None,
            }])
        }
    }
    impl pr3_tool::web::Fetch for Profile {
        fn fetch(&self, url: &str) -> Result<pr3_tool::web::Fetched, String> {
            Ok(pr3_tool::web::Fetched {
                url: url.into(),
                media_type: "text/plain".into(),
                body: FACT.as_bytes().into(),
            })
        }
    }
    let db = library();
    db.lock()
        .unwrap()
        .import_document("unrelated.pdf", "Feature-by-feature regulatory opinion")
        .unwrap();
    let first = Host::new(
        Arc::new(MockBackend::default()),
        pr3_tool::documents::tools(db.clone()),
    )
    .unwrap()
    .with_tasks(db.clone(), 30)
    .unwrap();
    chat(&first, "مینا پارسا کی هست؟", ChatControls::default());
    let task = first.current_task().unwrap().unwrap().card.id;
    drop(first);
    let model = Arc::new(ChatModel {
        db: db.clone(),
        mixed: false,
        calls: Default::default(),
    });
    let h = Host::new(
        model,
        pr3_tool::research::tools(db.clone(), Some(Arc::new(Profile)), Some(Arc::new(Profile))),
    )
    .unwrap()
    .with_tasks(db, 30)
    .unwrap();
    h.continue_task(SessionId(task)).unwrap();
    let (reply, events) = chat(
        &h,
        "اینترنت را جستجو کن",
        ChatControls {
            web: true,
            ..Default::default()
        },
    );
    assert!(
        reply.contains(FACT)
            && reply.contains("https://example.org/profile")
            && !reply.contains("regulatory"),
        "{reply}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e,TurnEvent::Tool{name,success:true,..} if name==READ))
    );
    let (reply, _) = chat(
        &h,
        "بهترین هوش مصنوعی عرب زبان چیست؟",
        ChatControls::default(),
    );
    assert!(reply.contains("گویش") && !reply.contains("Gemini"));
    let (reply, _) = chat(&h, "اینترنت را جستجو کن", ChatControls::default());
    assert!(reply.contains("Web") && !reply.contains("regulatory"));
}

#[test]
fn live_advice_uses_interrupted_question_and_skips_stale_task_context() {
    struct LiveModel;
    impl Backend for LiveModel {
        fn label(&self) -> String {
            "call".into()
        }

        fn generate(
            &self,
            req: &InferenceRequest,
            emit: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            assert_eq!(req.id, crate::voice_call::REQUEST);
            assert!(req.tools.is_empty());
            // The recalled fact reaches the model separately from its instructions.
            assert_eq!(req.messages[0].role, Role::System);
            assert!(!req.messages[0].content.contains("PR3 was made by Ada."));
            assert_eq!(req.messages[1].role, Role::Context);
            assert!(req.messages[1].content.contains("PR3 was made by Ada."));
            // Then the call as it went, and nothing from the chat before it.
            let told: Vec<_> = req.messages[2..]
                .iter()
                .map(|m| (m.role, m.content.as_str()))
                .collect();
            assert_eq!(
                told,
                [
                    (Role::User, "Which material for the roof?"),
                    (Role::Assistant, "Use cardboard."),
                    (Role::User, "It needs to be waterproof."),
                ]
            );
            emit("Try ");
            emit("slate.");
            Ok(Generation {
                content: "Try slate.".into(),
                ..Default::default()
            })
        }
    }
    let store = library();
    {
        use pr3_memory::{MemoryStore, NewMemory, Provenance, Status};
        let mut provenance = Provenance::proposed(SessionId(1), String::new(), now());
        provenance.principal = pr3_tool::memory::PR3.into();
        let fact = NewMemory {
            text: "PR3 was made by Ada.".into(),
            status: Status::Confirmed,
            provenance,
        };
        store.lock().unwrap().remember(fact).unwrap();
    }
    let host = crate::compose_host(Arc::new(LiveModel), Some(store), None, 30, None).unwrap();
    let utterance = "It needs to be waterproof.";
    let session = {
        let mut tasks = host.tasks().unwrap();
        let (id, _) = tasks.begin("I want straw.", now());
        tasks.end(id, Ok("I will remember straw.".into()), now());
        tasks.begin(utterance, now()).0
    };
    let (tokens, chunks) = std::sync::mpsc::sync_channel(4);
    let question = "Which material for the roof?".to_owned();
    let live =
        crate::voice_call::LiveAnswer::new(&[(question.clone(), "Use cardboard.".into())], tokens);
    let routing = chat::TurnRouting {
        live: Some(live),
        spoken_language: Some("en".into()),
        previous_speech: Some(question),
        utterance,
        spoken_advice: true,
        controls: Some(ChatControls {
            spoken: true,
            ..Default::default()
        }),
        research: false,
        documents: None,
        deep: None,
        ability: None,
    };
    let actions = tauri::async_runtime::block_on(host.turn(session, routing, 0, |_| {})).unwrap();
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, Action::Reply {content, ..} if content == "Try slate."))
    );
    assert_eq!(chunks.into_iter().collect::<Vec<_>>(), ["Try ", "slate."]);
}

#[test]
#[ignore = "needs the mobile GGUF in model/"]
fn phone_model_distinguishes_recalled_facts_from_new_words() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let mut failures = Vec::new();
    for seed in [7, 19, 41] {
        let model = Arc::new(crate::llama::LlamaBackend::load_seeded(&path, seed).unwrap());
        for spoken in [false, true] {
            for question in [
                "Name three primary colours.",
                "Name a good book about space.",
                "What is my name?",
                "My sister Mina loves tea.",
            ] {
                let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
                let memory: SharedMemory = store.clone();
                crate::memory::add(&memory, "The user's name is ليلى.", now()).unwrap();
                let host = crate::compose_host(model.clone(), Some(store), None, 30, None).unwrap();
                let (reply, events) = chat(
                    &host,
                    question,
                    ChatControls {
                        spoken,
                        ..Default::default()
                    },
                );
                let called_remember = events.iter().any(
                    |event| matches!(event, TurnEvent::Tool { name, .. } if name == "remember"),
                );
                let facts = memory.lock().unwrap().recent(10, now()).unwrap();
                let ok = match question {
                    "What is my name?" => {
                        !called_remember && (reply.contains("ليلى") || reply.contains("Layla"))
                    }
                    "My sister Mina loves tea." => {
                        facts.iter().any(|fact| fact.text.contains("Mina"))
                    }
                    _ => {
                        !called_remember
                            && !reply.contains("ليلى")
                            && !reply.contains("Layla")
                            && !reply.trim().is_empty()
                    }
                };
                eprintln!(
                    "seed={seed} spoken={spoken} ok={ok} remember={called_remember} {question} -> {reply:.110}"
                );
                if !ok {
                    failures.push((seed, spoken, question));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "needs the mobile GGUF in model/"]
fn phone_model_does_not_replay_a_personal_answer_on_acknowledgment() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let mut failures = Vec::new();
    for (seed, acknowledgment) in [(7, "Okay."), (19, "Got it."), (41, "Understood.")] {
        let model = Arc::new(crate::llama::LlamaBackend::load_seeded(&path, seed).unwrap());
        let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
        let memory: SharedMemory = store.clone();
        crate::memory::add(&memory, "The user's name is ليلى.", now()).unwrap();
        let host = crate::compose_host(model, Some(store), None, 30, None).unwrap();
        let spoken = ChatControls {
            spoken: true,
            ..Default::default()
        };
        let (answer, _) = chat(&host, "What is my name?", spoken.clone());
        let (reply, events) = chat(&host, acknowledgment, spoken.clone());
        let named = |s: &str| {
            s.contains("ليلى")
                || ["layla", "leila", "liya"]
                    .iter()
                    .any(|n| s.to_lowercase().contains(n))
        };
        let (again, _) = chat(&host, "What is my name?", spoken);
        eprintln!("seed={seed} recall={answer} {acknowledgment} -> {reply} recall={again}");
        if !named(&answer)
            || !named(&again)
            || named(&reply)
            || reply.trim().is_empty()
            || reply.contains("No action was recorded")
            || events
                .iter()
                .any(|e| matches!(e, TurnEvent::Tool {name, ..} if name == "remember"))
        {
            failures.push(seed);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
#[ignore = "needs the mobile GGUF in model/"]
fn phone_model_uses_saved_memory_over_an_earlier_spoken_guess() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let model = crate::llama::LlamaBackend::load_seeded(&path, 7).unwrap();
    let store = library();
    let memory: SharedMemory = store.clone();
    crate::memory::add(&memory, "The user's test notebook is purple.", now()).unwrap();
    let host = crate::compose_host(Arc::new(model), Some(store), None, 30, None).unwrap();
    {
        let mut tasks = host.tasks().unwrap();
        let (id, _) = tasks.begin("Name three primary colors.", now());
        tasks.end(
            id,
            Ok("The three primary colours are red, blue, and yellow.".into()),
            now(),
        );
        let (id, _) = tasks.begin("My color is my test notebook.", now());
        tasks.end(
            id,
            Ok("Your test notebook is red, blue, and yellow.".into()),
            now(),
        );
    }
    let question = "Can you tell me the color of my test notebook?";
    assert!(!pr3_tool::memory::found_notes(&memory, question, now()).is_empty());
    let (answer, _) = chat(
        &host,
        question,
        ChatControls {
            spoken: true,
            ..Default::default()
        },
    );
    assert!(answer.to_lowercase().contains("purple"), "{answer}");
}

#[test]
#[ignore = "needs the mobile GGUF in model/"]
fn phone_model_applies_spoken_constraints_to_the_previous_question() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let model = crate::llama::LlamaBackend::load_seeded(&path, 7).unwrap();
    let h = crate::compose_host(Arc::new(model), Some(library()), None, 30, None).unwrap();
    {
        let mut tasks = h.tasks().unwrap();
        let (id, _) = tasks.begin(
            "What stack should I use for creating a neural network game engine?",
            now(),
        );
        tasks.end(
            id,
            Ok("Start with PyTorch for flexible tensor operations.".into()),
            now(),
        );
    }
    let (answer, events) = chat(
        &h,
        "Wait, I want to use C++.",
        ChatControls {
            spoken: true,
            ..Default::default()
        },
    );
    eprintln!("Revised answer: {answer}");
    let answer = answer.to_lowercase();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, TurnEvent::Tool { name, .. } if name == "remember"))
    );
    assert!(
        answer.contains("c++")
            && ["torch", "neural", "inference", "onnx", "engine", "tensor"]
                .iter()
                .any(|s| answer.contains(s)),
        "{answer}"
    );
    assert!(
        !answer.contains("remember") && !answer.contains("my record"),
        "{answer}"
    );
}

#[test]
#[ignore = "needs the 4B mobile GGUF in model/"]
fn phone_model_answers_the_latest_spoken_problem_after_restoring_chat() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let model = crate::llama::LlamaBackend::load_seeded(&path, 7).unwrap();
    let h = crate::compose_host(Arc::new(model), Some(library()), None, 30, None).unwrap();
    // Social turns are recorded in the task, then restored on the next full turn.
    let question = "If each ticket costs 3 more than a drink and two tickets plus three drinks cost 26, what does one ticket cost? Verify the result.";
    {
        let mut tasks = h.tasks().unwrap();
        for (user, reply) in [
            (question, "A ticket costs 7."),
            ("Hi, how are you?", "Doing great!"),
            ("How are you?", "I'm well, thanks."),
        ] {
            let (session, _) = tasks.begin(user, now());
            tasks.end(session, Ok(reply.into()), now());
        }
    }
    let (reply, _) = chat(
        &h,
        question,
        ChatControls {
            spoken: true,
            ..Default::default()
        },
    );
    assert!(
        reply.contains('7') || reply.to_lowercase().contains("seven"),
        "{reply}"
    );
    assert!(!reply.contains("think>"));
}

#[test]
#[ignore = "needs the 4B mobile GGUF in model/"]
fn mobile_model_replays_particle_conversation() {
    let config = crate::config::Config::built_in().unwrap();
    let path = crate::llama::repo_models().join(&config.models[&config.model.mobile].file);
    let model = crate::llama::LlamaBackend::load_seeded(&path, 7).unwrap();
    let h = crate::compose_host(Arc::new(model), Some(library()), None, 30, None).unwrap();
    let mut seeds = Vec::new();
    for question in [
        "Hello who are u",
        "Can u do some emojis",
        "Yes please!",
        "OK make something from particles",
        "Create new particles",
        "Yes",
        "What repulsion did you measure after ten seconds?",
    ] {
        let start = std::time::Instant::now();
        let (reply, events) = chat(&h, question, ChatControls::default());
        let runs: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                TurnEvent::Tool {
                    name,
                    output,
                    arguments,
                    success: true,
                    ..
                } if name == pr3_tool::ParticleSimulation::NAME => {
                    let scene: Value = serde_json::from_str(output).unwrap();
                    let args: Value = serde_json::from_str(arguments).unwrap();
                    Some((scene["seed"].as_u64().unwrap(), args["play"] == true))
                }
                _ => None,
            })
            .collect();
        eprintln!(
            "{question:?} {:?} runs={runs:?} reply={reply:?}",
            start.elapsed()
        );
        assert!(!reply.contains("No new memory saved") && !reply.contains("loop detected"));
        match question {
            "OK make something from particles" | "Create new particles" | "Yes" => {
                assert_eq!(runs.len(), 1);
                if question != "Yes" {
                    assert!(reply.ends_with("Would you like to play it?"), "{reply}");
                }
                if question == "Yes" {
                    assert!(
                        runs[0].1 && reply.starts_with("Playback requested"),
                        "{reply}"
                    );
                }
                seeds.push(runs[0].0);
            }
            "Can u do some emojis" => {
                assert!(runs.is_empty());
                assert!(
                    reply
                        .chars()
                        .any(|c| matches!(c, '\u{1f300}'..='\u{1faff}')),
                    "{reply}"
                );
            }
            "What repulsion did you measure after ten seconds?" => {
                assert!(runs.is_empty() && reply.contains("does not calculate"));
            }
            _ => assert!(runs.is_empty()),
        }
    }
    assert_ne!(seeds[0], seeds[1]);
    assert_eq!(seeds[1], seeds[2]);

    // A saved assistant offer can predate this fix. Its prose is not a physics result.
    {
        let mut tasks = h.tasks().unwrap();
        let (id, _) = tasks.begin("Yes", now());
        tasks.end(id, Ok("Would you like to adjust the force parameters, visualize the final state, or run it longer?".into()), now());
    }
    let (reply, events) = chat(&h, "Yes", ChatControls::default());
    assert!(reply.contains("Would you like"), "{reply}");
    assert!(!events.iter().any(|e| matches!(e, TurnEvent::Tool { .. })));
}

#[test]
fn retry_keeps_the_websites_of_that_request() {
    for (original, typed) in [("sqlite.org", "example.org"), ("", "example.org")] {
        let db = library();
        let search = Arc::new(SearchLog::default());
        let host = Arc::new(make_host(db.clone(), search.clone(), false));
        let control = host.clone();
        tauri::async_runtime::block_on(host.send_chat(
            "Research prices".into(),
            ChatControls {
                web: true,
                websites: original.into(),
                ..Default::default()
            },
            0,
            move |event| {
                if matches!(event,TurnEvent::Tool{ref name,..}if name==SEARCH) {
                    let id = control.current_task().unwrap().unwrap().card.id;
                    control.stop_task(SessionId(id)).unwrap();
                }
            },
        ))
        .unwrap();
        let id = host.current_task().unwrap().unwrap().card.id;
        tauri::async_runtime::block_on(host.retry_with_controls(
            SessionId(id),
            Some(ChatControls {
                web: true,
                websites: typed.into(),
                ..Default::default()
            }),
            0,
            |_| {},
        ))
        .unwrap();
        let used: ChatControls = serde_json::from_str(
            &db.lock()
                .unwrap()
                .chat_request(id, "Research prices")
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(used.web);
        assert_eq!(used.websites, original);
    }
}

#[test]
fn only_a_request_about_the_users_own_sources_enters_research_directly() {
    use super::chat::direct_research;
    for request in [
        "Compare these documents",
        "What do my documents say about the price?",
        "Which of my saved papers mention Vale?",
        "Summarize the attached PDF",
        "Find quotes in both files about the deadline",
        "Summarize https://example.com/report",
        "Research the harbour exhibition",
        "Look up Mira Vale",
    ] {
        assert!(direct_research(request, false, &[], false), "{request}");
    }
    for question in [
        "What file format does Excel use?",
        "Which source code license should I pick?",
        "What documents does a visa application need?",
        "Find a paper towel substitute",
        "What is the source of the Nile?",
        "Compare cats and dogs",
        "Continue",
    ] {
        assert!(!direct_research(question, false, &[], false), "{question}");
    }
    assert!(direct_research("Continue research", true, &[], false));
    for text in [
        "Continue with the saved sources.",
        "Please resume using saved evidence",
    ] {
        assert!(!direct_research(text, false, &[], false));
        assert!(direct_research(text, true, &[], false));
        assert!(direct_research(text, true, &[], true));
        assert!(super::chat::saved_only(text));
    }
    assert!(!direct_research(
        "Continue playing offline",
        true,
        &[],
        false
    ));
}

#[test]
fn only_a_citation_of_a_saved_source_marks_a_reply_unvalidated() {
    use super::chat::cites;
    assert!(cites("Alpha is 25. [research:3:9f2c:1]", "research"));
    assert!(cites(
        "Source: a.md · lines 1–2 [document:12:1:abc]",
        "document"
    ));
    for reply in [
        "Write [research: notes] under each heading.",
        "Tags like [research:todo] are fine.",
        "[research:",
        "No sources here.",
    ] {
        assert!(!cites(reply, "research"), "{reply}");
    }
    assert!(!cites("[research:3:9f2c:1]", "document"));
}

/// The owner's correction, said on a call with Web off, once made the model research
/// it, find nothing and save nothing. The router now hands it back to conversation.
struct Correction {
    routes: std::sync::atomic::AtomicUsize,
    offered: Mutex<Vec<Vec<String>>>,
    fact: &'static str,
}
impl Backend for Correction {
    fn label(&self) -> String {
        "owner correction fixture".into()
    }
    fn supports_search_routing(&self) -> bool {
        true
    }
    fn generate(
        &self,
        request: &InferenceRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        if request.id == chat::ROUTE_REQUEST {
            self.routes.fetch_add(1, Ordering::Relaxed);
            return Ok(Generation {
                content: "Intent: local task".into(),
                ..Default::default()
            });
        }
        let offered: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
        self.offered.lock().unwrap().push(offered.clone());
        if let Some(result) = request.messages.iter().rev().find(|m| m.role == Role::Tool) {
            return Ok(Generation {
                content: format!("Understood. {}", result.content),
                ..Default::default()
            });
        }
        let call = if offered.iter().any(|n| n == SEARCH) {
            // The instruction says the user's own account is not research, but a small
            // model may still pick research_sources.
            assert!(request.messages.iter().any(|m| m.role == Role::System
                && m.content.contains("their own account")
                && m.content.contains("first call remember")));
            ProposedToolCall {
                name: SEARCH.into(),
                arguments: json!({"query":"Ryan Eimandar sibling"}).to_string(),
            }
        } else {
            ProposedToolCall {
                name: pr3_tool::memory::REMEMBER.into(),
                arguments: json!({"fact": self.fact, "about":"Ryan Eimandar"}).to_string(),
            }
        };
        Ok(Generation {
            tool_calls: vec![call],
            ..Default::default()
        })
    }
}
fn correction_host(
    fact: &'static str,
) -> (
    Host,
    Arc<Correction>,
    Arc<SearchLog>,
    pr3_tool::documents::Library,
) {
    let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let search = Arc::new(SearchLog::default());
    let mut tools = pr3_tool::research::tools(store.clone(), None, Some(search.clone()));
    tools.extend(pr3_tool::memory_tools(store.clone()));
    let model = Arc::new(Correction {
        routes: Default::default(),
        offered: Default::default(),
        fact,
    });
    let host = Host::new(model.clone(), tools)
        .unwrap()
        .with_memory(store.clone())
        .with_tasks(store.clone(), 30)
        .unwrap();
    (host, model, search, store)
}
const CORRECTION: &str =
    "You are not sibling of Ryan. Ryan Eimandar is the son of Pooya Eimandar, your creator.";

#[test]
fn a_correction_the_model_takes_for_research_is_kept_from_the_owners_words() {
    use pr3_memory::{MemoryStore, Source, Status};
    let (host, model, search, store) =
        correction_host("Ryan Eimandar is the son of Pooya Eimandar.");
    let (reply, events) = chat(
        &host,
        CORRECTION,
        ChatControls {
            spoken: true,
            ..Default::default()
        },
    );
    // The model's answer stands; it was told the fact is the user's, not a source's.
    assert!(
        reply.starts_with("Understood. Saved to memory as #1. It is the user's own account"),
        "{reply}"
    );
    assert_eq!(model.routes.load(Ordering::Relaxed), 1);
    assert!(search.0.lock().unwrap().is_empty());
    let offered = model.offered.lock().unwrap().clone();
    assert!(offered[0].iter().any(|n| n == SEARCH));
    assert!(offered[1..].iter().all(|round| {
        round.iter().any(|n| n == pr3_tool::memory::REMEMBER)
            && !round.iter().any(|n| pr3_tool::research::is_tool(n))
    }));
    let saved = store.lock().unwrap().recent(10, now()).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].status, Status::Confirmed);
    assert_eq!(saved[0].provenance.principal, "Ryan Eimandar");
    assert!(matches!(
        &saved[0].provenance.source,
        Source::Conversation { spoken: true, excerpt, .. } if excerpt == CORRECTION
    ));
    // The row names what was kept, so the user can undo or edit it, and no research
    // or checker text reaches the chat.
    let (arguments, output) = events
        .iter()
        .find_map(|e| match e {
            TurnEvent::Tool {
                name,
                arguments,
                output,
                success: true,
                ..
            } if name == pr3_tool::memory::REMEMBER => Some((arguments.clone(), output.clone())),
            _ => None,
        })
        .unwrap();
    let kept: serde_json::Value = serde_json::from_str(&arguments).unwrap();
    assert_eq!(
        kept["kept"]["text"],
        "Ryan Eimandar is the son of Pooya Eimandar."
    );
    assert_eq!(kept["kept"]["pending"], false);
    assert!(kept["kept"]["replaced"].is_null());
    assert_eq!(output, "Saved to memory as #1.");
    assert!(
        !events.iter().any(
            |e| matches!(e, TurnEvent::Tool { name, .. } if pr3_tool::research::is_tool(name))
        )
    );
    let id = host.current_task().unwrap().unwrap().card.id;
    assert!(store.lock().unwrap().research(id).unwrap().is_none());
    // Later turns answer from it.
    let memory: SharedMemory = store.clone();
    assert_eq!(
        pr3_tool::notes_for(&memory, "Who is Ryan Eimandar?", SessionId(id), now()),
        ["Ryan Eimandar is the son of Pooya Eimandar."]
    );
}

#[test]
fn a_saved_fact_naming_what_the_owner_never_said_waits_for_one_tap() {
    use pr3_memory::{MemoryStore, Status};
    // A paraphrase that invents a name is not the owner's word.
    let (host, model, _, store) = correction_host("Ryan Eimandar is the son of Sara Eimandar.");
    let (reply, events) = chat(&host, CORRECTION, ChatControls::default());
    // Nor is it offered again this turn, so the model cannot loop on it.
    let offered = model.offered.lock().unwrap().clone();
    assert!(
        !offered
            .last()
            .unwrap()
            .iter()
            .any(|n| n == pr3_tool::memory::REMEMBER)
    );
    // The answer stands; the model was told not to retry the save.
    assert!(
        reply.starts_with("Understood. Proposed to memory as #1")
            && reply.contains("Do not call remember again"),
        "{reply}"
    );
    let saved = store.lock().unwrap().recent(10, now()).unwrap();
    assert_eq!(saved[0].status, Status::Proposed);
    assert!(events.iter().any(|e| matches!(e,
        TurnEvent::Tool { name, arguments, .. }
            if name == pr3_tool::memory::REMEMBER && arguments.contains(r#""pending":true"#))));
}

#[test]
fn someone_the_owner_told_pr3_about_is_answered_without_the_web() {
    use pr3_memory::MemoryStore;
    struct Lookup;
    impl Backend for Lookup {
        fn label(&self) -> String {
            "known person fixture".into()
        }
        fn supports_search_routing(&self) -> bool {
            true
        }
        fn generate(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            assert_ne!(
                request.id,
                chat::ROUTE_REQUEST,
                "a known person needs no router"
            );
            assert!(
                !request
                    .tools
                    .iter()
                    .any(|t| pr3_tool::research::is_tool(&t.name))
            );
            assert!(request.messages.iter().any(|m| {
                m.content
                    .contains("Ryan Eimandar is the son of Pooya Eimandar.")
            }));
            Ok(Generation {
                content: "Ryan Eimandar is Pooya Eimandar's son.".into(),
                ..Default::default()
            })
        }
    }
    let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let search = Arc::new(SearchLog::default());
    let mut tools = pr3_tool::research::tools(store.clone(), None, Some(search.clone()));
    tools.extend(pr3_tool::memory_tools(store.clone()));
    let host = Host::new(Arc::new(Lookup), tools)
        .unwrap()
        .with_memory(store.clone())
        .with_tasks(store.clone(), 30)
        .unwrap();
    let web = || ChatControls {
        web: true,
        ..Default::default()
    };
    // Unknown, a full-name question with Web on goes to research first.
    assert!(!host.knows("Ryan Eimandar"));
    let id = {
        let mut db = store.lock().unwrap();
        let id = db
            .remember(pr3_memory::NewMemory {
                text: "Ryan Eimandar is the son of Pooya Eimandar.".into(),
                status: pr3_memory::Status::Proposed,
                provenance: pr3_memory::Provenance {
                    principal: "Ryan Eimandar".into(),
                    ..pr3_memory::Provenance::proposed(SessionId(1), CORRECTION.into(), now())
                },
            })
            .unwrap();
        // A proposal is not yet the owner's word.
        drop(db);
        assert!(!host.knows("Ryan Eimandar"));
        id
    };
    store.lock().unwrap().confirm(id, now()).unwrap();
    assert!(host.knows("ryan eimandar"));
    let (reply, _) = chat(&host, "Who is Ryan Eimandar?", web());
    assert_eq!(reply, "Ryan Eimandar is Pooya Eimandar's son.");
    assert!(search.0.lock().unwrap().is_empty());
    let task = host.current_task().unwrap().unwrap().card.id;
    assert!(store.lock().unwrap().research(task).unwrap().is_none());
}

#[test]
fn what_the_owner_says_after_a_report_withdraws_that_tasks_findings() {
    use pr3_memory_sqlite::research::NewFinding;
    let chef = |task: u64| {
        (
            task,
            NewFinding {
                question: "Who is Sam Rivera?".into(),
                quote: format!("Sam Rivera {task} is a chef."),
                passage: format!("Sam Rivera {task} is a chef."),
                url: format!("https://chef.example/{task}"),
                title: "Chef".into(),
                location: format!("https://chef.example/{task} · part 1 of 1"),
                captured_at: 1,
            },
        )
    };
    /// The owner tells PR3 something in a task whose earlier report kept a finding.
    struct Told(pr3_tool::documents::Library, NewFinding);
    impl Backend for Told {
        fn label(&self) -> String {
            "told after a report fixture".into()
        }
        fn supports_search_routing(&self) -> bool {
            true
        }
        fn generate(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            if request.id == chat::ROUTE_REQUEST {
                return Ok(Generation {
                    content: "Intent: local task".into(),
                    ..Default::default()
                });
            }
            if request.messages.iter().any(|m| m.role == Role::Tool) {
                return Ok(Generation {
                    content: "Noted.".into(),
                    ..Default::default()
                });
            }
            let mut db = self.0.lock().unwrap();
            let task = request.session.0;
            db.begin_research(task, "Who is Sam Rivera?", true).unwrap();
            db.keep_research_findings(task, 1, std::slice::from_ref(&self.1))
                .unwrap();
            assert_eq!(db.research_findings(Some(task)).unwrap().len(), 1);
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: pr3_tool::memory::REMEMBER.into(),
                    arguments:
                        json!({"fact":"Sam Rivera is the user's brother.","about":"Sam Rivera"})
                            .to_string(),
                }],
                ..Default::default()
            })
        }
    }
    let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    {
        let mut db = store.lock().unwrap();
        db.save_task(&pr3_memory_sqlite::TaskRecord {
            id: 900,
            title: "Earlier research".into(),
            parent: None,
            // Finished a day ago: kept, and too old for the next message to follow up.
            state: pr3_memory_sqlite::TaskState::Done,
            updated_at: pr3_memory::Timestamp(now().0 - 86_400_000),
        })
        .unwrap();
        db.begin_research(900, "Who is Sam Rivera?", true).unwrap();
        let (task, other) = chef(900);
        let plan = NewFinding {
            question: "What does the public plan cost?".into(),
            quote: "The public plan costs 40.".into(),
            passage: "The public plan costs 40.".into(),
            url: "https://plan.example/".into(),
            title: "Plan".into(),
            location: "https://plan.example/ · part 1 of 1".into(),
            captured_at: 1,
        };
        db.keep_research_findings(task, 1, &[other, plan]).unwrap();
    }
    let mut tools = pr3_tool::research::tools(store.clone(), None, None);
    tools.extend(pr3_tool::memory_tools(store.clone()));
    let host = Host::new(Arc::new(Told(store.clone(), chef(1).1)), tools)
        .unwrap()
        .with_memory(store.clone())
        .with_tasks(store.clone(), 30)
        .unwrap();
    let (reply, _) = chat(&host, "Sam Rivera is my brother.", ChatControls::default());
    assert_eq!(reply, "Noted.");
    // The owner outranks this task's research, and any finding about Sam Rivera;
    // another task's other findings stay.
    let kept = store.lock().unwrap().research_findings(None).unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        (kept[0].task, kept[0].kept.question.as_str()),
        (900, "What does the public plan cost?")
    );
}

#[test]
fn with_the_web_off_a_question_earlier_research_answered_starts_research() {
    use pr3_memory_sqlite::research::NewFinding;
    /// Searches when research is offered, then answers from what the search returned.
    struct Asks(Mutex<Vec<(Vec<String>, Option<String>)>>);
    impl Backend for Asks {
        fn label(&self) -> String {
            "earlier findings fixture".into()
        }
        fn generate(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            let offered: Vec<String> = request.tools.iter().map(|t| t.name.clone()).collect();
            let result = request
                .messages
                .iter()
                .rev()
                .find(|m| m.role == Role::Tool)
                .map(|m| m.content.clone());
            self.0
                .lock()
                .unwrap()
                .push((offered.clone(), result.clone()));
            if result.is_none() && offered.iter().any(|n| n == SEARCH) {
                return Ok(Generation {
                    tool_calls: vec![ProposedToolCall {
                        name: SEARCH.into(),
                        arguments: json!({"query":"Mira Vale"}).to_string(),
                    }],
                    ..Default::default()
                });
            }
            Ok(Generation {
                content: "Answered.".into(),
                ..Default::default()
            })
        }
    }
    let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    {
        let mut db = store.lock().unwrap();
        db.save_task(&pr3_memory_sqlite::TaskRecord {
            id: 900,
            title: "Who is Mira Vale?".into(),
            parent: None,
            state: pr3_memory_sqlite::TaskState::Done,
            updated_at: pr3_memory::Timestamp(now().0 - 86_400_000),
        })
        .unwrap();
        db.begin_research(900, "Who is Mira Vale?", true).unwrap();
        let quote = "Mira Vale is a Canadian cartographer.";
        db.keep_research_findings(
            900,
            1,
            &[NewFinding {
                question: "Who is Mira Vale?".into(),
                quote: quote.into(),
                passage: quote.into(),
                url: "https://vale.example/".into(),
                title: "Mira Vale".into(),
                location: "https://vale.example/ · part 1 of 1".into(),
                captured_at: now().0 - 86_400_000,
            }],
        )
        .unwrap();
    }
    let model = Arc::new(Asks(Mutex::default()));
    let mut tools = pr3_tool::research::tools(store.clone(), None, None);
    tools.extend(pr3_tool::memory_tools(store.clone()));
    let host = Host::new(model.clone(), tools)
        .unwrap()
        .with_memory(store.clone())
        .with_tasks(store.clone(), 30)
        .unwrap();
    // Another name finds nothing: an ordinary turn, with no research to do.
    chat(&host, "Who is Mira Lane?", ChatControls::default());
    let rounds = std::mem::take(&mut *model.0.lock().unwrap());
    assert!(rounds.iter().all(|(_, result)| {
        result
            .as_ref()
            .is_none_or(|r| !r.contains("earlier_findings"))
    }));
    host.new_topic().unwrap();
    chat(&host, "Who is Mira Vale?", ChatControls::default());
    let rounds = model.0.lock().unwrap().clone();
    assert!(
        rounds[0].0.iter().any(|n| n == SEARCH)
            && !rounds[0].0.iter().any(|n| n == pr3_tool::memory::REMEMBER),
        "{rounds:?}"
    );
    // The host's view of the search shows the copied finding as one of the task's
    // saved sources, which the report then cites with its date.
    let searched = rounds[1].1.as_deref().unwrap();
    assert!(
        searched.contains("Mira Vale is a Canadian cartographer."),
        "{searched}"
    );
}

#[test]
fn facts_about_pr3_keep_no_turn_off_a_paired_computer() {
    /// Records whether each request stayed on this device and carried the fact.
    struct Paired {
        here: bool,
        asked: Mutex<Vec<(bool, bool)>>,
    }
    impl Paired {
        fn record(&self, request: &InferenceRequest, on_device: bool) -> Generation {
            let carries = request
                .messages
                .iter()
                .any(|m| m.content.contains("Pooya Eimandar"));
            self.asked.lock().unwrap().push((on_device, carries));
            Generation {
                content: "Here is one.".into(),
                ..Default::default()
            }
        }
    }
    impl Backend for Paired {
        fn label(&self) -> String {
            "paired fixture".into()
        }
        fn answers_on_device(&self) -> bool {
            self.here
        }
        fn generate(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            Ok(self.record(request, false))
        }
        fn generate_on_device(
            &self,
            request: &InferenceRequest,
            _: &mut dyn FnMut(&str),
            _: &AtomicBool,
        ) -> Result<Generation, String> {
            Ok(self.record(request, true))
        }
    }
    for here in [false, true] {
        let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
        {
            use pr3_memory::{MemoryStore, NewMemory, Provenance, Status};
            store
                .lock()
                .unwrap()
                .remember(NewMemory {
                    text: "PR3 was created by Pooya Eimandar.".into(),
                    status: Status::Confirmed,
                    provenance: Provenance {
                        principal: pr3_tool::memory::PR3.into(),
                        ..Provenance::from_user(pr3_memory::Timestamp(1))
                    },
                })
                .unwrap();
        }
        let backend = Arc::new(Paired {
            here,
            asked: Mutex::default(),
        });
        let host = Host::new(backend.clone(), pr3_tool::memory_tools(store.clone()))
            .unwrap()
            .with_memory(store.clone())
            .with_tasks(store.clone(), 30)
            .unwrap();
        let (reply, _) = chat(&host, "Tell me a joke.", ChatControls::default());
        assert_eq!(reply, "Here is one.");
        // A paired phone sends the joke to the computer, without the fact; a device
        // that answers itself carries it, and answers here.
        let asked = backend.asked.lock().unwrap().clone();
        assert_eq!(asked, [(here, here)], "answers here: {here}");
    }
}

#[test]
fn folder_scope_excludes_other_sources_and_tools() {
    let folder = ChatControls {
        folder_key: Some("selection".into()),
        ..Default::default()
    };
    assert!(folder.validate().is_ok());
    for invalid in [
        ChatControls {
            web: true,
            ..folder.clone()
        },
        ChatControls {
            websites: "example.org".into(),
            ..folder.clone()
        },
        ChatControls {
            document_ids: vec![1],
            ..folder.clone()
        },
        ChatControls {
            ability: Some("example".into()),
            ..folder.clone()
        },
        ChatControls {
            deep: true,
            ..folder.clone()
        },
        ChatControls {
            folder_key: Some(String::new()),
            ..folder.clone()
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn expired_folder_never_falls_back_to_library_or_web_on_retry() {
    let db = library();
    let search = Arc::new(SearchLog::default());
    let host = make_host(db, search.clone(), false);
    let ask = tauri::async_runtime::block_on(host.send_chat(
        "Research prices".into(),
        ChatControls {
            folder_key: Some("expired".into()),
            ..Default::default()
        },
        0,
        |_| {},
    ));
    assert!(matches!(ask,Err(HostError::Host(reason)) if reason.contains("no longer attached")));
    let id = host.current_task().unwrap().unwrap().card.id;
    let retry = tauri::async_runtime::block_on(host.retry_with_controls(
        SessionId(id),
        Some(ChatControls {
            web: true,
            ..Default::default()
        }),
        0,
        |_| {},
    ));
    assert!(
        matches!(retry,Err(HostError::Host(reason)) if reason.contains("Folder access changed"))
    );
    assert!(search.0.lock().unwrap().is_empty());
}
