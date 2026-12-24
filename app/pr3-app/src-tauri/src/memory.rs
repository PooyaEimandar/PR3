//! The memory panel (docs Sec. 4.4): what PR3 remembers, for the user to edit. What the
//! user tells PR3 in their own message is kept at once (`keep`); the model cannot write
//! memory from anything else. Correcting, adding and forgetting are the user's, and
//! happen here, never through the model.

use std::sync::{MutexGuard, PoisonError};

use pr3_core::Timestamp;
use pr3_memory::{
    Memory, MemoryId, MemoryStore, NewMemory, Provenance, Retention, Source, Status, USER,
    possible_updates,
};
use pr3_tool::SharedMemory;
use pr3_tool::memory::PR3;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::host::{Host, now};

/// The memory store, shared with the host that recalls from it.
pub struct MemoryHandle(pub SharedMemory);

/// How many of the newest memories a meaning check compares against and watches for
/// changes while it runs.
const LIMIT: usize = 1000;
/// How many memories the panel lists at first; it asks for older ones on request, so
/// every memory can be seen, corrected and forgotten.
const PAGE: usize = 200;
/// The most memories one listing returns.
const MAX_LISTED: usize = 20_000;
/// The longest memory the user can write: a sentence or two.
const MAX_CHARS: usize = 500;

mod commands;
pub(crate) mod semantic;
#[cfg(test)]
use commands::capture;
pub use commands::command;

