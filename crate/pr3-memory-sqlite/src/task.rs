//! Tasks on SQLite (docs Sec. 4.8): each task's record, its chat as the conversation
//! showed it, its summary, and the events of its lifecycle. The chat is the user's record: deleting
//! the task erases it, and `secure_delete` overwrites the pages it was on. The events
//! hold states and references, never text, so they outlive the task; each carries the
//! SHA-256 of the one before it, so an edited, removed or reordered event shows.

use pr3_core::trusted::Hash;
use pr3_memory::{MemoryError, Timestamp};
use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::{SqliteMemory, db_time, error, unsigned};

// Follow-ups can quote earlier sources long after an ancestor disappears.
// Retain only document identities and trust markers, never the earlier text or URLs.
// UNION deduplicates shared sources and terminates even for legacy parent cycles.
pub(crate) const ORIGINS_MIGRATION: &str = "
-- An older app may have erased a replica offline, before its next exchange.
-- Preserve the ID mapping but withdraw the unsent deletion. Sequence zero is
-- outside the journal and the next change from the owner can repopulate it.
UPDATE continuity_records SET sequence=0, revision=0, deleted=0
 WHERE kind='task' AND payload IS NULL
   AND owner != (SELECT device FROM continuity_state WHERE id=1)
   AND (deleted=0 OR sequence > (SELECT acknowledged FROM continuity_state WHERE id=1))
   AND NOT EXISTS (SELECT 1 FROM tasks WHERE id=continuity_records.local_id)
   AND 'erased'=(SELECT event FROM task_events WHERE task_id=continuity_records.local_id
                 ORDER BY id DESC LIMIT 1);
ALTER TABLE tasks ADD COLUMN inherited TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tasks ADD COLUMN resume_after_move INTEGER NOT NULL DEFAULT 0;
CREATE INDEX tasks_parent ON tasks(parent);
CREATE VIEW task_direct_origins(task, source) AS
    SELECT m.task_id, CASE
        WHEN j.value GLOB 'document:*' THEN j.value
        WHEN j.value GLOB 'research:*' THEN 'research:'
        ELSE 'external' END
    FROM messages m LEFT JOIN json_each(m.sources) j
    WHERE m.kind='tool' AND (m.sources IS NOT NULL OR m.tool='read_web_page')
    UNION ALL
    SELECT task, source FROM research_sources WHERE document IS NOT NULL;
WITH RECURSIVE inherited(task, source) AS (
    SELECT t.id, o.source FROM tasks t JOIN task_direct_origins o ON t.parent=o.task
    UNION
    SELECT t.id, i.source FROM tasks t JOIN inherited i ON t.parent=i.task
)
UPDATE tasks SET inherited=(
    SELECT json_group_array(source) FROM inherited WHERE task=tasks.id
) WHERE parent IS NOT NULL;
CREATE TRIGGER inherit_task_origins AFTER INSERT ON tasks WHEN new.parent IS NOT NULL BEGIN
    UPDATE tasks SET inherited=(SELECT json_group_array(source) FROM (
        SELECT source FROM task_direct_origins WHERE task=new.parent
        UNION SELECT j.value FROM tasks p, json_each(p.inherited) j WHERE p.id=new.parent
    )) WHERE id=new.id;
END;
CREATE TRIGGER clear_move_on_turn AFTER UPDATE OF state ON tasks WHEN old.resume_after_move=1 BEGIN
    UPDATE tasks SET resume_after_move=0 WHERE id=new.id;
END;
";

/// Where a stored task stands.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskState {
    /// A turn was running for it.
    Working,
    /// A confirmation card was waiting for the user's OK.
    Waiting(WaitingCall),
    Done,
    /// The user explicitly closed the task; this does not attest to execution.
    Finished,
    /// Its last turn did not finish, for this reason.
    Failed(String),
    /// Its confirmation card ran out before the user answered; nothing was done.
    Expired,
}

/// A consequential call waiting for the user's OK, as the runtime validated it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WaitingCall {
    pub tool: String,
    pub arguments: String,
    /// When its confirmation card runs out.
    pub until: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskRecord {
    /// When it opened, in milliseconds; also its session in the runtime.
    pub id: u64,
    pub title: String,
    /// The task it follows up.
    pub parent: Option<u64>,
    pub state: TaskState,
    pub updated_at: Timestamp,
}

/// One step of a task's chat, as the conversation showed it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Said {
    User(String),
    Reply(String),
    Tool {
        name: String,
        arguments: String,
        success: bool,
        output: String,
        /// Host origin labels for an untrusted result, never parsed from its text.
        /// Missing on older records; this does not grant execution authority.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sources: Option<Vec<String>>,
    },
    /// Why a turn failed.
    Failed(String),
}

/// One event of a task's lifecycle, with the hash it chains from, so it can be checked
/// on its own: `hash` is the SHA-256 of `previous`, the task, `at`, `event` and `parent`
/// (see `task_events`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TaskEvent {
    pub at: Timestamp,
    /// 'opened', 'working', 'waiting', 'done', 'failed', 'expired', 'finished',
    /// 'deleted' or 'erased'.
    pub event: String,
    /// For 'opened': the task it follows up.
    pub parent: Option<u64>,
    /// The hash of the event logged before it, of whichever task; empty for the first.
    pub previous: String,
    pub hash: String,
}

