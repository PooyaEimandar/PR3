use super::chat::ChatControls;
use super::*;
use pr3_tool::research::{ANSWER, READ, SEARCH};
use serde_json::json;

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
        if self.mixed && !r.tools.iter().any(|t| t.name == ANSWER) {
            return Ok(Generation {
                tool_calls: vec![
                    call("get_time", json!({})),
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
fn make_host(db: pr3_tool::documents::Library, search: Arc<SearchLog>, mixed: bool) -> Host {
    let mut tools = pr3_tool::research::tools(db.clone(), None, Some(search));
    tools.push(Box::new(pr3_tool::Clock));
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
    assert!(
        events
            .iter()
            .any(|e| matches!(e,TurnEvent::Tool{name,success:false,..}if name=="get_time"))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e,TurnEvent::Tool{name,success:true,..}if name=="get_time"))
    );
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
fn online_full_name_lookup_spends_one_model_round_on_a_single_matching_page() {
    const QUESTION: &str = "Who is Mira Vale?";
    const FACT: &str = "Mira Vale is an illustrator and author.";
    struct Profiles;
    impl pr3_tool::research::SearchWeb for Profiles {
        fn search(&self, topic: &str) -> Result<Vec<pr3_tool::research::SearchHit>, String> {
            assert_eq!(topic, QUESTION);
            Ok(["Other author", "Mira Vale"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| pr3_tool::research::SearchHit {
                    url: format!("https://example.org/p{i}"),
                    title: name.into(),
                    snippet: "Unverified preview.".into(),
                })
                .collect())
        }
    }
    impl pr3_tool::web::Fetch for Profiles {
        fn fetch(&self, url: &str) -> Result<pr3_tool::web::Fetched, String> {
            assert_eq!(url, "https://example.org/p1");
            Ok(pr3_tool::web::Fetched {
                url: url.into(),
                media_type: "text/plain".into(),
                body: FACT.as_bytes().into(),
            })
        }
    }

    let db = library();
    let model = Arc::new(ChatModel {
        db: db.clone(),
        mixed: false,
        calls: Default::default(),
    });
    let host = Host::new(
        model.clone(),
        pr3_tool::research::tools(
            db.clone(),
            Some(Arc::new(Profiles)),
            Some(Arc::new(Profiles)),
        ),
    )
    .unwrap()
    .with_tasks(db, 30)
    .unwrap();
    let (answer, events) = chat(
        &host,
        QUESTION,
        ChatControls {
            web: true,
            websites: String::new(),
            ..Default::default()
        },
    );
    assert!(
        answer.contains(FACT)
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