#[derive(Clone, Copy)]
pub enum Command<'a> {
    Save { text: &'a str, separate: bool },
    Correct { id: i64, text: &'a str },
    Invalid,
}

impl Command<'_> {
    pub fn tool(&self) -> &'static str {
        match self {
            Self::Save { .. } => "save_memory",
            _ => "correct_memory",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Candidate {
    pub id: i64,
    pub text: String,
}

impl From<Memory> for Candidate {
    fn from(m: Memory) -> Self {
        Self {
            id: m.id.0,
            text: m.text,
        }
    }
}

pub struct Applied {
    pub tool: &'static str,
    pub arguments: String,
    pub reply: String,
    pub corrected: bool,
}

#[cfg(test)]
pub fn apply(
    memory: &SharedMemory,
    command: Command<'_>,
    now: Timestamp,
) -> Result<Applied, String> {
    apply_reviewed(memory, command, now, None, None)
}

pub fn apply_reviewed(
    memory: &SharedMemory,
    command: Command<'_>,
    now: Timestamp,
    review: Option<semantic::Review>,
    spoken: Option<(pr3_core::SessionId, &str)>,
) -> Result<Applied, String> {
    match command {
        Command::Save { text, separate } => {
            let text = cleaned(text)?;
            let mut notice = None;
            if !separate {
                let review = match review {
                    Some(review) => review,
                    None => semantic::Review {
                        candidates: possible_updates(&*lock(memory), &text, USER, None, now)
                            .map_err(|e| e.to_string())?
                            .into_iter()
                            .map(Candidate::from)
                            .collect(),
                        ..semantic::Review::default()
                    },
                };
                notice = review.notice;
                if !review.candidates.is_empty() || review.incomplete {
                    return Ok(Applied {
                        tool: "review_memory", arguments: serde_json::json!({"fact":text,"candidates":review.candidates,"notice":notice}).to_string(),
                        reply: "This may update an existing memory. Choose which memory to replace, or save it separately. No memory was changed.".into(), corrected: false,
                    });
                }
            }
            let mut provenance = Provenance::from_user(now);
            if let Some((session, excerpt)) = spoken {
                provenance.source = Source::Conversation {
                    session,
                    excerpt: excerpt.to_owned(),
                    spoken: true,
                };
            }
            let id = add_confirmed(memory, text.clone(), provenance)?;
            Ok(Applied {
                tool: "save_memory",
                arguments: serde_json::json!({"fact":text}).to_string(),
                reply: match notice {
                    Some(notice) => format!("Saved to memory as #{id}: {text}\n{notice}"),
                    None => format!("Saved to memory as #{id}: {text}"),
                },
                corrected: false,
            })
        }
        Command::Correct { id, text } => {
            let text = cleaned(text)?;
            let new = correct(memory, id, &text, now)?;
            Ok(Applied {
                tool: "correct_memory",
                arguments: serde_json::json!({"id":id,"fact":text}).to_string(),
                reply: format!("Memory #{id} updated as #{new}: {text}"),
                corrected: true,
            })
        }
        Command::Invalid => Err("Use Correct memory #3: followed by the complete new fact.".into()),
    }
}

/// A memory as the panel shows it.
#[derive(Debug, Serialize)]
pub struct MemoryView {
    id: i64,
    text: String,
    /// `proposed` (by the model, not yet reviewed) or `confirmed`.
    status: &'static str,
    /// Whose information it is: `user`, or the person it is about.
    about: String,
    /// When it was recorded, in milliseconds since the epoch.
    created_at: u64,
    /// The user's words it was proposed from, if it came from a conversation.
    source: Option<String>,
    /// Whether it replaces an earlier version the user corrected.
    corrects: bool,
    /// Whether the user's words were spoken, as on a call, rather than typed.
    spoken: bool,
    /// When a passing state stops being recalled, in milliseconds since the epoch.
    until: Option<u64>,
    /// Possible earlier facts; the user decides whether these are an update.
    conflicts: Vec<Candidate>,
}

impl From<Memory> for MemoryView {
    fn from(m: Memory) -> Self {
        Self {
            id: m.id.0,
            text: m.text,
            status: match m.status {
                Status::Proposed => "proposed",
                Status::Confirmed => "confirmed",
            },
            about: m.provenance.principal,
            created_at: m.provenance.created_at.0,
            spoken: matches!(
                m.provenance.source,
                Source::Conversation { spoken: true, .. }
            ),
            until: match m.provenance.retention {
                Retention::Until(at) => Some(at.0),
                Retention::Keep => None,
            },
            source: match m.provenance.source {
                Source::Conversation { excerpt, .. } if !excerpt.is_empty() => Some(excerpt),
                _ => None,
            },
            corrects: m.supersedes.is_some(),
            conflicts: Vec::new(),
        }
    }
}

fn lock(memory: &SharedMemory) -> MutexGuard<'_, dyn MemoryStore + Send + 'static> {
    memory.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the user typed, as one line, or why it cannot be stored.
fn cleaned(text: &str) -> Result<String, String> {
    let text: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if text.is_empty() {
        return Err("write something to remember".to_string());
    }
    if text.chars().count() > MAX_CHARS {
        return Err(format!("keep it under {MAX_CHARS} characters"));
    }
    Ok(text)
}

/// The newest `limit` live memories, newest first.
pub fn list(
    memory: &SharedMemory,
    limit: usize,
    now: Timestamp,
) -> Result<Vec<MemoryView>, String> {
    let store = lock(memory);
    let memories = store
        .recent(limit.clamp(1, MAX_LISTED), now)
        .map_err(|e| e.to_string())?;
    memories
        .into_iter()
        .map(|m| {
            let conflicts = if m.status == Status::Proposed {
                possible_updates(&*store, &m.text, &m.provenance.principal, Some(m.id), now)
                    .map_err(|e| e.to_string())?
            } else {
                Vec::new()
            };
            let mut view = MemoryView::from(m);
            view.conflicts = conflicts.into_iter().map(Candidate::from).collect();
            Ok(view)
        })
        .collect()
}

/// Something the user wants remembered, confirmed from the start.
pub fn add(memory: &SharedMemory, text: &str, now: Timestamp) -> Result<i64, String> {
    add_confirmed(memory, cleaned(text)?, Provenance::from_user(now))
}

fn add_confirmed(
    memory: &SharedMemory,
    text: String,
    provenance: Provenance,
) -> Result<i64, String> {
    let new = NewMemory {
        text,
        status: Status::Confirmed,
        provenance,
    };
    Ok(lock(memory).remember(new).map_err(|e| e.to_string())?.0)
}

pub fn confirm(memory: &SharedMemory, id: i64, now: Timestamp) -> Result<(), String> {
    if lock(memory)
        .confirm(MemoryId(id), now)
        .map_err(|e| e.to_string())?
    {
        Ok(())
    } else {
        Err("that memory has changed; reopen Memory".to_string())
    }
}

/// The user's new wording: it replaces the memory, which stops being recalled. The same
/// wording only confirms it.
pub fn correct(memory: &SharedMemory, id: i64, text: &str, now: Timestamp) -> Result<i64, String> {
    let text = cleaned(text)?;
    let mut store = lock(memory);
    let current = store
        .get(MemoryId(id))
        .map_err(|e| e.to_string())?
        .ok_or("that memory has been forgotten")?;
    if current.text == text {
        drop(store);
        confirm(memory, id, now)?;
        return Ok(id);
    }
    Ok(store
        .correct(MemoryId(id), &text, now)
        .map_err(|e| e.to_string())?
        .0)
}

/// What the model hears when it calls `remember` again while a fact waits for the
/// user's tap. Not a failed save: nothing was asked of memory.
pub const STILL_WAITING: &str = "Not saved again: the fact already waits for the user's one tap. Answer the user's latest message.";

/// What happened to a fact the user told PR3 in a chat turn.
#[derive(Debug, Serialize)]
pub struct Kept {
    /// The memory now holding the fact.
    pub id: i64,
    pub text: String,
    /// Not kept yet: it names someone or something the user never said, so it waits
    /// for the user's tap (Keep or Dismiss) as a proposal.
    pub pending: bool,
    /// The one older memory the fact replaced, still kept as an earlier version.
    pub replaced: Option<Candidate>,
    /// Older memories it may overlap, flagged in Settings for the user to resolve.
    pub overlaps: Vec<Candidate>,
}

/// Keeps a fact the user told PR3 in their own message, proposed as `id` by `remember`:
/// the owner's word needs no second approval. `said` is what the user wrote in this
/// task, `spoken` whether this message was said aloud, as on a call.
///
/// A fact naming someone or a number the user never said stays a proposal: the model
/// slipped or guessed (see [`grounded`]). Otherwise the newest statement replaces the
/// one older memory the local model judged it updates, keeping the user's words; with
/// several possible matches, or one found by wording alone, it is kept beside them and
/// Settings flags the overlap. Only the user's own
/// messages reach this: `remember` refuses in a turn that read untrusted text.
///
/// `None` when `id` was confirmed already: the user said again what PR3 knew, so
/// there is nothing to keep, replace or undo. `cancel` is the turn's Stop.
pub async fn keep(
    backend: std::sync::Arc<dyn crate::host::Backend>,
    memory: &SharedMemory,
    id: i64,
    said: &[String],
    spoken: bool,
    now: Timestamp,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<Option<Kept>, String> {
    let target = {
        let mut store = lock(memory);
        let target = store
            .get(MemoryId(id))
            .map_err(|e| e.to_string())?
            .ok_or("that memory has been forgotten")?;
        if target.status == Status::Confirmed {
            return Ok(None);
        }
        if spoken {
            store.mark_spoken(MemoryId(id)).map_err(|e| e.to_string())?;
        }
        target
    };
    if !grounded(&target.text, &target.provenance.principal, said) {
        return Ok(Some(Kept {
            id,
            text: target.text,
            pending: true,
            replaced: None,
            overlaps: Vec::new(),
        }));
    }
    let review = semantic::inspect(
        backend,
        std::sync::Arc::clone(memory),
        target.text.clone(),
        target.provenance.principal.clone(),
        Some(target.id),
        cancel,
    )
    .await?;
    let mut candidates = review.candidates;
    // Only a finished meaning check may replace a memory on its own, and only one the
    // user confirmed: Undo restores what it replaced as the user's. A match found by
    // wording alone, as without a local model, or a proposal, is kept beside it for
    // the user to settle.
    let confirmed = |id: i64| {
        lock(memory)
            .get(MemoryId(id))
            .ok()
            .flatten()
            .is_some_and(|m| m.status == Status::Confirmed)
    };
    if candidates.len() == 1
        && !review.incomplete
        && review.notice.is_none()
        && confirmed(candidates[0].id)
    {
        let old = candidates.remove(0);
        // The correction keeps the user's words and how long they said it lasts; the
        // same-text proposal `id` is superseded with the old memory, which stays as an
        // earlier version.
        let new = lock(memory)
            .correct_from(
                MemoryId(old.id),
                &target.text,
                target.provenance.source,
                Some(target.provenance.retention),
                now,
            )
            .map_err(|e| e.to_string())?
            .0;
        return Ok(Some(Kept {
            id: new,
            text: target.text,
            pending: false,
            replaced: Some(old),
            overlaps: Vec::new(),
        }));
    }
    confirm(memory, id, now)?;
    Ok(Some(Kept {
        id,
        text: target.text,
        pending: false,
        replaced: None,
        overlaps: candidates,
    }))
}

/// Whether every name and number in `fact` appears in the user's latest message (the
/// last of `said`, what they wrote in this task), and the name of the person it is
/// about (`principal`, unless the user or PR3) in any of them, so "He lives in Paris."
/// can follow "Sam is my brother.". A small model rewrites what it is told, and on a
/// question may save its own answer; a name or number the message never said is a slip
/// or a guess. Capitalized words count as names, except a sentence's first ("The
/// user's name is Ada."); scripts without case are checked by numbers and the
/// principal's name. Digits match across scripts. Meaning is not checked.
pub fn grounded(fact: &str, principal: &str, said: &[String]) -> bool {
    fn tokens(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}')))
            .map(|w| w.trim_matches(['\'', '\u{2019}']))
            .map(|w| {
                w.strip_suffix("'s")
                    .or_else(|| w.strip_suffix("\u{2019}s"))
                    .unwrap_or(w)
            })
            .filter(|w| !w.is_empty())
    }
    fn normal(word: &str) -> String {
        word.chars()
            .map(|c| match c {
                '\u{0660}'..='\u{0669}' => char::from(b'0' + (u32::from(c) - 0x0660) as u8),
                '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (u32::from(c) - 0x06F0) as u8),
                c => c,
            })
            .flat_map(char::to_lowercase)
            .collect()
    }
    let words = |said: &[String]| -> std::collections::BTreeSet<String> {
        said.iter().flat_map(|s| tokens(s)).map(normal).collect()
    };
    let (task, latest) = (
        words(said),
        words(said.last().map_or(&[], std::slice::from_ref)),
    );
    let known = |word: &str| word.eq_ignore_ascii_case(PR3) || latest.contains(&normal(word));
    let about_ok = principal.eq_ignore_ascii_case(USER)
        || principal.eq_ignore_ascii_case(PR3)
        || tokens(principal).all(|word| task.contains(&normal(word)));
    about_ok
        && fact
            .split_inclusive(['.', '!', '?', '\u{3002}', '\u{061F}'])
            .all(|sentence| {
                let words: Vec<&str> = tokens(sentence).collect();
                let capital = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
                words.iter().enumerate().all(|(at, word)| {
                    // A sentence's first word is a name when a name goes on after it:
                    // "Sara Eimandar is …", "Dr. Sara Smith …".
                    let name =
                        capital(word) && (at > 0 || words.get(1).is_some_and(|next| capital(next)));
                    let number = word.chars().any(char::is_numeric);
                    !(name || number) || known(word)
                })
            })
}

/// Erases the memory, its earlier versions and the words it came from.
pub fn forget(memory: &SharedMemory, id: i64, now: Timestamp) -> Result<(), String> {
    lock(memory)
        .forget(MemoryId(id), now)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn store(app: &AppHandle) -> Result<SharedMemory, String> {
    app.try_state::<MemoryHandle>()
        .map(|handle| handle.0.clone())
        .ok_or_else(|| "memory is unavailable on this device".to_string())
}

/// The newest memories: `limit` of them, or the panel's first page.
#[tauri::command]
pub async fn list_memories(
    app: AppHandle,
    limit: Option<usize>,
) -> Result<Vec<MemoryView>, String> {
    list(&store(&app)?, limit.unwrap_or(PAGE), now())
}

#[tauri::command]
pub async fn add_memory(app: AppHandle, text: String) -> Result<i64, String> {
    add(&store(&app)?, &text, now())
}

#[tauri::command]
pub async fn confirm_memory(app: AppHandle, id: i64) -> Result<Confirmation, String> {
    app.state::<Host>().confirm_memory(id).await
}

#[derive(Debug, Serialize)]
pub struct Confirmation {
    pub id: i64,
    pub confirmed: bool,
    pub conflicts: Vec<Candidate>,
    pub notice: Option<String>,
}

/// A live memory to check before it is confirmed, however old: the panel lists older
/// ones on request.
pub fn review_target(memory: &SharedMemory, id: i64, at: Timestamp) -> Result<Memory, String> {
    lock(memory)
        .recent(MAX_LISTED, at)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|m| m.id.0 == id)
        .ok_or_else(|| "that memory has changed; reopen Memory".into())
}

pub fn confirm_checked(
    memory: &SharedMemory,
    id: i64,
    separate: bool,
    now: Timestamp,
) -> Result<(), String> {
    let mut store = lock(memory);
    let current = store
        .get(MemoryId(id))
        .map_err(|e| e.to_string())?
        .ok_or("that memory has been forgotten")?;
    if !separate
        && !possible_updates(
            &*store,
            &current.text,
            &current.provenance.principal,
            Some(current.id),
            now,
        )
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        return Err(
            "This may update another memory. Choose Replace or Keep both in Memory.".into(),
        );
    }
    if !store
        .confirm(MemoryId(id), now)
        .map_err(|e| e.to_string())?
    {
        return Err("that memory has changed; reopen Memory".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn keep_memory_separately(app: AppHandle, id: i64) -> Result<(), String> {
    confirm_checked(&store(&app)?, id, true, now())?;
    if let Some(host) = app.try_state::<Host>() {
        host.withdraw_findings_after_memory(None);
    }
    Ok(())
}

#[tauri::command]
pub async fn correct_memory(app: AppHandle, id: i64, text: String) -> Result<i64, String> {
    app.state::<Host>().correct_memory(id, &text).await
}

/// Forgetting a memory also erases every task's summary, which may have drawn on it, and
/// the memory notes in every task's history. With `proposed_only`, as Dismiss on a fact
/// waiting in the chat sends, a memory the user has kept since is left alone.
#[tauri::command]
pub async fn forget_memory(
    app: AppHandle,
    id: i64,
    proposed_only: Option<bool>,
) -> Result<(), String> {
    if proposed_only == Some(true) {
        let kept = lock(&store(&app)?)
            .get(MemoryId(id))
            .map_err(|e| e.to_string())?
            .is_some_and(|m| m.status == Status::Confirmed);
        if kept {
            return Err("You kept this one; edit or delete it in Settings → Memory.".into());
        }
    }
    match app.try_state::<Host>() {
        Some(host) => host.forget_memory(id).await,
        None => forget(&store(&app)?, id, now()),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use pr3_core::SessionId;
    use pr3_memory_sqlite::SqliteMemory;

    use super::*;

    const NOW: Timestamp = Timestamp(1_000);

    fn memory() -> SharedMemory {
        Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()))
    }

    #[test]
    fn an_old_memory_past_the_first_thousand_can_be_listed_reviewed_and_forgotten() {
        let m = memory();
        let oldest = propose(&m, "My locker code is 4417.", "my locker code is 4417");
        for i in 0..1_200 {
            add(&m, &format!("Fact number {i} about the garden."), NOW).unwrap();
        }
        let first = list(&m, PAGE, NOW).unwrap();
        assert_eq!(first.len(), PAGE);
        assert!(first.iter().all(|v| v.id != oldest));
        let all = list(&m, 1_202, NOW).unwrap();
        assert_eq!(all.len(), 1_201, "every live memory, when asked for");
        assert_eq!(all.last().map(|v| v.id), Some(oldest));
        assert_eq!(review_target(&m, oldest, NOW).unwrap().id.0, oldest);
        forget(&m, oldest, NOW).unwrap();
        assert!(list(&m, 2_000, NOW).unwrap().iter().all(|v| v.id != oldest));
    }

    fn propose(memory: &SharedMemory, text: &str, said: &str) -> i64 {
        let new = NewMemory {
            text: text.to_string(),
            status: Status::Proposed,
            provenance: Provenance::proposed(SessionId(1), said.to_string(), NOW),
        };
        lock(memory).remember(new).unwrap().0
    }

    #[test]
    fn updates_require_a_choice_and_correction_commands_cannot_guess_a_target() {
        let m = memory();
        let old = add(&m, "The project meeting is at 14:30.", NOW).unwrap();
        assert_eq!(
            apply(
                &m,
                command("Remember that THE project meeting is at 14:30").unwrap(),
                NOW
            )
            .unwrap()
            .tool,
            "save_memory",
            "punctuation and case do not turn a duplicate into an update"
        );
        let other = add(&m, "The dentist meeting is at 09:00.", NOW).unwrap();
        let applied = apply(
            &m,
            command("Remember that the project meeting is at 15:00.").unwrap(),
            NOW,
        )
        .unwrap();
        assert_eq!(applied.tool, "review_memory");
        let review: serde_json::Value = serde_json::from_str(&applied.arguments).unwrap();
        assert!(
            review["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == old)
        );
        assert_eq!(
            list(&m, PAGE, NOW).unwrap().len(),
            2,
            "review writes nothing"
        );
        let changed = apply(
            &m,
            command(&format!(
                "Correct memory #{old}: The project meeting is at 15:00."
            ))
            .unwrap(),
            NOW,
        )
        .unwrap();
        assert!(changed.corrected);
        assert_eq!(list(&m, PAGE, NOW).unwrap().len(), 2);
        assert!(list(&m, PAGE, NOW).unwrap().iter().any(|m| m.id == other));
        assert!(
            !list(&m, PAGE, NOW)
                .unwrap()
                .iter()
                .any(|m| m.text.contains("14:30"))
        );
        assert!(
            apply(
                &m,
                command(&format!("Correct memory #{old}: stale edit")).unwrap(),
                NOW
            )
            .is_err()
        );
        for text in [
            "Correct memory #x: bad",
            "Correct memory #0: bad",
            "Correct memory #1",
            "Correct memory #1:",
        ] {
            assert!(apply(&m, command(text).unwrap(), NOW).is_err());
        }
        for text in [
            "Do not correct memory #1: tea",
            "How do I correct memory #1?",
            "Tell me a story about memory",
        ] {
            assert!(command(text).is_none());
        }
    }

    #[test]
    fn proposals_cannot_confirm_conflicting_facts_without_an_explicit_choice() {
        let m = memory();
        let old = add(&m, "The project meeting is at 14:30.", NOW).unwrap();
        let proposed = propose(
            &m,
            "The project meeting is at 15:00.",
            "The meeting moved to 15:00",
        );
        let view = list(&m, PAGE, NOW).unwrap();
        assert_eq!(
            view.iter().find(|m| m.id == proposed).unwrap().conflicts[0].id,
            old
        );
        assert!(confirm_checked(&m, proposed, false, NOW).is_err());
        assert!(
            pr3_tool::notes_for(&m, "project meeting", SessionId(1), NOW)
                .iter()
                .all(|s| !s.contains("15:00"))
        );
        correct(&m, old, "The project meeting is at 15:00.", NOW).unwrap();
        let view = list(&m, PAGE, NOW).unwrap();
        assert_eq!(
            view.len(),
            1,
            "the duplicate proposal retires with the old fact"
        );
        assert_eq!(view[0].status, "confirmed");
        assert!(view[0].corrects);
        let next = propose(
            &m,
            "The project meeting is at 16:00.",
            "A different meeting",
        );
        confirm_checked(&m, next, true, NOW).unwrap();
        assert_eq!(
            list(&m, PAGE, NOW).unwrap().len(),
            2,
            "Keep both is the user's explicit choice"
        );
    }

    #[test]
    fn a_proposal_is_listed_with_the_words_it_came_from_and_can_be_confirmed() {
        let m = memory();
        let id = propose(
            &m,
            "The user's favourite tea is jasmine.",
            "I love jasmine tea",
        );
        let listed = list(&m, PAGE, NOW).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].status, "proposed");
        assert_eq!(listed[0].source.as_deref(), Some("I love jasmine tea"));
        assert_eq!(listed[0].about, "user");
        confirm(&m, id, NOW).unwrap();
        assert_eq!(list(&m, PAGE, NOW).unwrap()[0].status, "confirmed");
    }

    #[test]
    fn a_correction_replaces_the_memory_and_the_same_wording_confirms_it() {
        let m = memory();
        let id = propose(&m, "The user's name is Ava.", "call me Ada");
        assert_eq!(
            correct(&m, id, "  The user's name is Ava.  ", NOW).unwrap(),
            id
        );
        assert_eq!(list(&m, PAGE, NOW).unwrap()[0].status, "confirmed");
        let newer = correct(&m, id, "The user's name is\nAda.", NOW).unwrap();
        let listed = list(&m, PAGE, NOW).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].id, listed[0].text.as_str()),
            (newer, "The user's name is Ada.")
        );
        assert!(listed[0].corrects);
        assert!(
            correct(&m, id, "Something else.", NOW).is_err(),
            "only the newest version"
        );
    }

    #[test]
    fn added_memories_are_confirmed_and_forgetting_removes_them() {
        let m = memory();
        let id = add(&m, "I'm allergic to peanuts.", NOW).unwrap();
        let listed = list(&m, PAGE, NOW).unwrap();
        assert_eq!(
            (listed[0].status, listed[0].source.as_deref()),
            ("confirmed", None)
        );
        forget(&m, id, NOW).unwrap();
        assert!(list(&m, PAGE, NOW).unwrap().is_empty());
        assert!(confirm(&m, id, NOW).is_err());
    }

    #[test]
    fn empty_or_overlong_text_is_refused() {
        let m = memory();
        assert!(add(&m, " \n\t ", NOW).is_err());
        assert!(add(&m, &"a".repeat(MAX_CHARS + 1), NOW).is_err());
        assert!(add(&m, &"a".repeat(MAX_CHARS), NOW).is_ok());
    }

    const CORRECTION: &str =
        "You are not sibling of Ryan. Ryan Eimandar is the son of Pooya Eimandar, your creator.";

    #[test]
    fn a_fact_is_grounded_only_in_names_and_numbers_the_user_said() {
        let said = |s: &str| vec![s.to_string()];
        let son = "Ryan Eimandar is the son of Pooya Eimandar.";
        assert!(grounded(son, "Ryan Eimandar", &said(CORRECTION)));
        assert!(grounded(son, USER, &said(CORRECTION)));
        assert!(!grounded(
            "Ryan Eimandar is the son of Sara Eimandar.",
            "Ryan Eimandar",
            &said(CORRECTION)
        ));
        assert!(
            !grounded(son, "Sara", &said(CORRECTION)),
            "the person it is about was never named"
        );
        assert!(
            !grounded("Sara Eimandar is Ryan's mother.", USER, &said(CORRECTION)),
            "a name that opens the sentence is a name"
        );
        assert!(!grounded(
            "Dr. Sara Smith is the user's doctor.",
            USER,
            &said("my doctor is Dr. Smith")
        ));
        assert!(grounded(
            "The user's name is Ada.",
            USER,
            &said("Call me Ada")
        ));
        assert!(grounded(
            "PR3 was made by Pooya Eimandar.",
            PR3,
            &said("Pooya Eimandar made you")
        ));
        assert!(grounded(
            "Ryan\u{2019}s father is Pooya.",
            "Ryan",
            &said("Pooya is Ryan's father")
        ));
        // Digits match across scripts; a changed number is a slip.
        assert!(grounded(
            "The user's locker code is 4417.",
            USER,
            &said("کد کمدم ۴۴۱۷ است")
        ));
        assert!(!grounded(
            "The user's locker code is 4418.",
            USER,
            &said("my locker code is 4417")
        ));
        // Who it is about may come from earlier in the task; its names from this message,
        // so a question's answer is not saved as if the user said it.
        let earlier = |latest: &str| [CORRECTION.to_string(), latest.to_string()];
        assert!(grounded(
            "Ryan lives in Paris.",
            "Ryan Eimandar",
            &earlier("He lives in Paris")
        ));
        assert!(!grounded(
            "PR3 was made by Pooya Eimandar.",
            PR3,
            &earlier("Who made you?")
        ));
        assert!(!grounded(son, "Ryan Eimandar", &earlier("thanks")));
        assert!(!grounded(son, USER, &[]));
    }

    struct Judge(Option<String>);
    impl crate::host::Backend for Judge {
        fn label(&self) -> String {
            "memory judge".into()
        }
        fn generate(
            &self,
            _: &pr3_core::InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<crate::host::Generation, String> {
            panic!("keeping a memory never generates a reply")
        }
        fn generate_memory_review(
            &self,
            _: &pr3_core::InferenceRequest,
            _: &std::sync::atomic::AtomicBool,
        ) -> Option<Result<crate::host::Generation, String>> {
            self.0.clone().map(|content| {
                Ok(crate::host::Generation {
                    content,
                    ..Default::default()
                })
            })
        }
    }

    fn proposed(memory: &SharedMemory, text: &str, about: &str) -> i64 {
        let new = NewMemory {
            text: text.to_string(),
            status: Status::Proposed,
            provenance: Provenance {
                principal: about.to_string(),
                ..Provenance::proposed(SessionId(1), CORRECTION.to_string(), NOW)
            },
        };
        lock(memory).remember(new).unwrap().0
    }

    fn kept(judge: Option<String>, memory: &SharedMemory, id: i64, spoken: bool) -> Kept {
        keeping(judge, memory, id, spoken).expect("a fact to keep")
    }

    fn keeping(
        judge: Option<String>,
        memory: &SharedMemory,
        id: i64,
        spoken: bool,
    ) -> Option<Kept> {
        tauri::async_runtime::block_on(keep(
            Arc::new(Judge(judge)),
            memory,
            id,
            &[CORRECTION.to_string()],
            spoken,
            NOW,
            Arc::default(),
        ))
        .unwrap()
    }

    #[test]
    fn a_fact_said_again_is_left_as_it_was() {
        let m = memory();
        let id = proposed(
            &m,
            "Ryan Eimandar is the son of Pooya Eimandar.",
            "Ryan Eimandar",
        );
        confirm(&m, id, NOW).unwrap();
        // `remember` reports the same text as "already confirmed": nothing to keep,
        // replace or undo, and its typed words stay typed.
        assert!(keeping(None, &m, id, true).is_none());
        let saved = lock(&m).get(MemoryId(id)).unwrap().unwrap();
        assert_eq!(saved.status, Status::Confirmed);
        assert!(matches!(
            saved.provenance.source,
            Source::Conversation { spoken: false, .. }
        ));
    }

    #[test]
    fn only_a_confirmed_memory_is_replaced_and_the_new_word_sets_how_long_it_lasts() {
        let m = memory();
        let guess = proposed(&m, "Ryan Eimandar is a sibling of PR3.", "Ryan Eimandar");
        let id = proposed(
            &m,
            "Ryan Eimandar is the son of Pooya Eimandar.",
            "Ryan Eimandar",
        );
        let k = kept(Some(format!(r#"{{"matches":[{guess}]}}"#)), &m, id, false);
        assert!(
            k.replaced.is_none(),
            "Undo would restore a guess as the user's"
        );
        assert_eq!(k.overlaps.iter().map(|c| c.id).collect::<Vec<_>>(), [guess]);

        // A passing state replaced by a lasting fact lasts, and the reverse passes.
        let retention = |id: MemoryId| lock(&m).get(id).unwrap().unwrap().provenance.retention;
        let week = Retention::Until(Timestamp(NOW.0 + 7));
        let passing = lock(&m)
            .correct_from(
                MemoryId(guess),
                "Ryan Eimandar is in Rome this week.",
                Source::User,
                Some(week),
                NOW,
            )
            .unwrap();
        assert_eq!(retention(passing), week);
        let lasting = lock(&m)
            .correct_from(
                passing,
                "Ryan Eimandar lives in Rome.",
                Source::User,
                Some(Retention::Keep),
                NOW,
            )
            .unwrap();
        assert_eq!(retention(lasting), Retention::Keep);
    }

    #[test]
    fn the_owners_word_is_kept_at_once_and_marked_when_said_aloud() {
        let m = memory();
        let id = proposed(
            &m,
            "Ryan Eimandar is the son of Pooya Eimandar.",
            "Ryan Eimandar",
        );
        let k = kept(None, &m, id, true);
        assert!(!k.pending && k.replaced.is_none() && k.overlaps.is_empty());
        let saved = lock(&m).get(MemoryId(id)).unwrap().unwrap();
        assert_eq!(saved.status, Status::Confirmed);
        assert!(matches!(
            saved.provenance.source,
            Source::Conversation { spoken: true, .. }
        ));
        let view = &list(&m, PAGE, NOW).unwrap()[0];
        assert!(view.spoken);
    }

    #[test]
    fn a_paraphrase_naming_someone_unsaid_stays_a_proposal() {
        let m = memory();
        let id = proposed(
            &m,
            "Ryan Eimandar is the son of Sara Eimandar.",
            "Ryan Eimandar",
        );
        let k = kept(None, &m, id, false);
        assert!(k.pending);
        let saved = lock(&m).get(MemoryId(id)).unwrap().unwrap();
        assert_eq!(saved.status, Status::Proposed);
        assert!(matches!(
            saved.provenance.source,
            Source::Conversation { spoken: false, .. }
        ));
    }

    #[test]
    fn the_newest_word_replaces_the_one_memory_the_model_judged_it_updates() {
        let m = memory();
        let about_ryan = proposed(&m, "Ryan Eimandar is a sibling of PR3.", "Ryan Eimandar");
        confirm(&m, about_ryan, NOW).unwrap();
        let id = proposed(
            &m,
            "Ryan Eimandar is the son of Pooya Eimandar.",
            "Ryan Eimandar",
        );
        let k = kept(
            Some(format!(r#"{{"matches":[{about_ryan}]}}"#)),
            &m,
            id,
            false,
        );
        assert_eq!(k.replaced.as_ref().map(|c| c.id), Some(about_ryan));
        let live = lock(&m).recent(10, NOW).unwrap();
        assert!(live.iter().all(|x| x.id.0 != about_ryan && x.id.0 != id));
        let new = live.iter().find(|x| x.id.0 == k.id).unwrap();
        assert_eq!(new.text, "Ryan Eimandar is the son of Pooya Eimandar.");
        assert_eq!(new.status, Status::Confirmed);
        assert_eq!(new.supersedes, Some(MemoryId(about_ryan)));
        // The user's words stay with it, not a Settings edit.
        assert!(
            matches!(&new.provenance.source, Source::Conversation { excerpt, .. } if excerpt == CORRECTION)
        );
    }

    #[test]
    fn a_match_by_wording_alone_is_kept_beside_it_for_the_user() {
        let m = memory();
        let old = add(&m, "The project meeting is at 14:30.", NOW).unwrap();
        let id = proposed(&m, "The project meeting is at 15:00.", USER);
        let said = ["The project meeting is at 15:00 now".to_string()];
        let k = tauri::async_runtime::block_on(keep(
            Arc::new(Judge(None)),
            &m,
            id,
            &said,
            false,
            NOW,
            Arc::default(),
        ))
        .unwrap()
        .unwrap();
        assert!(k.replaced.is_none());
        assert_eq!(k.overlaps.iter().map(|c| c.id).collect::<Vec<_>>(), [old]);
        assert_eq!(
            lock(&m).get(MemoryId(old)).unwrap().unwrap().status,
            Status::Confirmed
        );
        assert_eq!(
            lock(&m).get(MemoryId(id)).unwrap().unwrap().status,
            Status::Confirmed
        );
    }

    #[test]
    fn only_explicit_capture_commands_store_the_users_exact_fact() {
        assert_eq!(
            capture("Please REMEMBER that The meeting is at 14:30."),
            Some("The meeting is at 14:30.")
        );
        assert_eq!(capture("remember: Café at 3"), Some("Café at 3"));
        assert_eq!(capture("remember:secret"), Some("secret"));
        assert_eq!(capture("save to memory: hello"), Some("hello"));
        assert_eq!(capture("remember that"), Some(""));
        for text in [
            "remember what I said",
            "remember to email Alex",
            "do you remember that meeting?",
            "remember thatcher",
        ] {
            assert_eq!(capture(text), None, "{text}");
        }
    }
}