/// What the start of a task's chat came to, as the model summed it up: model output,
/// kept as data. Forgetting any memory erases every summary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Summary {
    pub text: String,
    /// How many steps of the chat, from the start, it covers.
    pub steps: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredTask {
    pub record: TaskRecord,
    /// Oldest first.
    pub chat: Vec<(Timestamp, Said)>,
    pub summary: Option<Summary>,
    /// Compact source identities inherited from an earlier task, surviving deletion.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inherited: Vec<String>,
    /// Local continuation affordance. Only the receiving device sets it.
    #[serde(skip)]
    pub resume_after_move: bool,
}

/// Local conversation navigation, separate from task state and never shared with
/// another device. New task is a durable choice, not a missing selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskSelection {
    NewTask,
    Current(u64),
    FollowUp(u64),
}

impl SqliteMemory {
    /// `None` is a legacy database whose selection has never been recorded.
    pub fn task_selection(&self) -> Result<Option<TaskSelection>, MemoryError> {
        self.conn
            .query_row(
                "SELECT current_task, follow_up FROM task_selection WHERE singleton = 1",
                [],
                |row| {
                    let current: Option<i64> = row.get(0)?;
                    let follows: Option<i64> = row.get(1)?;
                    Ok(match (current, follows) {
                        (Some(id), _) => TaskSelection::Current(unsigned(id)),
                        (_, Some(id)) => TaskSelection::FollowUp(unsigned(id)),
                        _ => TaskSelection::NewTask,
                    })
                },
            )
            .optional()
            .map_err(error)
    }

    /// Commit navigation before reporting it to the user. This grants no action
    /// authority and does not change the task's history or approval state.
    pub fn select_task(&mut self, selection: TaskSelection) -> Result<(), MemoryError> {
        if let TaskSelection::Current(id) | TaskSelection::FollowUp(id) = selection {
            self.continuity_writable("task", db_id(id)?)?;
        }
        let tx = self.conn.transaction().map_err(error)?;
        select(&tx, selection)?;
        tx.commit().map_err(error)
    }

    /// A new/current turn and its selection commit together. Background updates
    /// use `save_task` so they cannot steal the local conversation selection.
    pub fn save_current_task(&mut self, task: &TaskRecord) -> Result<(), MemoryError> {
        self.continuity_writable("task", db_id(task.id)?)?;
        let tx = self.conn.transaction().map_err(error)?;
        upsert(&tx, task)?;
        select(&tx, TaskSelection::Current(task.id))?;
        tx.commit().map_err(error)
    }

