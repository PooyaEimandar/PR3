//! End-to-end tests with real host turns and paired in-memory stores.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)]

use pr3_app_lib::{
    bench::{Backend, Generation, SUMMARY, block_on},
    compose_host,
};
use pr3_core::{Action, InferenceRequest, ProposedToolCall, Role, SessionId};
use pr3_memory::{MemoryStore, NewMemory, Privacy, Provenance, Status, Timestamp as T};
use pr3_memory_sqlite::{Said, SqliteMemory as Db, Summary, TaskRecord, TaskState};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

fn pair() -> (Db, Db) {
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let mut left = Db::open_in_memory().unwrap();
    let mut right = Db::open_in_memory().unwrap();
    left.continuity_init(&a).unwrap();
    right.continuity_init(&b).unwrap();
    left.continuity_pairing(&[b]).unwrap();
    right.continuity_pairing(&[a]).unwrap();
    (left, right)
}

fn sync(left: &mut Db, right: &mut Db) {
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let request = left.continuity_request(&b, T(10)).unwrap();
    let reply = right.continuity_exchange(&a, request, T(10)).unwrap();
    left.continuity_accept(&b, reply, T(10)).unwrap();
}

fn note(text: &str) -> NewMemory {
    NewMemory {
        text: text.into(),
        status: Status::Confirmed,
        provenance: Provenance::from_user(T(1)),
    }
}

fn seed_task(db: &mut Db) -> T {
    let now = T(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64);
    db.save_task(&TaskRecord {
        id: 1,
        title: "Task".into(),
        state: TaskState::Done,
        parent: None,
        updated_at: now,
    })
    .unwrap();
    now
}

#[test]
fn receiving_a_deletion_first_does_not_lock_the_next_local_note() {
    let (mut left, mut right) = pair();
    let id = left.remember(note("Shared once")).unwrap();
    left.continuity_share("memory", id.0, false, T(2)).unwrap();
    left.forget(id, T(3)).unwrap();
    sync(&mut left, &mut right);
    let local = right.remember(note("An unrelated local note")).unwrap();
    right
        .correct(local, "An updated local note", T(11))
        .expect("A newly written local note should be editable");
}

const MARKER: &str = "apricot";
#[derive(Default)]
struct RecallModel {
    saw_marker: Mutex<Vec<bool>>,
}

impl Backend for RecallModel {
    fn label(&self) -> String {
        "recall-test".into()
    }
    fn generate(
        &self,
        r: &InferenceRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        let mut calls = self.saw_marker.lock().unwrap();
        if calls.len() == 1 {
            assert!(
                r.messages
                    .iter()
                    .any(|m| m.role == Role::Tool && m.content.contains(MARKER))
            );
        }
        calls.push(r.messages.iter().any(|m| {
            m.content.contains(MARKER) || m.tool_calls.iter().any(|c| c.arguments.contains(MARKER))
        }));
        if calls.len() == 1 {
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: "recall".into(),
                    arguments: r#"{"query":"orchard"}"#.into(),
                }],
                ..Default::default()
            })
        } else {
            Ok(Generation {
                content: "Done.".into(),
                ..Default::default()
            })
        }
    }
}

fn recall_then_forget() -> (bool, bool) {
    let (mut left, mut right) = pair();
    let mut sensitive = note("The orchard grows apricot trees");
    sensitive.provenance.privacy = Privacy::Sensitive;
    let memory = left.remember(sensitive).unwrap();
    let store = Arc::new(Mutex::new(left));
    let model = Arc::new(RecallModel::default());
    let host = compose_host(model.clone(), Some(store.clone()), None, 365, None).unwrap();
    block_on(host.send_chat("First test".into(), Default::default(), 0, |_| {})).unwrap();
    assert_eq!(
        *model.saw_marker.lock().unwrap(),
        [false, true],
        "Set up a genuine recall result"
    );
    let task = host.current_task().unwrap().unwrap().card.id;
    assert!(
        store
            .lock()
            .unwrap()
            .continuity_share("memory", memory.0, false, T(9))
            .is_err()
    );
    block_on(host.forget_memory(memory.0)).unwrap();
    block_on(host.send_chat("All right".into(), Default::default(), 0, |_| {})).unwrap();
    // Rebuild the host from the persisted task, without a runtime history.
    drop(host);
    let restored = compose_host(model.clone(), Some(store.clone()), None, 365, None).unwrap();
    restored.continue_task(SessionId(task)).unwrap();
    block_on(restored.send_chat("Continue".into(), Default::default(), 0, |_| {})).unwrap();
    let calls = model.saw_marker.lock().unwrap();
    assert_eq!(calls.len(), 4);
    let replayed = calls[2..].iter().any(|&seen| seen);
    let mut left = store.lock().unwrap();
    left.continuity_share("task", task as i64, false, T(10))
        .unwrap();
    sync(&mut left, &mut right);
    let tasks = right.tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    let copied = tasks[0]
        .chat
        .iter()
        .any(|(_, entry)| matches!(entry, Said::Tool { output, .. } if output.contains(MARKER)));
    (replayed, copied)
}

