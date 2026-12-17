use super::*;
use pr3_memory::Timestamp as T;
use pr3_memory_sqlite::{Said, SqliteMemory as Db, TaskRecord, TaskState};
use std::sync::{Arc, Mutex};

fn pair() -> (Db, Db) {
    let (mut owner, mut copy) = (Db::open_in_memory().unwrap(), Db::open_in_memory().unwrap());
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    owner.continuity_init(&a).unwrap();
    copy.continuity_init(&b).unwrap();
    owner.continuity_pairing(&[b]).unwrap();
    copy.continuity_pairing(&[a]).unwrap();
    (owner, copy)
}
fn send(owner: &mut Db, copy: &mut Db, t: u64) {
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let request = owner.continuity_request(&b, T(t)).unwrap();
    let reply = copy.continuity_exchange(&a, request, T(t)).unwrap();
    owner.continuity_accept(&b, reply, T(t)).unwrap();
}
fn task(id: u64, at: u64, parent: Option<u64>) -> TaskRecord {
    TaskRecord {
        id,
        title: "Plan".into(),
        state: TaskState::Done,
        parent,
        updated_at: T(at),
    }
}

fn keep_working(db: Db, id: u64) -> Db {
    let owner = Arc::new(Mutex::new(db));
    let mut tasks = Tasks::load(owner.clone(), 30, T(4)).unwrap();
    // Start a turn during the follow-up window. Its failure leaves it open for Continue.
    let (session, _) = tasks.begin("Add details", T(5));
    assert_eq!(session, SessionId(id));
    tasks.end(session, Err("Interrupted".into()), T(6));
    let later = 20 * DAY_MS;
    tasks.continue_task(session, T(later)).unwrap();
    assert_eq!(tasks.begin("What did we decide?", T(later + 1)).0, session);
    tasks.end(session, Ok("New offline work".into()), T(later + 2));
    drop(tasks);
    let db = Arc::try_unwrap(owner).ok().unwrap().into_inner().unwrap();
    let chats = db.tasks().unwrap();
    assert!(
        matches!(chats[0].chat.last(), Some((_,Said::Reply(text))) if text=="New offline work")
    );
    assert_eq!(chats[0].chat.len(), 6);
    db
}

#[test]
fn auto_expiry_of_offline_read_only_copy_must_not_erase_fresh_owner_edits() {
    let (mut owner, mut copy) = pair();
    owner.save_task(&task(1, 1, None)).unwrap();
    owner
        .add_said(1, T(1), &Said::User("Initial chat".into()))
        .unwrap();
    owner
        .add_said(1, T(1), &Said::Reply("Initial answer".into()))
        .unwrap();
    owner.continuity_share("task", 1, false, T(2)).unwrap();
    send(&mut owner, &mut copy, 3);
    let replica = copy.tasks().unwrap()[0].record.id;
    assert!(copy.continuity_writable("task", replica as i64).is_err());
    owner = keep_working(owner, 1);
    let store = Arc::new(Mutex::new(copy));
    let _startup = Tasks::load(store.clone(), 30, T(31 * DAY_MS)).unwrap();
    assert_eq!(store.lock().unwrap().tasks().unwrap().len(), 1);
    send(&mut owner, &mut store.lock().unwrap(), 31 * DAY_MS + 1);
    let current = owner.tasks().unwrap();
    assert!(
        current
            .iter()
            .any(|t| t.record.id == 1 && t.chat.len() == 6),
        "owner lost fresh changes; {} tasks remain",
        current.len()
    );
}