    /// Stores a task's record, adding it if it is new. A new task, and each change of
    /// state, is logged as an event.
    pub fn save_task(&mut self, task: &TaskRecord) -> Result<(), MemoryError> {
        self.continuity_writable("task", db_id(task.id)?)?;
        let tx = self.conn.transaction().map_err(error)?;
        upsert(&tx, task)?;
        if task.state == TaskState::Finished {
            tx.execute(
                "UPDATE task_selection SET current_task = NULL, follow_up = NULL
                 WHERE current_task = ?1 OR follow_up = ?1",
                params![db_id(task.id)?],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)
    }

    /// Moves the last `steps` steps of `from`'s chat to `to`, a new task, and stores both
    /// records, as one change: a message that turned out to start something new, moved
    /// with what came of it, and the controls to retry it with. With `research`, the
    /// research began in those steps, and it moves too. `to` is logged as opened and then
    /// in its state.
    pub fn split_task(
        &mut self,
        from: &TaskRecord,
        steps: usize,
        to: &TaskRecord,
        research: bool,
    ) -> Result<(), MemoryError> {
        self.continuity_writable("task", db_id(from.id)?)?;
        self.continuity_writable("task", db_id(to.id)?)?;
        let id = db_id(to.id)?;
        let tx = self.conn.transaction().map_err(error)?;
        if !upsert(&tx, to)? {
            return Err(MemoryError(format!("task {} is already kept", to.id)));
        }
        if to.state != TaskState::Working {
            log_event(
                &tx,
                id,
                db_time(to.updated_at)?,
                state_name(&to.state),
                None,
            )?;
        }
        let steps = i64::try_from(steps).map_err(|_| MemoryError("too many steps".into()))?;
        tx.execute(
            "UPDATE messages SET task_id = ?1 WHERE id IN
                 (SELECT id FROM messages WHERE task_id = ?2 ORDER BY id DESC LIMIT ?3)",
            params![id, db_id(from.id)?, steps],
        )
        .map_err(error)?;
        let moved: Option<String> = tx
            .query_row(
                "SELECT text FROM messages WHERE task_id = ?1 AND kind = 'user' ORDER BY id LIMIT 1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        if let Some(said) = moved {
            tx.execute(
                "UPDATE chat_requests SET task = ?2 WHERE task = ?1 AND utterance_hash = ?3",
                params![db_id(from.id)?, id, Hash::of(&[said.as_bytes()]).to_hex()],
            )
            .map_err(error)?;
        }
        if research {
            crate::research::move_research(&tx, db_id(from.id)?, id)?;
        }
        upsert(&tx, from)?;
        select(&tx, TaskSelection::Current(to.id))?;
        tx.commit().map_err(error)
    }

    /// Replaces a task's summary. Not an event: a summary is model output, not a state.
    pub fn save_summary(&mut self, task: u64, summary: &Summary) -> Result<(), MemoryError> {
        let steps =
            i64::try_from(summary.steps).map_err(|_| MemoryError("too many steps".into()))?;
        let tx = self.conn.transaction().map_err(error)?;
        tx.execute(
            "UPDATE tasks SET summary = ?2, summarized = ?3 WHERE id = ?1",
            params![db_id(task)?, summary.text, steps],
        )
        .map_err(error)?;
        tx.commit().map_err(error)
    }

    /// Adds a step to a task's chat.
    pub fn add_said(&mut self, task: u64, at: Timestamp, said: &Said) -> Result<(), MemoryError> {
        self.continuity_writable("task", db_id(task)?)?;
        let (kind, text, tool, arguments, success, sources) = match said {
            Said::User(text) => ("user", text, None, None, None, None),
            Said::Reply(text) => ("reply", text, None, None, None, None),
            Said::Tool {
                name,
                arguments,
                success,
                output,
                sources,
            } => (
                "tool",
                output,
                Some(name),
                Some(arguments),
                Some(*success),
                sources.as_ref(),
            ),
            Said::Failed(reason) => ("failed", reason, None, None, None, None),
        };
        let sources = sources
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| pr3_memory::MemoryError(e.to_string()))?;
        let tx = self.conn.transaction().map_err(error)?;
        tx.execute(
            "INSERT INTO messages(task_id, at, kind, text, tool, arguments, success, sources)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                db_id(task)?,
                db_time(at)?,
                kind,
                text,
                tool,
                arguments,
                success,
                sources
            ],
        )
        .map_err(error)?;
        tx.commit().map_err(error)
    }

    /// Read the origins captured at insertion, including research saved before
    /// its tool result reached the chat. The live host uses the same set as reload.
    pub fn task_inherited_sources(&self, task: u64) -> Result<Vec<String>, MemoryError> {
        let json: String = self
            .conn
            .query_row(
                "SELECT inherited FROM tasks WHERE id=?1",
                [db_id(task)?],
                |row| row.get(0),
            )
            .map_err(error)?;
        serde_json::from_str(&json).map_err(|e| MemoryError(e.to_string()))
    }

    /// Every stored task with its chat, oldest first.
    pub fn tasks(&self) -> Result<Vec<StoredTask>, MemoryError> {
        self.load_tasks(None)
    }

    /// One stored task with its chat, without reading the others.
    pub(crate) fn task(&self, id: i64) -> Result<Option<StoredTask>, MemoryError> {
        Ok(self.load_tasks(Some(id))?.pop())
    }

    fn load_tasks(&self, only: Option<i64>) -> Result<Vec<StoredTask>, MemoryError> {
        let mut records = self
            .conn
            .prepare(
                "SELECT id, title, parent, state, reason, waiting_tool, waiting_arguments,
                     waiting_until, updated_at, summary, summarized, inherited, resume_after_move
                 FROM tasks WHERE ?1 IS NULL OR id = ?1 ORDER BY id",
            )
            .map_err(error)?;
        let records = records
            .query_map([only], |r| {
                let steps = usize::try_from(r.get::<_, i64>(10)?).unwrap_or(0);
                let summary = r
                    .get::<_, Option<String>>(9)?
                    .map(|text| Summary { text, steps });
                Ok((record(r)?, summary, r.get::<_, String>(11)?, r.get(12)?))
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        let mut chat = self
            .conn
            .prepare(
                "SELECT at, kind, text, tool, arguments, success, sources FROM messages
                 WHERE task_id = ?1 ORDER BY id",
            )
            .map_err(error)?;
        records
            .into_iter()
            .map(|(record, summary, inherited, resume_after_move)| {
                let chat = chat
                    .query_map(params![db_id(record.id)?], said)
                    .map_err(error)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(error)?;
                Ok(StoredTask {
                    record,
                    chat,
                    summary,
                    inherited: serde_json::from_str(&inherited)
                        .map_err(|e| MemoryError(e.to_string()))?,
                    resume_after_move,
                })
            })
            .collect()
    }

    /// Deletes a task and its chat. Its events stay, with one more saying so.
    pub fn delete_task(&mut self, id: u64, at: Timestamp) -> Result<bool, MemoryError> {
        let tx = self.conn.transaction().map_err(error)?;
        let deleted = remove(&tx, db_id(id)?, db_time(at)?, "deleted")?;
        tx.commit().map_err(error)?;
        Ok(deleted)
    }

    /// Erases the finished tasks - done, or expired - last changed before `before`,
    /// with their chats: how long finished tasks are kept. Unfinished ones stay until
    /// they finish. Read-only replicas wait for the owner to age them out.
    /// Otherwise a stale offline copy would broadcast a deletion on reconnect.
    /// Explicit user deletion remains available on either device. Returns the ids erased.
    pub fn erase_tasks_finished_before(
        &mut self,
        before: Timestamp,
        at: Timestamp,
    ) -> Result<Vec<u64>, MemoryError> {
        let at = db_time(at)?;
        let tx = self.conn.transaction().map_err(error)?;
        let ids = {
            let mut statement = tx
                .prepare(
                    "SELECT id FROM tasks
                     WHERE state IN ('done', 'expired', 'finished') AND updated_at < ?1
                     AND NOT EXISTS (
                         SELECT 1 FROM continuity_records r JOIN continuity_state s ON s.id=1
                         WHERE r.kind='task' AND r.local_id=tasks.id AND r.owner!=s.device
                     )
                     ORDER BY id",
                )
                .map_err(error)?;
            statement
                .query_map(params![db_time(before)?], |r| r.get::<_, i64>(0))
                .map_err(error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(error)?
        };
        for &id in &ids {
            remove(&tx, id, at, "erased")?;
        }
        tx.commit().map_err(error)?;
        Ok(ids.into_iter().map(unsigned).collect())
    }

    /// A task's events, oldest first. Each hash is [`Hash::of`] these parts, in order: the
    /// previous hash as hex text, the task id and `at` as 8-byte big-endian integers, the
    /// event name, and the parent as an 8-byte big-endian integer (empty when there is
    /// none); each part is prefixed with its length as an 8-byte big-endian integer.
    pub fn task_events(&self, task: u64) -> Result<Vec<TaskEvent>, MemoryError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT at, event, parent, hash, COALESCE((SELECT p.hash FROM task_events p
                     WHERE p.id < e.id ORDER BY p.id DESC LIMIT 1), '')
                 FROM task_events e WHERE task_id = ?1 ORDER BY id",
            )
            .map_err(error)?;
        let rows = statement
            .query_map(params![db_id(task)?], |r| {
                Ok(TaskEvent {
                    at: Timestamp(unsigned(r.get(0)?)),
                    event: r.get(1)?,
                    parent: r.get::<_, Option<i64>>(2)?.map(unsigned),
                    hash: r.get(3)?,
                    previous: r.get(4)?,
                })
            })
            .map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }

    /// Whether every task event still matches its hash: false once one is edited,
    /// removed from the middle or moved.
    pub fn task_events_intact(&self) -> Result<bool, MemoryError> {
        let mut statement = self
            .conn
            .prepare("SELECT task_id, at, event, parent, hash FROM task_events ORDER BY id")
            .map_err(error)?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })
            .map_err(error)?;
        let mut previous = String::new();
        for row in rows {
            let (task, at, event, parent, hash) = row.map_err(error)?;
            if event_hash(&previous, task, at, &event, parent) != hash {
                return Ok(false);
            }
            previous = hash;
        }
        Ok(true)
    }
}

