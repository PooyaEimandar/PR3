use super::observe;
use crate::task::{Entry, STOPPED, Tasks};
use pr3_core::{SessionId, Timestamp};
use pr3_memory_sqlite::SqliteMemory;
use std::sync::{Arc, Mutex, atomic::Ordering};

const WHEN: Timestamp = Timestamp(10000);
struct Profile(tempfile::TempDir);
impl Profile {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn open(&self) -> Tasks {
        let db = SqliteMemory::open(&self.0.path().join("tasks.sqlite")).unwrap();
        assert!(db.task_events_intact().unwrap());
        Tasks::load(Arc::new(Mutex::new(db)), 30, WHEN).unwrap()
    }
}
fn messages(tasks: &Tasks, id: SessionId) -> Vec<String> {
    let view = tasks.view(id, WHEN).unwrap();
    observe("restored", &view);
    assert!(!view.running && view.save_error.is_none());
    view.chat
        .into_iter()
        .filter_map(|step| match step.entry {
            Entry::User { text } | Entry::Reply { text } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn killed_while_answering_stays_interrupted() {
    let profile = Profile::new();
    let (id, _) = profile.open().begin("List my saved sources", WHEN);
    for _ in 0..2 {
        let mut tasks = profile.open();
        assert_eq!(tasks.cards(WHEN).len(), 1);
        assert!(tasks.view(id, WHEN).unwrap().interrupted);
        assert!(tasks.retry(id, WHEN).is_err());
        assert_eq!(messages(&tasks, id), ["List my saved sources"]);
    }
}

#[test]
fn stop_then_explicit_retry_only() {
    let profile = Profile::new();
    let mut tasks = profile.open();
    let question = "Compare October and November";
    let (id, _) = tasks.begin(question, WHEN);
    let stop = tasks.cancellation(id).unwrap();
    tasks.stop(id).unwrap();
    assert!(stop.load(Ordering::Acquire));
    assert!(tasks.retry(id, WHEN).is_err());
    tasks.end(id, Err(STOPPED.into()), WHEN);
    drop(tasks);
    let mut tasks = profile.open();
    assert_eq!(messages(&tasks, id), [question]);
    let (text, opened) = tasks.retry(id, WHEN).unwrap();
    assert_eq!(opened.id, id.0);
    assert_eq!(text, question);
    assert!(!tasks.cancellation(id).unwrap().load(Ordering::Acquire));
    assert!(tasks.retry(id, WHEN).is_err());
    tasks.end(id, Ok("November was higher".into()), WHEN);
    drop(tasks);
    let tasks = profile.open();
    assert_eq!(tasks.cards(WHEN).len(), 1);
    assert_eq!(
        messages(&tasks, id),
        [question, question, "November was higher"]
    );
}

#[test]
fn resume_in_original_thread() {
    let profile = Profile::new();
    let mut tasks = profile.open();
    let (id, _) = tasks.begin("Which shelf?", WHEN);
    tasks.end(id, Ok("Top shelf".into()), WHEN);
    drop(tasks);
    let mut tasks = profile.open();
    tasks.continue_task(id, WHEN).unwrap();
    let (next, _) = tasks.begin("Which side?", WHEN);
    assert_eq!(next, id);
    tasks.end(next, Ok("Left".into()), WHEN);
    drop(tasks);
    let tasks = profile.open();
    assert_eq!(tasks.cards(WHEN).len(), 1);
    assert_eq!(
        messages(&tasks, id),
        ["Which shelf?", "Top shelf", "Which side?", "Left"]
    );
}

#[test]
fn unknown_effect_blocks_retry() {
    let profile = Profile::new();
    let mut tasks = profile.open();
    let (id, _) = tasks.begin("Save the reviewed record", WHEN);
    tasks.executing(id, WHEN).unwrap();
    drop(tasks);
    let mut tasks = profile.open();
    let view = tasks.view(id, WHEN).unwrap();
    observe("unknown", &view);
    assert!(!view.running && !view.retryable && !view.waiting);
    assert!(view.card.line.contains("Outcome unknown"));
    assert!(tasks.retry(id, WHEN).is_err());
    assert!(tasks.resume_waiting(id).is_err());
}

#[test]
fn deleted_task_does_not_return() {
    let profile = Profile::new();
    let mut tasks = profile.open();
    let (id, _) = tasks.begin("Discard this partial note", WHEN);
    tasks.end(id, Err(STOPPED.into()), WHEN);
    tasks.new_topic(WHEN).unwrap();
    let (keep, _) = tasks.begin("Keep my draft", WHEN);
    tasks.end(keep, Ok("Draft ready".into()), WHEN);
    tasks.delete(id, WHEN).unwrap();
    drop(tasks);
    let mut tasks = profile.open();
    assert!(tasks.view(id, WHEN).is_none());
    assert!(tasks.retry(id, WHEN).is_err());
    assert_eq!(messages(&tasks, keep), ["Keep my draft", "Draft ready"]);
}

#[test]
fn closed_failure_cannot_resume_implicitly() {
    let profile = Profile::new();
    let mut tasks = profile.open();
    let (id, _) = tasks.begin("Which column is missing?", WHEN);
    tasks.end(id, Err("Device unavailable".into()), WHEN);
    tasks.finish(id, WHEN).unwrap();
    drop(tasks);
    let mut tasks = profile.open();
    assert!(tasks.view(id, WHEN).unwrap().finished);
    assert!(tasks.retry(id, WHEN).is_err());
    assert_ne!(tasks.begin("Another request", WHEN).0, id);
    assert_eq!(messages(&tasks, id), ["Which column is missing?"]);
}