#[test]
fn expiry_on_the_original_device_after_move_should_not_erase_the_new_owner_edits() {
    let (mut first, mut second) = pair();
    first.save_task(&task(1, 1, None)).unwrap();
    first
        .add_said(1, T(1), &Said::User("Initial chat".into()))
        .unwrap();
    first
        .add_said(1, T(1), &Said::Reply("Initial answer".into()))
        .unwrap();
    first.continuity_share("task", 1, true, T(2)).unwrap();
    send(&mut first, &mut second, 3);
    assert!(first.continuity_writable("task", 1).is_err());
    let id = second.tasks().unwrap()[0].record.id;
    second.continuity_writable("task", id as i64).unwrap();
    second = keep_working(second, id);
    let store = Arc::new(Mutex::new(first));
    let _startup = Tasks::load(store.clone(), 30, T(31 * DAY_MS)).unwrap();
    send(&mut store.lock().unwrap(), &mut second, 31 * DAY_MS + 1);
    let current = second.tasks().unwrap();
    assert!(
        current
            .iter()
            .any(|t| t.record.id == id && t.chat.len() == 6),
        "new owner lost changes after move; {} tasks remain",
        current.len()
    );
}

#[test]
fn reloading_sync_state_should_keep_retention_enabled() {
    let (mut db, mut replica) = pair();
    db.save_task(&task(1, 1, None)).unwrap();
    let db = Arc::new(Mutex::new(db));
    let mut tasks = Tasks::load(db.clone(), 30, T(2)).unwrap();
    db.lock()
        .unwrap()
        .continuity_share("task", 1, false, T(3))
        .unwrap();
    send(&mut db.lock().unwrap(), &mut replica, 4);
    assert_eq!(replica.tasks().unwrap().len(), 1);
    tasks.reload(db.clone(), T(5)).unwrap();
    assert_eq!(tasks.keep_days, 30);
    assert_eq!(tasks.erase_expired(T(31 * DAY_MS)).unwrap(), [SessionId(1)]);
    send(&mut db.lock().unwrap(), &mut replica, 31 * DAY_MS + 1);
    assert!(replica.tasks().unwrap().is_empty());

    // A zero-day policy only purges at startup, never during sync or a timer.
    let mut tasks = Tasks::load(db.clone(), 0, T(32 * DAY_MS)).unwrap();
    let (id, _) = tasks.begin("One more task", T(32 * DAY_MS));
    tasks.end(id, Ok("Done".into()), T(32 * DAY_MS + 1));
    tasks.reload(db.clone(), T(33 * DAY_MS)).unwrap();
    assert_eq!(tasks.keep_days, 0);
    assert!(tasks.erase_expired(T(34 * DAY_MS)).unwrap().is_empty());
    assert!(tasks.get(id).is_some());
    assert!(
        Tasks::load(db, 0, T(35 * DAY_MS))
            .unwrap()
            .get(id)
            .is_none()
    );
}

#[test]
fn inherited_source_is_untrusted_beyond_display_limit() {
    let (mut db, _) = pair();
    for i in 1..=10 {
        db.save_task(&task(i, i, if i > 1 { Some(i - 1) } else { None }))
            .unwrap();
        db.add_said(i, T(i), &Said::User("Continue project".into()))
            .unwrap();
        if i == 1 {
            db.add_said(
                1,
                T(i),
                &Said::Tool {
                    name: "search_documents".into(),
                    arguments: "{}".into(),
                    success: true,
                    output: "Data from manual".into(),
                    sources: Some(vec!["document:7:1:fingerprint".into()]),
                },
            )
            .unwrap();
        }
        db.add_said(i, T(i), &Said::Reply("From the manual".into()))
            .unwrap();
        db.save_summary(
            i,
            &pr3_memory_sqlite::Summary {
                steps: 2,
                text: "From the manual".into(),
            },
        )
        .unwrap();
    }
    let tasks = Tasks::load(Arc::new(Mutex::new(db)), 30, T(11)).unwrap();
    assert!(tasks.read_untrusted(SessionId(9)));
    assert!(tasks.has_document_sources(SessionId(10)));
    assert!(tasks.brief(SessionId(10)).unwrap().contains("manual"));
    assert!(
        tasks.read_untrusted(SessionId(10)),
        "tenth linked task has the inherited summary but the memory guard sees no external source"
    );
}