fn select(tx: &Transaction<'_>, selection: TaskSelection) -> Result<(), MemoryError> {
    let (current, follows) = match selection {
        TaskSelection::NewTask => (None, None),
        TaskSelection::Current(id) => (Some(db_id(id)?), None),
        TaskSelection::FollowUp(id) => (None, Some(db_id(id)?)),
    };
    tx.execute(
        "INSERT INTO task_selection(singleton, current_task, follow_up) VALUES (1, ?1, ?2)
         ON CONFLICT(singleton) DO UPDATE SET
             current_task = excluded.current_task, follow_up = excluded.follow_up",
        params![current, follows],
    )
    .map_err(error)?;
    Ok(())
}

/// Deletes a task; its chat goes with it (`ON DELETE CASCADE`).
pub(crate) fn remove(
    tx: &Transaction<'_>,
    id: i64,
    at: i64,
    event: &str,
) -> Result<bool, MemoryError> {
    let removed = tx
        .execute("DELETE FROM tasks WHERE id = ?1", params![id])
        .map_err(error)?
        == 1;
    if removed {
        log_event(tx, id, at, event, None)?;
    }
    Ok(removed)
}

/// Stores a task's record and logs it as opened if it is new, or its new state if that
/// changed; returns whether it is new.
pub(crate) fn upsert(tx: &Transaction<'_>, task: &TaskRecord) -> Result<bool, MemoryError> {
    let id = db_id(task.id)?;
    let parent = task.parent.map(db_id).transpose()?;
    let updated_at = db_time(task.updated_at)?;
    let state = state_name(&task.state);
    let (reason, waiting) = match &task.state {
        TaskState::Failed(reason) => (Some(reason.as_str()), None),
        TaskState::Waiting(call) => (None, Some(call)),
        _ => (None, None),
    };
    let until = waiting.map(|call| db_time(call.until)).transpose()?;
    let before: Option<String> = tx
        .query_row("SELECT state FROM tasks WHERE id = ?1", params![id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(error)?;
    tx.execute(
        "INSERT INTO tasks(id, title, parent, state, reason, waiting_tool,
             waiting_arguments, waiting_until, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(id) DO UPDATE SET title = excluded.title,
             parent = excluded.parent, state = excluded.state,
             reason = excluded.reason, waiting_tool = excluded.waiting_tool,
             waiting_arguments = excluded.waiting_arguments,
             waiting_until = excluded.waiting_until, updated_at = excluded.updated_at",
        params![
            id,
            task.title,
            parent,
            state,
            reason,
            waiting.map(|call| call.tool.as_str()),
            waiting.map(|call| call.arguments.as_str()),
            until,
            updated_at,
        ],
    )
    .map_err(error)?;
    match &before {
        None => log_event(tx, id, updated_at, "opened", parent)?,
        Some(before) if before != state => log_event(tx, id, updated_at, state, None)?,
        Some(_) => {}
    }
    Ok(before.is_none())
}

fn log_event(
    tx: &Transaction<'_>,
    task: i64,
    at: i64,
    event: &str,
    parent: Option<i64>,
) -> Result<(), MemoryError> {
    let previous: String = tx
        .query_row(
            "SELECT hash FROM task_events ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(error)?
        .unwrap_or_default();
    tx.execute(
        "INSERT INTO task_events(task_id, at, event, parent, hash) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            task,
            at,
            event,
            parent,
            event_hash(&previous, task, at, event, parent)
        ],
    )
    .map_err(error)?;
    Ok(())
}

fn event_hash(previous: &str, task: i64, at: i64, event: &str, parent: Option<i64>) -> String {
    let parent = parent.map(i64::to_be_bytes);
    Hash::of(&[
        previous.as_bytes(),
        &task.to_be_bytes(),
        &at.to_be_bytes(),
        event.as_bytes(),
        parent.as_ref().map_or(&[][..], |p| &p[..]),
    ])
    .to_hex()
}

fn state_name(state: &TaskState) -> &'static str {
    match state {
        TaskState::Working => "working",
        TaskState::Waiting(_) => "waiting",
        TaskState::Done => "done",
        TaskState::Finished => "finished",
        TaskState::Failed(_) => "failed",
        TaskState::Expired => "expired",
    }
}

/// Reads a row of `tasks`, in the column order `tasks()` selects.
fn record(r: &Row<'_>) -> rusqlite::Result<TaskRecord> {
    let state = match r.get::<_, String>(3)?.as_str() {
        "working" => TaskState::Working,
        "waiting" => TaskState::Waiting(WaitingCall {
            tool: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
            arguments: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
            until: Timestamp(r.get::<_, Option<i64>>(7)?.map_or(0, unsigned)),
        }),
        "done" => TaskState::Done,
        "finished" => TaskState::Finished,
        "expired" => TaskState::Expired,
        _ => TaskState::Failed(r.get::<_, Option<String>>(4)?.unwrap_or_default()),
    };
    Ok(TaskRecord {
        id: unsigned(r.get(0)?),
        title: r.get(1)?,
        parent: r.get::<_, Option<i64>>(2)?.map(unsigned),
        state,
        updated_at: Timestamp(unsigned(r.get(8)?)),
    })
}

/// Reads a row of `messages`, in the column order `tasks()` selects.
fn said(r: &Row<'_>) -> rusqlite::Result<(Timestamp, Said)> {
    let text: String = r.get(2)?;
    let said = match r.get::<_, String>(1)?.as_str() {
        "user" => Said::User(text),
        "reply" => Said::Reply(text),
        "tool" => Said::Tool {
            name: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            arguments: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
            success: r.get::<_, Option<bool>>(5)?.unwrap_or(false),
            output: text,
            sources: r
                .get::<_, Option<String>>(6)?
                .map(|text| {
                    serde_json::from_str(&text).map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            6,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })
                })
                .transpose()?,
        },
        _ => Said::Failed(text),
    };
    Ok((Timestamp(unsigned(r.get(0)?)), said))
}

