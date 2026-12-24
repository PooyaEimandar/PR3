use super::observe;
use crate::{bench::block_on, compose_host, host::MockBackend};
use pr3_memory::{
    MemoryId, MemoryStore, NewMemory, Provenance, Retention, SessionId, Status, Timestamp,
};
use pr3_memory_sqlite::SqliteMemory;
use std::sync::{Arc, Mutex};

const START: Timestamp = Timestamp(1000);
fn add(db: &mut SqliteMemory, text: &str, status: Status) -> MemoryId {
    let provenance = match status {
        Status::Confirmed => Provenance::from_user(START),
        Status::Proposed => Provenance::proposed(SessionId(1), text.into(), START),
    };
    db.remember(NewMemory {
        text: text.into(),
        status,
        provenance,
    })
    .unwrap()
}
fn recall(db: &pr3_tool::documents::Library, text: &str, at: u64) -> Vec<String> {
    let memory: pr3_tool::SharedMemory = db.clone();
    let notes = pr3_tool::memory::notes_for(&memory, text, SessionId(2), Timestamp(at));
    observe("automatic_recall", &notes);
    notes
}

fn host(db: &pr3_tool::documents::Library) -> crate::host::Host {
    compose_host(
        Arc::new(MockBackend::missing_model("offline")),
        Some(db.clone()),
        None,
        30,
        None,
    )
    .unwrap()
}

#[test]
fn confirmed_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.sqlite");
    let fact = "The design workshop is in Linden Hall";
    let mut db = SqliteMemory::open(&path).unwrap();
    add(&mut db, fact, Status::Confirmed);
    drop(db);
    let db = Arc::new(Mutex::new(SqliteMemory::open(&path).unwrap()));
    assert_eq!(recall(&db, "Where is the design workshop?", 2000), [fact]);
}

#[test]
fn proposal_waits_for_confirmation() {
    let fact = "My bicycle locker is number 135";
    let db = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let id = add(&mut db.lock().unwrap(), fact, Status::Proposed);
    assert!(recall(&db, "bicycle locker", 1500).is_empty());
    assert!(db.lock().unwrap().confirm(id, Timestamp(1600)).unwrap());
    assert_eq!(recall(&db, "bicycle locker", 2000), [fact]);
}

#[test]
fn correction_replaces_superseded_value() {
    let db = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let id = add(
        &mut db.lock().unwrap(),
        "The solar survey starts Tuesday",
        Status::Confirmed,
    );
    let replacement = "The solar survey starts Friday";
    let host = host(&db);
    let new = block_on(host.correct_memory(id.0, replacement)).unwrap();
    assert!(block_on(host.correct_memory(id.0, "The solar survey starts Monday")).is_err());
    assert_eq!(
        recall(&db, "solar survey", crate::host::now().0),
        [replacement]
    );
    assert_eq!(
        db.lock()
            .unwrap()
            .get(MemoryId(new))
            .unwrap()
            .unwrap()
            .supersedes,
        Some(id)
    );
}

#[test]
fn deletion_keeps_unrelated_fact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("facts.sqlite");
    let keep = "The kiosk closes at noon";
    {
        let db = Arc::new(Mutex::new(SqliteMemory::open(&path).unwrap()));
        let id = add(
            &mut db.lock().unwrap(),
            "The kiosk badge is violet",
            Status::Confirmed,
        );
        add(&mut db.lock().unwrap(), keep, Status::Confirmed);
        block_on(host(&db).forget_memory(id.0)).unwrap();
    }
    let db = Arc::new(Mutex::new(SqliteMemory::open(&path).unwrap()));
    assert_eq!(recall(&db, "kiosk", crate::host::now().0), [keep]);
    assert!(recall(&db, "violet", crate::host::now().0).is_empty());
}

#[test]
fn expired_note_cannot_resurface() {
    let db = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    let fact = "Orchid delivery gate is west";
    let mut provenance = Provenance::from_user(START);
    provenance.retention = Retention::Until(Timestamp(1300));
    db.lock()
        .unwrap()
        .remember(NewMemory {
            text: fact.into(),
            status: Status::Confirmed,
            provenance,
        })
        .unwrap();
    assert_eq!(recall(&db, "orchid", 1299), [fact]);
    assert!(recall(&db, "orchid", 1300).is_empty());
}

#[test]
fn multilingual_confirmation_stays_isolated() {
    let fact = "محل جلسه پنجشنبه کتابخانه است";
    let db = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    add(&mut db.lock().unwrap(), fact, Status::Confirmed);
    add(
        &mut db.lock().unwrap(),
        "محل جلسه پنجشنبه دفتر است",
        Status::Proposed,
    );
    assert_eq!(recall(&db, "محل جلسه پنجشنبه", 2000), [fact]);
    let other = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
    assert!(recall(&other, "محل جلسه پنجشنبه", 2000).is_empty());
}