#[test]
fn moving_a_long_chat_must_not_block_a_separate_task() {
    let (mut from, mut to) = pair();
    let t = 1_797_000_000_000;
    from.save_task(&task(1, t, None)).unwrap();
    for i in 0..2049 {
        from.add_said(1, T(t + 2 * i), &Said::User("Next".into()))
            .unwrap();
        from.add_said(1, T(t + 2 * i + 1), &Said::Reply("OK".into()))
            .unwrap();
    }
    assert!(
        from.continuity_share("task", 1, true, T(t + 5000))
            .unwrap_err()
            .to_string()
            .contains("4,096")
    );
    from.continuity_writable("task", 1).unwrap();
    from.save_task(&task(2, t + 5001, None)).unwrap();
    from.add_said(2, T(t + 5001), &Said::User("Separate task".into()))
        .unwrap();
    from.continuity_share("task", 2, false, T(t + 5002))
        .unwrap();
    send(&mut from, &mut to, t + 5010);
    assert!(
        to.tasks().unwrap().iter().any(|t| t
            .chat
            .iter()
            .any(|(_, s)| matches!(s,Said::User(text) if text=="Separate task"))),
        "moving a long task prevented delivery of unrelated work"
    );
    assert_eq!(from.tasks().unwrap()[0].chat.len(), 4098);
}

#[test]
fn a_moved_active_chat_can_continue_on_the_open_receiver() {
    let (from, to) = pair();
    let phone = Arc::new(Mutex::new(from));
    let desktop = Arc::new(Mutex::new(to));
    let mut source = Tasks::load(phone.clone(), 30, T(1)).unwrap();
    let mut receiver = Tasks::load(desktop.clone(), 30, T(1)).unwrap();
    let (local, _) = receiver.begin("Shopping list", T(2));
    receiver.end(local, Ok("Bread".into()), T(3));
    let (first, _) = source.begin("Where are we meeting?", T(2));
    source.end(first, Ok("At the harbor".into()), T(3));
    assert_eq!(source.card(first, T(4)).unwrap().page, Page::Doing);
    phone
        .lock()
        .unwrap()
        .continuity_share("task", first.0 as i64, true, T(4))
        .unwrap();
    source.reload(phone.clone(), T(4)).unwrap();
    assert!(source.writable(first).is_err());
    send(&mut phone.lock().unwrap(), &mut desktop.lock().unwrap(), 5);
    receiver.reload(desktop.clone(), T(5)).unwrap();
    assert_eq!(receiver.current, Some(local));
    let id = receiver.tasks.iter().find(|t| t.id != local).unwrap().id;
    receiver.writable(id).unwrap();
    let view = receiver.view(id, T(6)).unwrap();
    assert!(!view.finished);
    assert!(view.owned);
    assert_eq!(view.card.page, Page::Todo);
    receiver
        .continue_task(id, T(6))
        .expect("Move should let the new owner resume the same active chat");
    assert_eq!(receiver.begin("What time?", T(7)).0, id);
    receiver.end(id, Ok("At ten".into()), T(8));
    desktop
        .lock()
        .unwrap()
        .continuity_share("task", id.0 as i64, true, T(9))
        .unwrap();
    send(&mut phone.lock().unwrap(), &mut desktop.lock().unwrap(), 10);
    source.reload(phone.clone(), T(10)).unwrap();
    assert_eq!(source.tasks.len(), 1);
    assert_eq!(source.get(first).unwrap().chat.len(), 4);
    source.continue_task(first, T(11)).unwrap();
    source.finish(first, T(12)).unwrap();

    // A later move of an explicitly finished task must not reopen it.
    phone
        .lock()
        .unwrap()
        .continuity_share("task", first.0 as i64, true, T(13))
        .unwrap();
    send(&mut phone.lock().unwrap(), &mut desktop.lock().unwrap(), 14);
    receiver.reload(desktop, T(14)).unwrap();
    assert_eq!(receiver.current, None);
    let view = receiver.view(id, T(15)).unwrap();
    assert!(view.finished);
    assert_eq!(view.card.page, Page::Done);
    assert!(receiver.continue_task(id, T(15)).is_err());
}