fn db_id(id: u64) -> Result<i64, MemoryError> {
    i64::try_from(id).map_err(|_| MemoryError(format!("task {id} out of range")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: u64, state: TaskState, at: u64) -> TaskRecord {
        TaskRecord {
            id,
            title: format!("task {id}"),
            parent: None,
            state,
            updated_at: Timestamp(at),
        }
    }

    fn events(m: &SqliteMemory) -> Vec<(i64, String)> {
        let mut statement = m
            .conn
            .prepare("SELECT task_id, event FROM task_events ORDER BY id")
            .unwrap();
        statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn task_selection_commits_with_a_new_task_and_clears_when_its_target_is_deleted() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        assert_eq!(m.task_selection().unwrap(), None);
        m.select_task(TaskSelection::NewTask).unwrap();
        m.conn.execute_batch("CREATE TRIGGER fail_selection AFTER UPDATE ON task_selection BEGIN SELECT RAISE(FAIL, 'storage full'); END;").unwrap();
        assert!(
            m.save_current_task(&task(1, TaskState::Working, 100))
                .is_err()
        );
        assert!(m.tasks().unwrap().is_empty());
        assert!(events(&m).is_empty());
        assert_eq!(m.task_selection().unwrap(), Some(TaskSelection::NewTask));
        m.conn
            .execute_batch("DROP TRIGGER fail_selection;")
            .unwrap();
        m.save_current_task(&task(1, TaskState::Done, 100)).unwrap();
        m.save_task(&task(2, TaskState::Done, 110)).unwrap();
        assert_eq!(
            m.task_selection().unwrap(),
            Some(TaskSelection::Current(1)),
            "background task writes cannot change selection"
        );
        m.select_task(TaskSelection::FollowUp(1)).unwrap();
        m.delete_task(1, Timestamp(120)).unwrap();
        assert_eq!(m.task_selection().unwrap(), Some(TaskSelection::NewTask));
        assert_eq!(m.tasks().unwrap()[0].record.id, 2);
        assert!(m.select_task(TaskSelection::Current(999)).is_err());
        assert_eq!(m.task_selection().unwrap(), Some(TaskSelection::NewTask));
        m.select_task(TaskSelection::Current(2)).unwrap();
        m.save_task(&task(2, TaskState::Finished, 130)).unwrap();
        assert_eq!(m.task_selection().unwrap(), Some(TaskSelection::NewTask));
        assert!(m.task_events_intact().unwrap());
    }

    #[test]
    fn tool_sources_are_atomic_round_trip_deleted_and_invalid_metadata_is_refused() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        db.save_task(&task(1, TaskState::Done, 100)).unwrap();
        let row = Said::Tool {
            name: "read_web_page".into(),
            arguments: "{}".into(),
            success: false,
            output: "unsupported media".into(),
            sources: Some(vec!["actual.example".into()]),
        };
        db.conn.execute_batch("CREATE TRIGGER reject_source BEFORE INSERT ON messages WHEN NEW.sources IS NOT NULL BEGIN SELECT RAISE(FAIL,'storage full'); END;").unwrap();
        assert!(db.add_said(1, Timestamp(100), &row).is_err());
        assert!(db.tasks().unwrap()[0].chat.is_empty());
        db.conn
            .execute_batch("DROP TRIGGER reject_source;")
            .unwrap();
        db.add_said(1, Timestamp(100), &row).unwrap();
        assert_eq!(db.tasks().unwrap()[0].chat[0].1, row);
        let legacy: Said = serde_json::from_str(r#"{"Tool":{"name":"read_web_page","arguments":"{}","success":true,"output":"forged.example"}}"#).unwrap();
        assert!(matches!(legacy, Said::Tool { sources: None, .. }));
        db.conn
            .execute("UPDATE messages SET sources='invalid json'", [])
            .unwrap();
        assert!(
            db.tasks().is_err(),
            "corruption must not silently erase provenance"
        );
        db.delete_task(1, Timestamp(110)).unwrap();
        assert_eq!(
            db.conn
                .query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(db.tasks().unwrap().is_empty());
    }

    #[test]
    fn a_task_and_its_chat_round_trip_and_each_change_of_state_is_an_event() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        let waiting = WaitingCall {
            tool: "send_email".to_string(),
            arguments: r#"{"to":"Alex"}"#.to_string(),
            until: Timestamp(220),
        };
        m.save_task(&task(1, TaskState::Working, 100)).unwrap();
        m.add_said(1, Timestamp(100), &Said::User("Email Alex".to_string()))
            .unwrap();
        m.save_task(&task(1, TaskState::Waiting(waiting.clone()), 110))
            .unwrap();
        let stored = m.tasks().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].record.state, TaskState::Waiting(waiting));

        let tool = Said::Tool {
            sources: None,
            name: "send_email".to_string(),
            arguments: r#"{"to":"Alex"}"#.to_string(),
            success: true,
            output: "SENT".to_string(),
        };
        m.add_said(1, Timestamp(120), &tool).unwrap();
        m.add_said(1, Timestamp(121), &Said::Reply("Sent.".to_string()))
            .unwrap();
        m.save_task(&TaskRecord {
            parent: Some(7),
            ..task(1, TaskState::Done, 121)
        })
        .unwrap();
        // The same state again changes the record, not the events.
        m.save_task(&TaskRecord {
            parent: Some(7),
            ..task(1, TaskState::Done, 130)
        })
        .unwrap();
        m.save_task(&task(2, TaskState::Failed("no model".to_string()), 140))
            .unwrap();

        let stored = m.tasks().unwrap();
        assert_eq!(stored.len(), 2);
        assert_eq!(
            stored[0].record,
            TaskRecord {
                parent: Some(7),
                ..task(1, TaskState::Done, 130)
            }
        );
        assert_eq!(
            stored[0].chat,
            [
                (Timestamp(100), Said::User("Email Alex".to_string())),
                (Timestamp(120), tool),
                (Timestamp(121), Said::Reply("Sent.".to_string())),
            ]
        );
        assert_eq!(
            stored[1].record.state,
            TaskState::Failed("no model".to_string())
        );
        let events = events(&m);
        let names: Vec<(i64, &str)> = events
            .iter()
            .map(|(task, event)| (*task, event.as_str()))
            .collect();
        assert_eq!(
            names,
            [(1, "opened"), (1, "waiting"), (1, "done"), (2, "opened")]
        );
        assert!(m.task_events_intact().unwrap());
    }

    #[test]
    fn a_summary_is_kept_until_any_memory_is_forgotten() {
        use pr3_memory::{MemoryId, MemoryStore};

        let mut m = SqliteMemory::open_in_memory().unwrap();
        m.save_task(&task(1, TaskState::Done, 100)).unwrap();
        m.save_task(&task(2, TaskState::Done, 100)).unwrap();
        let summary = Summary {
            text: "Locker 58; the membership ends on 30 April.".to_string(),
            steps: 4,
        };
        m.save_summary(1, &summary).unwrap();
        // A record saved later keeps it, and it is no event.
        m.save_task(&task(1, TaskState::Done, 120)).unwrap();
        let stored = m.tasks().unwrap();
        assert_eq!(stored[0].summary, Some(summary));
        assert_eq!(stored[1].summary, None);
        assert_eq!(events(&m).len(), 2);

        // Forgetting nothing keeps it; forgetting a memory erases every summary.
        assert!(!m.forget(MemoryId(99), Timestamp(130)).unwrap());
        assert!(m.tasks().unwrap()[0].summary.is_some());
        let id = m
            .remember(pr3_memory::NewMemory {
                text: "The user's locker is 58.".to_string(),
                status: pr3_memory::Status::Confirmed,
                provenance: pr3_memory::Provenance::from_user(Timestamp(100)),
            })
            .unwrap();
        assert!(m.forget(id, Timestamp(140)).unwrap());
        assert!(m.tasks().unwrap().iter().all(|t| t.summary.is_none()));
    }

    #[test]
    fn a_split_moves_the_chat_since_a_message_into_a_new_task() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        m.save_task(&task(1, TaskState::Working, 100)).unwrap();
        let said = [
            (100, Said::User("Email Sam about lunch".to_string())),
            (110, Said::Reply("Sent to Sam.".to_string())),
            (200, Said::User("How do I keep basil fresh?".to_string())),
            (210, Said::Reply("In water, like flowers.".to_string())),
        ];
        for (at, said) in &said {
            m.add_said(1, Timestamp(*at), said).unwrap();
        }
        m.save_task(&task(1, TaskState::Failed("closed".to_string()), 210))
            .unwrap();

        m.split_task(
            &task(1, TaskState::Done, 110),
            2,
            &task(200, TaskState::Done, 210),
            false,
        )
        .unwrap();
        let stored = m.tasks().unwrap();
        assert_eq!(stored[0].record, task(1, TaskState::Done, 110));
        assert_eq!(
            stored[0].chat,
            said[..2]
                .iter()
                .map(|(at, s)| (Timestamp(*at), s.clone()))
                .collect::<Vec<_>>()
        );
        assert_eq!(stored[1].record, task(200, TaskState::Done, 210));
        assert_eq!(
            stored[1].chat,
            said[2..]
                .iter()
                .map(|(at, s)| (Timestamp(*at), s.clone()))
                .collect::<Vec<_>>()
        );
        let names: Vec<(i64, String)> = events(&m);
        assert_eq!(
            names,
            [
                (1, "opened".to_string()),
                (1, "failed".to_string()),
                (200, "opened".to_string()),
                (200, "done".to_string()),
                (1, "done".to_string()),
            ]
        );
        assert!(m.task_events_intact().unwrap());
        // A task already kept is not split into.
        assert!(
            m.split_task(
                &task(1, TaskState::Done, 110),
                2,
                &task(200, TaskState::Done, 210),
                false,
            )
            .is_err()
        );
        assert_eq!(m.tasks().unwrap()[0].chat.len(), 2);
    }

    /// A task whose last message began research, ready to split there.
    fn researching(m: &mut SqliteMemory) -> (String, String) {
        m.save_task(&task(1, TaskState::Working, 100)).unwrap();
        m.add_said(1, Timestamp(100), &Said::User("Hello".into()))
            .unwrap();
        m.add_said(1, Timestamp(110), &Said::Reply("Hi!".into()))
            .unwrap();
        let asked = "Research harbour prices";
        m.add_said(1, Timestamp(200), &Said::User(asked.into()))
            .unwrap();
        m.save_chat_request(1, asked, r#"{"web":true,"websites":""}"#)
            .unwrap();
        m.begin_research(1, "harbour prices", true).unwrap();
        m.add_research_candidate(1, "https://harbour.example/prices", "Prices", "Fees")
            .unwrap();
        let candidate = m.research_candidates(1).unwrap()[0].id.clone();
        let source = candidate.replace("candidate:1:", "research:1:") + ":1";
        m.save_research_sources(
            1,
            &[crate::research::Evidence {
                source: source.clone(),
                title: "Prices".into(),
                location: "https://harbour.example/prices".into(),
                text: "A berth costs 25.".into(),
                captured_at: 205,
                document: None,
            }],
        )
        .unwrap();
        m.add_said(
            1,
            Timestamp(205),
            &Said::Tool {
                name: "read_research_source".into(),
                arguments: format!(r#"{{"source":"{candidate}"}}"#),
                success: true,
                output: format!("Saved as {source}"),
                sources: Some(vec![source.clone()]),
            },
        )
        .unwrap();
        m.add_said(
            1,
            Timestamp(210),
            &Said::Reply(format!("A berth costs 25. [{source}]")),
        )
        .unwrap();
        (candidate, source)
    }

    #[test]
    fn a_split_takes_the_research_its_message_began_and_renames_its_sources() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        let (candidate, source) = researching(&mut m);
        let finding = crate::research::NewFinding {
            question: "harbour prices".into(),
            quote: "A berth costs 25.".into(),
            passage: "A berth costs 25.".into(),
            url: "https://harbour.example/".into(),
            title: "Harbour".into(),
            location: "https://harbour.example/ · part 1 of 1".into(),
            captured_at: 100,
        };
        m.keep_research_findings(1, 100, &[finding]).unwrap();
        let asked = "Research harbour prices";
        m.split_task(
            &task(1, TaskState::Done, 110),
            3,
            &task(200, TaskState::Done, 210),
            true,
        )
        .unwrap();
        assert!(m.research(1).unwrap().is_none());
        assert!(m.research_sources(1).unwrap().is_empty());
        assert!(m.chat_request(1, asked).unwrap().is_none());
        assert_eq!(m.research(200).unwrap().unwrap().topic, "harbour prices");
        assert_eq!(m.research_findings(None).unwrap()[0].task, 200);
        let moved = candidate.replace("candidate:1:", "candidate:200:");
        let renamed = source.replace("research:1:", "research:200:");
        assert_eq!(m.research_candidates(200).unwrap()[0].id, moved);
        assert_eq!(
            m.research_source(200, &renamed).unwrap().unwrap().text,
            "A berth costs 25."
        );
        assert!(m.chat_request(200, asked).unwrap().is_some());
        let stored = m.tasks().unwrap();
        assert_eq!(stored[0].chat.len(), 2);
        let chat = &stored[1].chat;
        assert_eq!(chat[0].1, Said::User(asked.into()));
        let Said::Tool {
            arguments,
            output,
            sources,
            ..
        } = &chat[1].1
        else {
            panic!("{chat:?}")
        };
        assert!(arguments.contains(&moved) && output.contains(&renamed));
        assert_eq!(sources.as_deref(), Some(&[renamed.clone()][..]));
        assert_eq!(
            chat[2].1,
            Said::Reply(format!("A berth costs 25. [{renamed}]"))
        );
    }

    #[test]
    fn a_split_leaves_research_the_task_had_before() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        let (_, source) = researching(&mut m);
        m.split_task(
            &task(1, TaskState::Done, 110),
            3,
            &task(200, TaskState::Done, 210),
            false,
        )
        .unwrap();
        assert!(m.research(200).unwrap().is_none());
        assert!(m.research_source(1, &source).unwrap().is_some());
        let stored = m.tasks().unwrap();
        assert_eq!(
            stored[1].chat[2].1,
            Said::Reply(format!("A berth costs 25. [{source}]"))
        );
        // The controls to retry the moved message go with it either way.
        assert!(
            m.chat_request(200, "Research harbour prices")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn deleting_a_task_erases_its_chat_from_the_file_but_keeps_its_events() {
        let path =
            std::env::temp_dir().join(format!("pr3-tasks-delete-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut m = SqliteMemory::open(&path).unwrap();
            m.save_task(&TaskRecord {
                title: "Quokkabridge receipts".to_string(),
                ..task(1, TaskState::Working, 100)
            })
            .unwrap();
            m.add_said(
                1,
                Timestamp(100),
                &Said::User("Find my Quokkabridge receipts".to_string()),
            )
            .unwrap();
            m.add_said(
                1,
                Timestamp(101),
                &Said::Reply("Two from Zanzibarnia.".to_string()),
            )
            .unwrap();
            m.save_task(&task(2, TaskState::Done, 102)).unwrap();
            assert!(m.delete_task(1, Timestamp(200)).unwrap());
            assert!(!m.delete_task(1, Timestamp(201)).unwrap());

            let left: Vec<u64> = m.tasks().unwrap().iter().map(|t| t.record.id).collect();
            assert_eq!(left, [2]);
            let messages: i64 = m
                .conn
                .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
                .unwrap();
            assert_eq!(messages, 0);
            assert_eq!(events(&m).last().unwrap(), &(1, "deleted".to_string()));
            assert!(m.task_events_intact().unwrap());
        }
        let bytes = std::fs::read(&path).unwrap().to_ascii_lowercase();
        for word in ["quokkabridge", "zanzibarnia"] {
            assert!(
                !bytes.windows(word.len()).any(|w| w == word.as_bytes()),
                "{word} is still in the file"
            );
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn only_finished_tasks_past_their_time_are_erased() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        let waiting = TaskState::Waiting(WaitingCall {
            tool: "send_email".to_string(),
            arguments: "{}".to_string(),
            until: Timestamp(60),
        });
        m.save_task(&task(1, TaskState::Done, 10)).unwrap();
        m.save_task(&task(2, TaskState::Expired, 20)).unwrap();
        m.save_task(&task(3, TaskState::Failed("stopped".to_string()), 30))
            .unwrap();
        m.save_task(&task(4, waiting, 40)).unwrap();
        m.save_task(&task(5, TaskState::Working, 50)).unwrap();
        m.save_task(&task(6, TaskState::Done, 500)).unwrap();
        m.add_said(1, Timestamp(10), &Said::User("old".to_string()))
            .unwrap();

        assert_eq!(
            m.erase_tasks_finished_before(Timestamp(100), Timestamp(1000))
                .unwrap(),
            [1, 2]
        );
        let left: Vec<u64> = m.tasks().unwrap().iter().map(|t| t.record.id).collect();
        assert_eq!(left, [3, 4, 5, 6]);
        let erased: Vec<(i64, String)> = events(&m)
            .into_iter()
            .filter(|(_, event)| event == "erased")
            .collect();
        assert_eq!(
            erased,
            [(1, "erased".to_string()), (2, "erased".to_string())]
        );
    }

    #[test]
    fn a_task_s_events_each_check_against_the_hash_before_them() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        m.save_task(&task(1, TaskState::Working, 10)).unwrap();
        m.save_task(&TaskRecord {
            parent: Some(1),
            ..task(2, TaskState::Working, 20)
        })
        .unwrap();
        m.save_task(&task(1, TaskState::Done, 30)).unwrap();
        m.save_task(&task(2, TaskState::Done, 40)).unwrap();

        let events = m.task_events(2).unwrap();
        let names: Vec<&str> = events.iter().map(|e| e.event.as_str()).collect();
        assert_eq!(names, ["opened", "done"]);
        assert_eq!(events[0].parent, Some(1));
        // Chained to task 1's events in between, and each checks on its own.
        assert_eq!(events[0].previous, m.task_events(1).unwrap()[0].hash);
        assert_eq!(events[1].previous, m.task_events(1).unwrap()[1].hash);
        for e in &events {
            let parent = e.parent.map(|p| p as i64);
            let hash = event_hash(&e.previous, 2, e.at.0 as i64, &e.event, parent);
            assert_eq!(hash, e.hash);
        }
        assert_eq!(m.task_events(1).unwrap()[0].previous, "");
    }

    #[test]
    fn an_edited_or_missing_event_breaks_the_chain() {
        let mut m = SqliteMemory::open_in_memory().unwrap();
        for id in 1..=3 {
            m.save_task(&task(id, TaskState::Working, id * 10)).unwrap();
            m.save_task(&task(id, TaskState::Done, id * 10 + 1))
                .unwrap();
        }
        assert!(m.task_events_intact().unwrap());
        m.conn
            .execute("UPDATE task_events SET at = 999 WHERE id = 2", [])
            .unwrap();
        assert!(!m.task_events_intact().unwrap());
        m.conn
            .execute("UPDATE task_events SET at = 11 WHERE id = 2", [])
            .unwrap();
        assert!(m.task_events_intact().unwrap());
        m.conn
            .execute("DELETE FROM task_events WHERE id = 3", [])
            .unwrap();
        assert!(!m.task_events_intact().unwrap());
    }
}