#[test]
fn forget_removes_raw_recall_data_from_future_inference() {
    let (replayed, _) = recall_then_forget();
    assert!(
        !replayed,
        "The next inference still received the forgotten fact as a tool result"
    );
}

#[test]
fn sharing_a_task_does_not_transfer_sensitive_recall_data() {
    let (_, copied) = recall_then_forget();
    assert!(
        !copied,
        "The peer received the sensitive fact as a tool result"
    );
}

#[test]
fn removing_a_local_file_preserves_a_task_based_on_a_peer_file() {
    let (mut left, mut right) = pair();
    let alpha = left
        .import_document("alpha.txt", "First local source")
        .unwrap();
    let beta = right
        .import_document("beta.txt", "Second different source")
        .unwrap();
    assert_eq!(alpha.id, beta.id);
    let source = left
        .document_openings(&[alpha.id])
        .unwrap()
        .remove(0)
        .passage
        .source;
    assert_ne!(
        source,
        right.document_openings(&[beta.id]).unwrap()[0]
            .passage
            .source
    );
    let now = seed_task(&mut left);
    left.add_said(
        1,
        now,
        &Said::Tool {
            name: "search_documents".into(),
            arguments: "{}".into(),
            success: true,
            output: "First local source".into(),
            sources: Some(vec![source]),
        },
    )
    .unwrap();
    left.continuity_share("task", 1, false, now).unwrap();
    sync(&mut left, &mut right);
    let db = Arc::new(Mutex::new(right));
    let host = compose_host(
        Arc::new(RecallModel::default()),
        Some(db.clone()),
        None,
        365,
        None,
    )
    .unwrap();
    assert_eq!(db.lock().unwrap().tasks().unwrap().len(), 1);
    block_on(host.remove_document(&db, beta.id)).unwrap();
    let mut right = db.lock().unwrap();
    sync(&mut left, &mut right);
    assert_eq!(
        (left.tasks().unwrap().len(), right.tasks().unwrap().len()),
        (1, 1),
        "The shared task should survive on both devices"
    );
}

#[derive(Default)]
struct CorrectionModel(AtomicBool);
impl Backend for CorrectionModel {
    fn label(&self) -> String {
        "correction-test".into()
    }
    fn generate_memory_review(
        &self,
        _: &InferenceRequest,
        _: &AtomicBool,
    ) -> Option<Result<Generation, String>> {
        Some(Ok(Generation {
            content: r#"{"matches":[1]}"#.into(),
            ..Default::default()
        }))
    }
    fn generate(
        &self,
        r: &InferenceRequest,
        _: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        if r.id == SUMMARY {
            return Ok(Generation {
                content: "Short summary.".into(),
                ..Default::default()
            });
        }
        if !self.0.swap(true, Ordering::Relaxed) {
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: "remember".into(),
                    arguments: r#"{"fact":"The user lives in Paris."}"#.into(),
                }],
                ..Default::default()
            })
        } else {
            Ok(Generation {
                content: "Got it.".into(),
                ..Default::default()
            })
        }
    }
}

fn run_correction(summarized: bool) {
    let mut db = Db::open_in_memory().unwrap();
    db.remember(note("The user lives in Rome.")).unwrap();
    let now = seed_task(&mut db);
    db.add_said(1, now, &Said::User("Hi".into())).unwrap();
    db.add_said(1, now, &Said::Reply("Hello".into())).unwrap();
    if summarized {
        db.save_summary(
            1,
            &Summary {
                text: "Previously greeted.".into(),
                steps: 2,
            },
        )
        .unwrap();
    }
    let db = Arc::new(Mutex::new(db));
    let host = compose_host(
        Arc::new(CorrectionModel::default()),
        Some(db.clone()),
        None,
        365,
        None,
    )
    .unwrap();
    host.continue_task(SessionId(1)).unwrap();
    let actions =
        block_on(host.send_chat("I live in Paris now.".into(), Default::default(), 0, |_| {}))
            .unwrap();
    let facts = db.lock().unwrap().recent(5, now).unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].text, "The user lives in Paris.");
    assert!(
        actions.iter().any(|a| matches!(a, Action::Reply { .. })),
        "Memory was changed, but the turn did not complete successfully. Actual actions {actions:?}"
    );
}

#[test]
fn correction_without_summary_control() {
    run_correction(false);
}

#[test]
fn correction_with_a_summary_completes_the_turn() {
    run_correction(true);
}
