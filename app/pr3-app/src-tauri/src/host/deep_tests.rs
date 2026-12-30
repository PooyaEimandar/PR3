//! Deep work through the host (docs RFC-004): the raised limits hold for the turn that
//! asked for them and for no other, its steps show how far they are, and Stop ends it.
use super::chat::ChatControls;
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Calculates something new for `rounds` steps, then answers with how many it got.
struct Digger {
    offers: bool,
    rounds: usize,
    deep: AtomicUsize,
    ordinary: AtomicUsize,
    ended: AtomicUsize,
}

impl Digger {
    fn new(offers: bool, rounds: usize) -> Arc<Self> {
        Arc::new(Self {
            offers,
            rounds,
            deep: AtomicUsize::new(0),
            ordinary: AtomicUsize::new(0),
            ended: AtomicUsize::new(0),
        })
    }

    fn next(&self, request: &InferenceRequest) -> Generation {
        let turn = request
            .messages
            .iter()
            .rposition(|m| m.role == Role::User)
            .unwrap_or(0);
        let done = request
            .messages
            .iter()
            .skip(turn)
            .filter(|m| m.role == Role::Tool)
            .count();
        if done < self.rounds && !request.tools.is_empty() {
            return Generation {
                tool_calls: vec![ProposedToolCall {
                    name: "calculate".into(),
                    arguments: format!(r#"{{"expression":"{done}+1"}}"#),
                }],
                ..Generation::default()
            };
        }
        Generation {
            content: format!("Got {done} results."),
            ..Generation::default()
        }
    }
}

struct Model(Arc<Digger>);

impl Backend for Model {
    fn label(&self) -> String {
        "digger".into()
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        self.0.ordinary.fetch_add(1, Ordering::SeqCst);
        Ok(self.0.next(request))
    }

    fn offers_deep_work(&self) -> bool {
        self.0.offers
    }

    fn generate_deep(
        &self,
        request: &InferenceRequest,
        _: &mut dyn FnMut(&str),
        on_progress: &mut dyn FnMut(Phase, u32, Option<u32>),
        _: Option<Room>,
        cancel: &AtomicBool,
    ) -> Result<Generation, String> {
        self.0.deep.fetch_add(1, Ordering::SeqCst);
        on_progress(Phase::Thinking, 16, Some(8192));
        if cancel.load(Ordering::Acquire) {
            return Err(task::STOPPED.into());
        }
        on_progress(Phase::Writing, 32, None);
        Ok(self.0.next(request))
    }

    fn end_deep_work(&self) {
        self.0.ended.fetch_add(1, Ordering::SeqCst);
    }
}

fn host(digger: &Arc<Digger>) -> Arc<Host> {
    let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let host = Host::new(Arc::new(Model(Arc::clone(digger))), pr3_tool::builtin()).unwrap();
    Arc::new(host.with_tasks(store, 30).unwrap())
}

fn ask(host: &Host, text: &str, controls: ChatControls) -> (String, Vec<TurnEvent>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let actions =
        tauri::async_runtime::block_on(host.send_chat(text.to_string(), controls, 0, move |e| {
            sink.lock().unwrap().push(e)
        }))
        .unwrap();
    let [Action::Reply { content, .. }] = actions.as_slice() else {
        panic!("expected one reply, got {actions:?}");
    };
    let events = events.lock().unwrap().clone();
    (content.clone(), events)
}

fn deep() -> ChatControls {
    ChatControls {
        deep: true,
        ..ChatControls::default()
    }
}

const ASK: &str = "Work through these numbers for me";

#[test]
fn deep_work_takes_more_steps_for_its_own_turn_only() {
    let digger = Digger::new(true, 20);
    let host = host(&digger);
    let session = |host: &Host| host.current_task().unwrap().map(|t| t.card.id);

    let (reply, events) = ask(&host, ASK, deep());
    assert_eq!(reply, "Got 20 results.");
    assert_eq!(digger.deep.load(Ordering::SeqCst), 21);
    assert_eq!(digger.ordinary.load(Ordering::SeqCst), 0);
    assert_eq!(
        digger.ended.load(Ordering::SeqCst),
        1,
        "its memory is freed"
    );
    let steps: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            TurnEvent::Step {
                step,
                phase,
                tokens,
                of,
            } => Some((*step, *phase, *tokens, *of)),
            _ => None,
        })
        .collect();
    assert_eq!(steps.len(), 42);
    assert_eq!(steps[0], (1, Phase::Thinking, 16, Some(8192)));
    assert_eq!(steps[41], (21, Phase::Writing, 32, None));

    // The next message of the same conversation has today's limits again.
    if let Some(id) = session(&host) {
        assert_eq!(
            host.core().unwrap().limits(SessionId(id)),
            Config::default()
        );
    }
    let (reply, events) = ask(&host, "And once more, please", ChatControls::default());
    let rounds = Config::default().max_tool_rounds;
    assert_eq!(reply, format!("Got {rounds} results."));
    assert_eq!(digger.deep.load(Ordering::SeqCst), 21);
    assert_eq!(digger.ended.load(Ordering::SeqCst), 1);
    assert!(!events.iter().any(|e| matches!(e, TurnEvent::Step { .. })));
}

#[test]
fn deep_work_needs_a_model_that_offers_it_and_a_typed_message() {
    let rounds = Config::default().max_tool_rounds;
    for (offers, spoken) in [(false, false), (true, true)] {
        let digger = Digger::new(offers, 20);
        let host = host(&digger);
        assert_eq!(host.offers_deep_work(), offers);
        let (reply, _) = ask(&host, ASK, ChatControls { spoken, ..deep() });
        assert_eq!(reply, format!("Got {rounds} results."), "{offers} {spoken}");
        assert_eq!(digger.deep.load(Ordering::SeqCst), 0);
        assert_eq!(digger.ended.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_long_message_needs_deep_work() {
    let digger = Digger::new(true, 0);
    let host = host(&digger);
    let long = "Sum up this text. ".repeat(2000);
    let send = |controls| {
        tauri::async_runtime::block_on(host.send_chat(long.clone(), controls, 0, |_| {}))
    };
    assert!(send(ChatControls::default()).is_err());
    let actions = send(deep()).unwrap();
    assert!(
        matches!(actions.as_slice(), [Action::Reply { .. }]),
        "{actions:?}"
    );
}

#[test]
fn stop_ends_deep_work_and_gives_back_its_limits_and_memory() {
    let digger = Digger::new(true, 1000);
    let host = host(&digger);
    let control = Arc::clone(&host);
    let task = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&task);
    let result =
        tauri::async_runtime::block_on(host.send_chat(ASK.to_string(), deep(), 0, move |event| {
            match event {
                TurnEvent::Started { task } => *seen.lock().unwrap() = Some(task),
                TurnEvent::Step { step: 3, .. } => {
                    let task = seen.lock().unwrap().unwrap();
                    control.stop_task(SessionId(task)).unwrap();
                }
                _ => {}
            }
        }));
    let stopped = match &result {
        Ok(actions) => !matches!(actions.as_slice(), [Action::Reply { .. }]),
        Err(_) => true,
    };
    assert!(stopped, "{result:?}");
    assert_eq!(digger.deep.load(Ordering::SeqCst), 3);
    assert_eq!(digger.ended.load(Ordering::SeqCst), 1);
    let id = SessionId(task.lock().unwrap().unwrap());
    assert_eq!(host.core().unwrap().limits(id), Config::default());
}
