//! PR3 memory on SQLite (docs Sec. 4.4): provenance on every row, FTS5 search ranked by
//! bm25, versioned migrations, and forgetting that erases rather than hides.
//!
//! SQLite is bundled, with FTS5, so every platform runs the same engine. Forgotten text
//! leaves the database file: deleted pages are overwritten (`secure_delete`) and the
//! search index drops a forgotten memory's words (FTS5 `secure-delete`). A rollback
//! journal can briefly hold old pages until the file system reuses its space; encryption
//! at rest protects new stored pages: the app uses [`SqliteMemory::open_encrypted`] with an
//! OS-protected key. Explicitly unkeyed opens remain available for synthetic benches.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

pub mod continuity;
pub mod document_folders;
pub mod documents;
pub mod encryption;
mod merge;
pub mod research;
mod task;

use std::path::Path;

use pr3_memory::{
    Consent, Memory, MemoryError, MemoryId, MemoryStore, NewMemory, Privacy, Provenance, Retention,
    SessionId, Source, Status, Timestamp,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

pub use crate::task::{
    Said, StoredTask, Summary, TaskEvent, TaskRecord, TaskSelection, TaskState, WaitingCall,
};

/// Schema migrations, applied in order; the database's `user_version` is how many have
/// run. Never edit a released migration: add a new one.
const MIGRATIONS: &[&str] = &[
    // v1: memories with provenance, their sources, full-text search, tombstones.
    "
    CREATE TABLE sources (
        id INTEGER PRIMARY KEY,
        kind TEXT NOT NULL CHECK (kind IN ('conversation', 'user')),
        session INTEGER,
        -- The user's words the memory came from; erased when no live memory needs them.
        excerpt TEXT
    );
    CREATE TABLE memories (
        id INTEGER PRIMARY KEY,
        text TEXT NOT NULL,
        normalized TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('proposed', 'confirmed')),
        source_id INTEGER NOT NULL REFERENCES sources(id),
        principal TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        valid_at INTEGER NOT NULL,
        confidence INTEGER NOT NULL CHECK (confidence BETWEEN 0 AND 100),
        privacy TEXT NOT NULL CHECK (privacy IN ('personal', 'sensitive')),
        consent TEXT NOT NULL CHECK (consent IN ('device_only')),
        retain_until INTEGER,
        supersedes INTEGER REFERENCES memories(id),
        superseded_by INTEGER REFERENCES memories(id),
        deleted_at INTEGER
    );
    CREATE INDEX memories_normalized ON memories(normalized) WHERE deleted_at IS NULL;
    CREATE VIRTUAL TABLE memories_fts USING fts5(
        text, content = 'memories', content_rowid = 'id', tokenize = 'porter unicode61'
    );
    CREATE TRIGGER memories_fts_insert AFTER INSERT ON memories BEGIN
        INSERT INTO memories_fts(rowid, text) VALUES (new.id, new.text);
    END;
    CREATE TRIGGER memories_fts_update AFTER UPDATE OF text ON memories BEGIN
        INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.id, old.text);
        INSERT INTO memories_fts(rowid, text) VALUES (new.id, new.text);
    END;
    CREATE TRIGGER memories_fts_delete AFTER DELETE ON memories BEGIN
        INSERT INTO memories_fts(memories_fts, rowid, text) VALUES ('delete', old.id, old.text);
    END;
    -- What was forgotten and when, without what it said (for sync and audit).
    CREATE TABLE memory_tombstones (
        memory_id INTEGER PRIMARY KEY,
        deleted_at INTEGER NOT NULL
    );
    ",
    // v2: the search index really removes forgotten words instead of only marking them
    // deleted, and words already left behind by earlier forgets are purged.
    "
    INSERT INTO memories_fts(memories_fts, rank) VALUES ('secure-delete', 1);
    INSERT INTO memories_fts(memories_fts) VALUES ('optimize');
    ",
    // v3: tasks (docs Sec. 4.8): each task's record, the chat the user saw, and the
    // hash-chained events of its lifecycle, which hold states and references, not text.
    "
    CREATE TABLE tasks (
        -- When it opened, in milliseconds; also its session in the runtime.
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        -- The task it follows up. Not a foreign key: the parent may be deleted first.
        parent INTEGER,
        state TEXT NOT NULL
            CHECK (state IN ('working', 'waiting', 'done', 'failed', 'expired')),
        -- Why its last turn did not finish ('failed').
        reason TEXT,
        -- The call waiting for the user's OK ('waiting'), as the runtime validated it,
        -- and when its confirmation card runs out.
        waiting_tool TEXT,
        waiting_arguments TEXT,
        waiting_until INTEGER,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE messages (
        id INTEGER PRIMARY KEY,
        task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('user', 'reply', 'tool', 'failed')),
        -- The words, the tool's output, or why the turn failed.
        text TEXT NOT NULL,
        tool TEXT,
        arguments TEXT,
        success INTEGER
    );
    CREATE INDEX messages_task ON messages(task_id, id);
    CREATE TABLE task_events (
        id INTEGER PRIMARY KEY,
        -- Not a foreign key: a deleted task's events stay.
        task_id INTEGER NOT NULL,
        at INTEGER NOT NULL,
        event TEXT NOT NULL CHECK (event IN ('opened', 'working', 'waiting', 'done',
            'failed', 'expired', 'deleted', 'erased')),
        -- For 'opened': the task it follows up.
        parent INTEGER,
        -- SHA-256 of the previous event's hash and this event, in hex.
        hash TEXT NOT NULL
    );
    ",
    // v4: a task's summary (docs Sec. 4.8): what its chat came to, as the model summed it
    // up, and how many steps of the chat, from the start, it covers.
    "
    ALTER TABLE tasks ADD COLUMN summary TEXT;
    ALTER TABLE tasks ADD COLUMN summarized INTEGER NOT NULL DEFAULT 0;
    ",
    // v5: an explicit user finish, distinct from a turn that merely got a reply.
    // Copy both sides of the foreign key before replacing tasks, so ON DELETE
    // CASCADE cannot erase the chat during the migration.
    "
    CREATE TABLE tasks_v5 (
        id INTEGER PRIMARY KEY,
        title TEXT NOT NULL,
        parent INTEGER,
        state TEXT NOT NULL
            CHECK (state IN ('working', 'waiting', 'done', 'failed', 'expired', 'finished')),
        reason TEXT,
        waiting_tool TEXT,
        waiting_arguments TEXT,
        waiting_until INTEGER,
        updated_at INTEGER NOT NULL,
        summary TEXT,
        summarized INTEGER NOT NULL DEFAULT 0
    );
    INSERT INTO tasks_v5 SELECT * FROM tasks;
    CREATE TABLE messages_v5 (
        id INTEGER PRIMARY KEY,
        task_id INTEGER NOT NULL REFERENCES tasks_v5(id) ON DELETE CASCADE,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('user', 'reply', 'tool', 'failed')),
        text TEXT NOT NULL,
        tool TEXT,
        arguments TEXT,
        success INTEGER
    );
    INSERT INTO messages_v5 SELECT * FROM messages;
    DROP TABLE messages;
    DROP TABLE tasks;
    ALTER TABLE tasks_v5 RENAME TO tasks;
    ALTER TABLE messages_v5 RENAME TO messages;
    CREATE INDEX messages_task ON messages(task_id, id);
    CREATE TABLE task_events_v5 (
        id INTEGER PRIMARY KEY,
        task_id INTEGER NOT NULL,
        at INTEGER NOT NULL,
        event TEXT NOT NULL CHECK (event IN ('opened', 'working', 'waiting', 'done',
            'failed', 'expired', 'finished', 'deleted', 'erased')),
        parent INTEGER,
        hash TEXT NOT NULL
    );
    INSERT INTO task_events_v5 SELECT * FROM task_events;
    DROP TABLE task_events;
    ALTER TABLE task_events_v5 RENAME TO task_events;
    ",
    continuity::MIGRATION,
    // v7: device-local conversation selection. No row means an older build's
    // implicit selection; a row with no references explicitly means New task.
    "
    CREATE TABLE task_selection (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        current_task INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
        follow_up INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
        CHECK (current_task IS NULL OR follow_up IS NULL)
    );
    ",
    // v8: host-supplied origin metadata, committed with its tool result. NULL
    // preserves the distinction between legacy/ordinary results and an untrusted
    // result whose source list is known to be empty. No approvals are restored.
    "ALTER TABLE messages ADD COLUMN sources TEXT;",
    // v9: explicitly imported document snapshots, separate from user memories and
    // continuity. FTS secure-delete plus the encrypted database protect removal.
    "CREATE TABLE documents(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, text TEXT NOT NULL);
    CREATE TABLE document_passages(id INTEGER PRIMARY KEY AUTOINCREMENT, document INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE, ordinal INTEGER NOT NULL, first_line INTEGER NOT NULL, last_line INTEGER NOT NULL, text TEXT NOT NULL, UNIQUE(document,ordinal));
    CREATE VIRTUAL TABLE document_fts USING fts5(text, content='document_passages', content_rowid='id', tokenize='unicode61');
    INSERT INTO document_fts(document_fts,rank) VALUES('secure-delete',1);
    CREATE TRIGGER document_insert AFTER INSERT ON document_passages BEGIN INSERT INTO document_fts(rowid,text) VALUES(new.id,new.text); END;
    CREATE TRIGGER document_delete AFTER DELETE ON document_passages BEGIN INSERT INTO document_fts(document_fts,rowid,text) VALUES('delete',old.id,old.text); END;",

    research::MIGRATION,
    // v11: local composer controls for an explicit retry, never inherited by a
    // different task or transferred as permission to another device.
    "CREATE TABLE chat_requests(task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
      utterance_hash TEXT NOT NULL, controls TEXT NOT NULL);",
    // v12: local folder permissions and scan checkpoints never enter continuity.
    "ALTER TABLE documents ADD COLUMN manual INTEGER NOT NULL DEFAULT 1;
     ALTER TABLE document_passages ADD COLUMN page INTEGER;
     CREATE TABLE document_folders(id INTEGER PRIMARY KEY AUTOINCREMENT, grant TEXT NOT NULL UNIQUE, label TEXT NOT NULL);
     CREATE TABLE document_files(folder INTEGER NOT NULL REFERENCES document_folders(id) ON DELETE CASCADE,
       path TEXT NOT NULL, stamp TEXT NOT NULL, document INTEGER REFERENCES documents(id) ON DELETE SET NULL,
       PRIMARY KEY(folder,path));
     CREATE INDEX document_files_snapshot ON document_files(document);",
    // Old imports have no original-byte evidence. Revisit retained folder grants on the next scan.
    "ALTER TABLE documents ADD COLUMN file_sha256 BLOB CHECK(length(file_sha256)=32);
     CREATE INDEX documents_name_hash ON documents(name,file_sha256);
     UPDATE document_files SET stamp='' WHERE document IS NOT NULL;",
    // v14: whether the user's words were spoken (on a call) rather than typed, so the
    // memory panel can show which memories to audit. Older sources were typed.
    "ALTER TABLE sources ADD COLUMN spoken INTEGER NOT NULL DEFAULT 0;",
    research::FINDINGS_MIGRATION,
    // v16: older clients could assign the ID of a deletion received before
    // its payload to a new local memory. Keep the tombstone and its global ID,
    // but release the unrelated memory's ID. Real memory IDs are positive.
    "UPDATE continuity_records SET local_id = -local_id
       WHERE kind='memory' AND deleted=1 AND local_id>0 AND EXISTS (
         SELECT 1 FROM memories WHERE id=continuity_records.local_id AND deleted_at IS NULL
       );",
    // v17: preserve document dependencies and trust across parent deletion and moves.
    task::ORIGINS_MIGRATION,
];

const COLUMNS: &str = "m.id, m.text, m.status, m.principal, m.created_at, m.valid_at,
    m.confidence, m.privacy, m.consent, m.retain_until, m.supersedes,
    s.kind, s.session, s.excerpt, s.spoken";

/// Recalled: not forgotten, not corrected, not past retention (`?now` is bound).
const LIVE: &str = "m.deleted_at IS NULL AND m.superseded_by IS NULL
    AND (m.retain_until IS NULL OR m.retain_until > :now)";

/// Common words that would match almost every memory, and words about recalling
/// rather than what to recall.
const STOPWORDS: &[&str] = &[
    "a",
    "about",
    "an",
    "and",
    "anything",
    "are",
    "did",
    "do",
    "does",
    "everything",
    "for",
    "how",
    "i",
    "in",
    "is",
    "it",
    "know",
    "me",
    "my",
    "of",
    "on",
    "or",
    "remember",
    "tell",
    "that",
    "the",
    "this",
    "to",
    "user",
    "users",
    "was",
    "what",
    "when",
    "where",
    "which",
    "who",
    "why",
    "you",
    "your",
];

const MAX_TERMS: usize = 32;

pub struct SqliteMemory {
    conn: Connection,
    // Hold the interprocess storage lock for the lifetime of an encrypted store.
    _storage_lock: Option<std::fs::File>,
}

impl SqliteMemory {
    /// Opens (creating if needed) the memory database at `path` and brings its schema
    /// up to date.
    pub fn open(path: &Path) -> Result<Self, MemoryError> {
        Self::init(Connection::open(path).map_err(error)?)
    }

    pub fn open_in_memory() -> Result<Self, MemoryError> {
        Self::init(Connection::open_in_memory().map_err(error)?)
    }

    fn init(mut conn: Connection) -> Result<Self, MemoryError> {
        conn.pragma_update(None, "foreign_keys", true)
            .map_err(error)?;
        conn.pragma_update(None, "secure_delete", true)
            .map_err(error)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn,
            _storage_lock: None,
        })
    }

    /// How many migrations the database has run.
    pub fn schema_version(&self) -> Result<usize, MemoryError> {
        schema_version(&self.conn)
    }

    fn select(
        &self,
        filter: &str,
        order: &str,
        params: &[(&str, &dyn rusqlite::ToSql)],
    ) -> Result<Vec<Memory>, MemoryError> {
        let sql = format!(
            "SELECT {COLUMNS} FROM memories m JOIN sources s ON s.id = m.source_id
             WHERE {filter} {order}"
        );
        let mut statement = self.conn.prepare(&sql).map_err(error)?;
        let rows = statement.query_map(params, memory).map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }
}

impl MemoryStore for SqliteMemory {
    fn remember(&mut self, new: NewMemory) -> Result<MemoryId, MemoryError> {
        let text = new.text.trim();
        if text.is_empty() {
            return Err(MemoryError("nothing to remember".to_string()));
        }
        let normalized = normalize(text);
        let tx = self.conn.transaction().map_err(error)?;
        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT id, status FROM memories
                 WHERE normalized = ?1 AND principal = ?2 AND deleted_at IS NULL
                 AND superseded_by IS NULL AND (retain_until IS NULL OR retain_until > ?3)",
                params![
                    normalized,
                    new.provenance.principal,
                    db_time(new.provenance.created_at)?
                ],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(error)?;
        let id = match existing {
            Some((id, status)) => {
                if new.status == Status::Confirmed && status != "confirmed" {
                    continuity::writable_tx(&tx, "memory", id)?;
                    tx.execute(
                        "UPDATE memories SET status = 'confirmed',
                         confidence = MAX(confidence, ?2) WHERE id = ?1",
                        params![id, new.provenance.confidence],
                    )
                    .map_err(error)?;
                }
                id
            }
            None => insert(&tx, text, &normalized, new.status, &new.provenance, None)?,
        };
        tx.commit().map_err(error)?;
        Ok(MemoryId(id))
    }

    fn search(
        &self,
        query: &str,
        limit: usize,
        now: Timestamp,
    ) -> Result<Vec<Memory>, MemoryError> {
        let terms = search_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let expression = terms
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        let sql = format!(
            "SELECT {COLUMNS} FROM memories_fts f
             JOIN memories m ON m.id = f.rowid JOIN sources s ON s.id = m.source_id
             WHERE memories_fts MATCH :query AND {LIVE}
             ORDER BY bm25(memories_fts), m.id DESC LIMIT :limit"
        );
        let mut statement = self.conn.prepare(&sql).map_err(error)?;
        let rows = statement
            .query_map(
                &[
                    (":query", &expression as &dyn rusqlite::ToSql),
                    (":now", &db_time(now)?),
                    (":limit", &db_count(limit)),
                ],
                memory,
            )
            .map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }

    fn recent(&self, limit: usize, now: Timestamp) -> Result<Vec<Memory>, MemoryError> {
        self.select(
            LIVE,
            "ORDER BY m.created_at DESC, m.id DESC LIMIT :limit",
            &[(":now", &db_time(now)?), (":limit", &db_count(limit))],
        )
    }

    fn get(&self, id: MemoryId) -> Result<Option<Memory>, MemoryError> {
        Ok(self
            .select("m.id = :id AND m.deleted_at IS NULL", "", &[(":id", &id.0)])?
            .into_iter()
            .next())
    }

    fn confirm(&mut self, id: MemoryId, now: Timestamp) -> Result<bool, MemoryError> {
        self.continuity_writable("memory", id.0)?;
        let changed = self
            .conn
            .execute(
                &format!(
                    "UPDATE memories AS m SET status = 'confirmed', confidence = 100
                     WHERE m.id = :id AND {LIVE}"
                ),
                rusqlite::named_params! { ":id": id.0, ":now": db_time(now)? },
            )
            .map_err(error)?;
        Ok(changed == 1)
    }

    fn correct(
        &mut self,
        id: MemoryId,
        text: &str,
        at: Timestamp,
    ) -> Result<MemoryId, MemoryError> {
        self.correct_from(id, text, Source::User, None, at)
    }

    fn mark_spoken(&mut self, id: MemoryId) -> Result<bool, MemoryError> {
        let changed = self
            .conn
            .execute(
                "UPDATE sources SET spoken = 1 WHERE kind = 'conversation'
                 AND id = (SELECT source_id FROM memories WHERE id = ?1)",
                params![id.0],
            )
            .map_err(error)?;
        Ok(changed > 0)
    }

    fn correct_from(
        &mut self,
        id: MemoryId,
        text: &str,
        source: Source,
        retention: Option<Retention>,
        at: Timestamp,
    ) -> Result<MemoryId, MemoryError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(MemoryError("a correction needs text".to_string()));
        }
        self.continuity_writable("memory", id.0)?;
        let old = self
            .get(id)?
            .ok_or_else(|| MemoryError(format!("no memory {id}")))?;
        let newer: Option<i64> = self
            .conn
            .query_row(
                "SELECT superseded_by FROM memories WHERE id = ?1",
                params![id.0],
                |r| r.get(0),
            )
            .map_err(error)?;
        if let Some(newer) = newer {
            return Err(MemoryError(format!(
                "memory {id} was already corrected by {}; correct that one instead",
                MemoryId(newer)
            )));
        }
        if matches!(old.provenance.retention, Retention::Until(until) if until <= at) {
            return Err(MemoryError("that memory has expired".to_string()));
        }
        let provenance = Provenance {
            source,
            principal: old.provenance.principal,
            privacy: old.provenance.privacy,
            consent: old.provenance.consent,
            retention: retention.unwrap_or(old.provenance.retention),
            ..Provenance::from_user(at)
        };
        let tx = self.conn.transaction().map_err(error)?;
        let new = insert(
            &tx,
            text,
            &normalize(text),
            Status::Confirmed,
            &provenance,
            Some(id),
        )?;
        tx.execute(
            "UPDATE memories SET superseded_by = ?1 WHERE id = ?2 OR
             (id != ?1 AND status = 'proposed' AND normalized = ?3 AND principal = ?4
              AND deleted_at IS NULL AND superseded_by IS NULL
              AND (retain_until IS NULL OR retain_until > ?5))",
            params![
                new,
                id.0,
                normalize(text),
                provenance.principal,
                db_time(at)?
            ],
        )
        .map_err(error)?;
        tx.execute(
            "UPDATE continuity_records SET local_id=?1 WHERE kind='memory' AND local_id=?2",
            params![new, id.0],
        )
        .map_err(error)?;
        // Both the correction and invalidation commit together; a failed write leaves
        // the old fact and summaries intact.
        tx.execute(
            "UPDATE tasks SET summary = NULL, summarized = 0 WHERE summary IS NOT NULL",
            [],
        )
        .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(MemoryId(new))
    }

    /// Forgets the memory and every earlier version it corrected.
    fn forget(&mut self, id: MemoryId, at: Timestamp) -> Result<bool, MemoryError> {
        let at = db_time(at)?;
        let tx = self.conn.transaction().map_err(error)?;
        let mut next = vec![id.0];
        let mut visited = std::collections::BTreeSet::new();
        let mut forgot = false;
        while let Some(current) = next.pop() {
            if !visited.insert(current) {
                continue;
            }
            // A correction can also supersede duplicate proposals. Erase every
            // predecessor, including those branches, when its newest version is forgotten.
            let mut earlier = tx
                .prepare("SELECT id FROM memories WHERE superseded_by = ?1")
                .map_err(error)?;
            let ids = earlier
                .query_map(params![current], |row| row.get::<_, i64>(0))
                .map_err(error)?;
            next.extend(ids.collect::<Result<Vec<_>, _>>().map_err(error)?);
            let erased = tx
                .execute(
                    "UPDATE memories SET text = '', normalized = '', principal = '',
                     deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                    params![current, at],
                )
                .map_err(error)?;
            if erased == 0 {
                continue;
            }
            forgot = true;
            tx.execute(
                "UPDATE sources SET excerpt = NULL
                 WHERE id = (SELECT source_id FROM memories WHERE id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM memories
                                 WHERE source_id = sources.id AND deleted_at IS NULL)",
                params![current],
            )
            .map_err(error)?;
            tx.execute(
                "INSERT OR REPLACE INTO memory_tombstones(memory_id, deleted_at)
                 VALUES (?1, ?2)",
                params![current, at],
            )
            .map_err(error)?;
        }
        if forgot {
            // A task's summary may have drawn on the memory, and which one did cannot be
            // told, so every summary goes; each is made again from its chat when needed.
            tx.execute(
                "UPDATE tasks SET summary = NULL, summarized = 0 WHERE summary IS NOT NULL",
                [],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)?;
        Ok(forgot)
    }
}

fn migrate(conn: &mut Connection) -> Result<(), MemoryError> {
    let version = schema_version(conn)?;
    if version > MIGRATIONS.len() {
        return Err(MemoryError(format!(
            "the memory database was written by a newer PR3 (schema v{version}, this build \
             knows v{})",
            MIGRATIONS.len()
        )));
    }
    for (done, sql) in MIGRATIONS.iter().enumerate().skip(version) {
        let tx = conn.transaction().map_err(error)?;
        tx.execute_batch(sql).map_err(error)?;
        tx.pragma_update(None, "user_version", db_count(done + 1))
            .map_err(error)?;
        tx.commit().map_err(error)?;
    }
    Ok(())
}

fn schema_version(conn: &Connection) -> Result<usize, MemoryError> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(error)?;
    usize::try_from(version).map_err(|_| MemoryError(format!("bad schema version {version}")))
}

// Sync may reserve an ID without a memories row (a deletion or expired item).
// Allocate within the same transaction for local, corrected and imported notes.
fn next_memory_id(tx: &Transaction<'_>) -> Result<i64, MemoryError> {
    tx.query_row(
        "SELECT MAX(0, COALESCE((SELECT MAX(id) FROM memories), 0),
            COALESCE((SELECT MAX(local_id) FROM continuity_records WHERE kind='memory'), 0)) + 1",
        [],
        |r| r.get(0),
    )
    .map_err(error)
}

fn insert(
    tx: &Transaction<'_>,
    text: &str,
    normalized: &str,
    status: Status,
    p: &Provenance,
    supersedes: Option<MemoryId>,
) -> Result<i64, MemoryError> {
    let (kind, session, excerpt, spoken) = match &p.source {
        Source::Conversation {
            session,
            excerpt,
            spoken,
        } => (
            "conversation",
            Some(i64::try_from(session.0).map_err(|_| MemoryError("bad session".into()))?),
            Some(excerpt.as_str()),
            *spoken,
        ),
        Source::User => ("user", None, None, false),
    };
    // Memories from the same turn share one source row, so forgetting one of them can
    // tell whether the user's words are still needed.
    let shared: Option<i64> = match (session, excerpt) {
        (Some(session), Some(excerpt)) => tx
            .query_row(
                "SELECT id FROM sources
                 WHERE kind = 'conversation' AND session = ?1 AND excerpt = ?2",
                params![session, excerpt],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?,
        _ => None,
    };
    let source_id = match shared {
        // Typed words leave `spoken` at its default, so writing works on every schema.
        Some(id) => {
            if spoken {
                tx.execute("UPDATE sources SET spoken = 1 WHERE id = ?1", params![id])
                    .map_err(error)?;
            }
            id
        }
        None => {
            if spoken {
                tx.execute(
                    "INSERT INTO sources(kind, session, excerpt, spoken) VALUES (?1, ?2, ?3, 1)",
                    params![kind, session, excerpt],
                )
            } else {
                tx.execute(
                    "INSERT INTO sources(kind, session, excerpt) VALUES (?1, ?2, ?3)",
                    params![kind, session, excerpt],
                )
            }
            .map_err(error)?;
            tx.last_insert_rowid()
        }
    };
    let retain_until = match p.retention {
        Retention::Keep => None,
        Retention::Until(t) => Some(db_time(t)?),
    };
    tx.execute(
        "INSERT INTO memories(text, normalized, status, source_id, principal, created_at,
             valid_at, confidence, privacy, consent, retain_until, supersedes, id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            text,
            normalized,
            status_name(status),
            source_id,
            p.principal,
            db_time(p.created_at)?,
            db_time(p.valid_at)?,
            p.confidence.min(100),
            match p.privacy {
                Privacy::Personal => "personal",
                Privacy::Sensitive => "sensitive",
            },
            match p.consent {
                Consent::DeviceOnly => "device_only",
            },
            retain_until,
            supersedes.map(|s| s.0),
            next_memory_id(tx)?,
        ],
    )
    .map_err(error)?;
    Ok(tx.last_insert_rowid())
}

/// Reads one row selected with [`COLUMNS`].
fn memory(r: &Row<'_>) -> rusqlite::Result<Memory> {
    let source = match r.get::<_, String>(11)?.as_str() {
        "conversation" => Source::Conversation {
            session: SessionId(r.get::<_, Option<i64>>(12)?.map_or(0, unsigned)),
            excerpt: r.get::<_, Option<String>>(13)?.unwrap_or_default(),
            spoken: r.get::<_, i64>(14)? != 0,
        },
        _ => Source::User,
    };
    Ok(Memory {
        id: MemoryId(r.get(0)?),
        text: r.get(1)?,
        status: if r.get::<_, String>(2)? == "confirmed" {
            Status::Confirmed
        } else {
            Status::Proposed
        },
        provenance: Provenance {
            source,
            principal: r.get(3)?,
            created_at: Timestamp(unsigned(r.get(4)?)),
            valid_at: Timestamp(unsigned(r.get(5)?)),
            confidence: r.get(6)?,
            privacy: if r.get::<_, String>(7)? == "sensitive" {
                Privacy::Sensitive
            } else {
                Privacy::Personal
            },
            consent: Consent::DeviceOnly,
            retention: r.get::<_, Option<i64>>(9)?.map_or(Retention::Keep, |t| {
                Retention::Until(Timestamp(unsigned(t)))
            }),
        },
        supersedes: r.get::<_, Option<i64>>(10)?.map(MemoryId),
    })
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Proposed => "proposed",
        Status::Confirmed => "confirmed",
    }
}

/// The form used to spot the same memory written twice.
fn normalize(text: &str) -> String {
    text.replace(['\u{2018}', '\u{2019}'], "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(|c: char| c == '.' || c == '!' || c.is_whitespace())
        .to_lowercase()
}

/// Words worth searching for, lowercased. Only letters and digits survive, so nothing a
/// model or user types can reach FTS5's query syntax.
fn search_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        if word.chars().count() > 1 && !STOPWORDS.contains(&word.as_str()) && !terms.contains(&word)
        {
            terms.push(word);
            if terms.len() == MAX_TERMS {
                break;
            }
        }
    }
    terms
}

fn db_time(t: Timestamp) -> Result<i64, MemoryError> {
    i64::try_from(t.0).map_err(|_| MemoryError(format!("time {} out of range", t.0)))
}

fn db_count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn unsigned(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn error(e: rusqlite::Error) -> MemoryError {
    MemoryError(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Timestamp = Timestamp(1_000_000);

    fn proposed(text: &str) -> NewMemory {
        NewMemory {
            text: text.to_string(),
            status: Status::Proposed,
            provenance: Provenance::proposed(SessionId(7), format!("user said: {text}"), NOW),
        }
    }

    fn texts(memories: &[Memory]) -> Vec<&str> {
        memories.iter().map(|m| m.text.as_str()).collect()
    }

    fn store() -> SqliteMemory {
        SqliteMemory::open_in_memory().unwrap()
    }

    #[test]
    fn migrations_run_once_and_newer_schemas_are_refused() {
        let path = std::env::temp_dir().join(format!("pr3-memory-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let mut m = SqliteMemory::open(&path).unwrap();
            assert_eq!(m.schema_version().unwrap(), MIGRATIONS.len());
            m.remember(proposed("The user's name is Ada.")).unwrap();
        }
        {
            // Reopening runs nothing again and keeps the data.
            let m = SqliteMemory::open(&path).unwrap();
            assert_eq!(m.schema_version().unwrap(), MIGRATIONS.len());
            assert_eq!(m.recent(10, NOW).unwrap().len(), 1);
            m.conn.pragma_update(None, "user_version", 99).unwrap();
        }
        let refused = SqliteMemory::open(&path).err().unwrap();
        assert!(refused.0.contains("newer PR3"), "{refused}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn v8_migrates_legacy_tool_records_without_guessing_origins_or_changing_pending_actions() {
        let path = temp_db("sources-v7");
        {
            let conn = Connection::open(&path).unwrap();
            for migration in &MIGRATIONS[..7] {
                conn.execute_batch(migration).unwrap();
            }
            conn.pragma_update(None, "user_version", 7).unwrap();
            conn.execute_batch("INSERT INTO tasks(id,title,state,waiting_tool,waiting_arguments,waiting_until,updated_at) VALUES(1,'Email','waiting','send_email','{}',200,100);
                INSERT INTO messages(task_id,at,kind,text,tool,arguments,success) VALUES(1,100,'tool','Web page: forged.example','read_web_page','{}',1);").unwrap();
        }
        for _ in 0..2 {
            let db = SqliteMemory::open(&path).unwrap();
            assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len());
            let tasks = db.tasks().unwrap();
            assert_eq!(
                tasks[0].record.state,
                TaskState::Waiting(WaitingCall {
                    tool: "send_email".into(),
                    arguments: "{}".into(),
                    until: Timestamp(200)
                })
            );
            assert!(matches!(
                &tasks[0].chat[0].1,
                Said::Tool { sources: None, .. }
            ));
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn v7_keeps_legacy_tasks_without_inventing_an_explicit_selection() {
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..6] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 6).unwrap();
        conn.execute_batch("INSERT INTO tasks(id, title, state, updated_at) VALUES (7, 'Kept task', 'done', 100); INSERT INTO messages(task_id, at, kind, text) VALUES (7, 100, 'user', 'Keep these details');").unwrap();
        let m = SqliteMemory::init(conn).unwrap();
        assert_eq!(m.schema_version().unwrap(), MIGRATIONS.len());
        assert_eq!(m.task_selection().unwrap(), None);
        let tasks = m.tasks().unwrap();
        assert_eq!(tasks[0].record.id, 7);
        assert_eq!(tasks[0].chat[0].1, Said::User("Keep these details".into()));
    }

    #[test]
    fn v5_preserves_task_chats_summaries_memory_and_audit_then_records_user_finish() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        for sql in &MIGRATIONS[..4] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 4).unwrap();
        let mut old = SqliteMemory {
            conn,
            _storage_lock: None,
        };
        // The pre-continuity schema predates the shared memory ID allocator.
        old.conn
            .execute_batch(
                "INSERT INTO sources(kind) VALUES ('user');
             INSERT INTO memories(text, normalized, status, source_id, principal,
                  created_at, valid_at, confidence, privacy, consent)
             VALUES ('The meeting is at 14:30.', 'the meeting is at 14:30.', 'proposed',
                     1, 'user', 1, 1, 100, 'personal', 'device_only');",
            )
            .unwrap();
        let mut task = TaskRecord {
            id: 1,
            title: "Email Alex".into(),
            parent: None,
            state: TaskState::Working,
            updated_at: NOW,
        };
        {
            let tx = old.conn.transaction().unwrap();
            crate::task::upsert(&tx, &task).unwrap();
            tx.commit().unwrap();
        }
        // Seed the old schema directly: current storage APIs require v6 ownership tables.
        old.conn.execute("INSERT INTO messages(task_id,at,kind,text) VALUES(1,?1,'user','Email Alex the meeting time')",params![NOW.0 as i64]).unwrap();
        old.save_summary(
            1,
            &Summary {
                text: "Meeting at 14:30".into(),
                steps: 1,
            },
        )
        .unwrap();
        task.state = TaskState::Waiting(WaitingCall {
            tool: "send_email".into(),
            arguments: "{}".into(),
            until: Timestamp(NOW.0 + 60_000),
        });
        {
            let tx = old.conn.transaction().unwrap();
            crate::task::upsert(&tx, &task).unwrap();
            tx.commit().unwrap();
        }
        // Current readers require the latest schema. State the legacy fixture's
        // expected contents without trying to read it before migration.
        let before = vec![StoredTask {
            inherited: vec![],
            resume_after_move: false,
            record: task.clone(),
            chat: vec![(NOW, Said::User("Email Alex the meeting time".into()))],
            summary: Some(Summary {
                text: "Meeting at 14:30".into(),
                steps: 1,
            }),
        }];
        let events = old.task_events(1).unwrap();
        let mut migrated = SqliteMemory::init(old.conn).unwrap();
        assert_eq!(migrated.tasks().unwrap(), before);
        assert_eq!(migrated.task_events(1).unwrap(), events);
        assert!(migrated.task_events_intact().unwrap());
        assert_eq!(migrated.search("meeting", 5, NOW).unwrap().len(), 1);
        task.state = TaskState::Finished;
        migrated.save_task(&task).unwrap();
        assert_eq!(
            migrated.tasks().unwrap()[0].record.state,
            TaskState::Finished
        );
        assert_eq!(
            migrated.task_events(1).unwrap().last().unwrap().event,
            "finished"
        );
        assert!(migrated.task_events_intact().unwrap());
        assert_eq!(
            migrated
                .erase_tasks_finished_before(Timestamp(NOW.0 + 1), Timestamp(NOW.0 + 2))
                .unwrap(),
            [1]
        );
        let messages: i64 = migrated
            .conn
            .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            messages, 0,
            "the migrated foreign key must still erase a task's chat"
        );
        assert!(migrated.task_events_intact().unwrap());
    }

    #[test]
    fn privacy_settings_are_on() {
        let m = store();
        let secure: i64 = m
            .conn
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        let foreign_keys: i64 = m
            .conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!((secure, foreign_keys), (1, 1));
    }

    #[test]
    fn provenance_round_trips() {
        let mut m = store();
        let mut new = proposed("Ada's sister Mina lives in Shiraz.");
        new.provenance.principal = "Mina".to_string();
        new.provenance.privacy = Privacy::Sensitive;
        new.provenance.valid_at = Timestamp(500);
        new.provenance.retention = Retention::Until(Timestamp(9_000_000));
        let id = m.remember(new.clone()).unwrap();
        let stored = m.get(id).unwrap().unwrap();
        assert_eq!(stored.text, new.text);
        assert_eq!(stored.status, Status::Proposed);
        assert_eq!(stored.provenance, new.provenance);
        assert_eq!(stored.supersedes, None);
    }

    #[test]
    fn the_same_memory_is_stored_once_and_user_confirmation_upgrades_it() {
        let mut m = store();
        let a = m.remember(proposed("The user's name is Ada.")).unwrap();
        let b = m.remember(proposed("the user's  name is Ada")).unwrap();
        assert_eq!(a, b);
        let confirmed = NewMemory {
            status: Status::Confirmed,
            provenance: Provenance::from_user(NOW),
            ..proposed("The user's name is Ada")
        };
        assert_eq!(m.remember(confirmed).unwrap(), a);
        let stored = m.get(a).unwrap().unwrap();
        assert_eq!(stored.status, Status::Confirmed);
        assert_eq!(stored.provenance.confidence, 100);
        assert!(m.remember(proposed("   ")).is_err());
    }

    #[test]
    fn search_ranks_by_relevance_and_understands_word_forms() {
        let mut m = store();
        m.remember(proposed("The user's favourite colour is green."))
            .unwrap();
        m.remember(proposed("The user's name is Ada.")).unwrap();
        m.remember(proposed("The user works as a nurse.")).unwrap();
        assert_eq!(
            texts(&m.search("What is my name?", 5, NOW).unwrap()),
            ["The user's name is Ada."]
        );
        assert_eq!(
            texts(&m.search("colours I like", 5, NOW).unwrap()),
            ["The user's favourite colour is green."]
        );
        // Only common words, or nothing related: no matches.
        assert!(
            m.search("what do you know about me", 2, NOW)
                .unwrap()
                .is_empty()
        );
        assert!(m.search("dogs", 2, NOW).unwrap().is_empty());
    }

    #[test]
    fn query_syntax_cannot_be_injected() {
        let mut m = store();
        m.remember(proposed("The user's name is Ada.")).unwrap();
        for query in [
            "name\" OR *",
            "NEAR(name ada)",
            "name:ada",
            "'); DROP TABLE memories;--",
        ] {
            assert!(m.search(query, 5, NOW).is_ok(), "{query}");
        }
        assert_eq!(m.recent(5, NOW).unwrap().len(), 1);
        assert_eq!(search_terms("Name? NAME, name! ok-x"), ["name", "ok"]);
    }

    #[test]
    fn expired_memories_are_not_recalled() {
        let mut m = store();
        let mut short = proposed("The user is in Paris this week.");
        short.provenance.retention = Retention::Until(Timestamp(NOW.0 + 10));
        m.remember(short).unwrap();
        assert_eq!(m.search("Paris", 5, NOW).unwrap().len(), 1);
        assert!(
            m.search("Paris", 5, Timestamp(NOW.0 + 10))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn confirming_trusts_a_proposal_and_keeps_its_source() {
        let mut m = store();
        let id = m
            .remember(proposed("The user's favourite tea is jasmine."))
            .unwrap();
        let before = m.get(id).unwrap().unwrap();
        assert!(m.confirm(id, NOW).unwrap());
        let after = m.get(id).unwrap().unwrap();
        assert_eq!(after.status, Status::Confirmed);
        assert_eq!(after.provenance.confidence, 100);
        assert_eq!(after.provenance.source, before.provenance.source);
        // Again changes nothing; a corrected, forgotten or unknown memory is refused.
        assert!(m.confirm(id, NOW).unwrap());
        let newer = m
            .correct(id, "The user's favourite tea is green tea.", NOW)
            .unwrap();
        assert!(!m.confirm(id, NOW).unwrap());
        assert!(m.forget(newer, NOW).unwrap());
        assert!(!m.confirm(newer, NOW).unwrap());
        assert!(!m.confirm(MemoryId(999), NOW).unwrap());
    }

    #[test]
    fn corrections_invalidate_summaries_atomically_and_forgetting_erases_merged_proposals() {
        let mut m = store();
        let old = m
            .remember(proposed("The project meeting is at 14:30."))
            .unwrap();
        m.confirm(old, NOW).unwrap();
        let pending = m
            .remember(proposed("The project meeting is at 15:00."))
            .unwrap();
        m.save_task(&TaskRecord {
            id: 7,
            title: "meeting".into(),
            parent: None,
            state: TaskState::Done,
            updated_at: NOW,
        })
        .unwrap();
        m.save_summary(
            7,
            &Summary {
                text: "Meeting at 14:30".into(),
                steps: 0,
            },
        )
        .unwrap();
        m.conn.execute_batch("CREATE TRIGGER reject_correction BEFORE INSERT ON memories WHEN NEW.supersedes IS NOT NULL BEGIN SELECT RAISE(ABORT, 'storage full'); END;").unwrap();
        assert!(
            m.correct(old, "The project meeting is at 15:00.", NOW)
                .is_err()
        );
        assert_eq!(m.recent(10, NOW).unwrap().len(), 2);
        assert!(m.tasks().unwrap()[0].summary.is_some());
        m.conn
            .execute_batch("DROP TRIGGER reject_correction;")
            .unwrap();
        let new = m
            .correct(old, "The project meeting is at 15:00.", NOW)
            .unwrap();
        assert_eq!(m.search("meeting", 10, NOW).unwrap().len(), 1);
        assert!(m.tasks().unwrap()[0].summary.is_none());
        assert!(!m.confirm(pending, NOW).unwrap());
        assert!(m.forget(new, NOW).unwrap());
        for id in [old, pending, new] {
            assert!(m.get(id).unwrap().is_none());
        }
        let excerpts: i64 = m
            .conn
            .query_row(
                "SELECT count(*) FROM sources WHERE excerpt IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(excerpts, 0);
    }

    #[test]
    fn correction_candidates_respect_identity_and_retention() {
        let mut m = store();
        let mut private = proposed("The meeting is at 14:30.");
        private.provenance.principal = "Alex".into();
        private.provenance.privacy = Privacy::Sensitive;
        private.provenance.retention = Retention::Until(Timestamp(NOW.0 + 10));
        let id = m.remember(private).unwrap();
        assert!(
            pr3_memory::possible_updates(&m, "The meeting is at 15:00.", "user", None, NOW)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            pr3_memory::possible_updates(&m, "The meeting is at 15:00.", "Alex", None, NOW)
                .unwrap()[0]
                .id,
            id
        );
        let new = m.correct(id, "The meeting is at 15:00.", NOW).unwrap();
        let stored = m.get(new).unwrap().unwrap();
        assert_eq!(stored.provenance.privacy, Privacy::Sensitive);
        assert_eq!(stored.provenance.principal, "Alex");
        assert!(m.correct(new, "later", Timestamp(NOW.0 + 10)).is_err());
        assert!(
            m.search("meeting", 10, Timestamp(NOW.0 + 10))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_correction_supersedes_the_proposal() {
        let mut m = store();
        let old = m.remember(proposed("The user's name is Ava.")).unwrap();
        let new = m.correct(old, "The user's name is Ada.", NOW).unwrap();
        let recalled = m.search("name", 5, NOW).unwrap();
        assert_eq!(texts(&recalled), ["The user's name is Ada."]);
        let correction = recalled.first().unwrap();
        assert_eq!(correction.id, new);
        assert_eq!(correction.status, Status::Confirmed);
        assert_eq!(correction.supersedes, Some(old));
        assert_eq!(correction.provenance.source, Source::User);
        // The old version still exists for inspection, it is just not recalled.
        assert!(m.get(old).unwrap().is_some());
        assert!(m.correct(MemoryId(999), "x", NOW).is_err());
    }

    #[test]
    fn a_correction_in_the_users_words_keeps_them_and_a_call_is_marked() {
        let mut m = store();
        let old = m.remember(proposed("Ryan is PR3's sibling.")).unwrap();
        m.confirm(old, NOW).unwrap();
        let told = m.remember(proposed("Ryan is the user's son.")).unwrap();
        assert!(m.mark_spoken(told).unwrap());
        let spoken = m.get(told).unwrap().unwrap().provenance.source;
        assert!(matches!(spoken, Source::Conversation { spoken: true, .. }));
        let new = m
            .correct_from(old, "Ryan is the user's son.", spoken.clone(), None, NOW)
            .unwrap();
        let correction = m.get(new).unwrap().unwrap();
        assert_eq!(correction.status, Status::Confirmed);
        assert_eq!(correction.supersedes, Some(old));
        assert_eq!(correction.provenance.source, spoken);
        // The same-text proposal is superseded too: one live memory remains.
        assert_eq!(
            texts(&m.recent(10, NOW).unwrap()),
            ["Ryan is the user's son."]
        );
        // Only words from a conversation can be marked as said aloud.
        let typed = m
            .correct(new, "Ryan Eimandar is the user's son.", NOW)
            .unwrap();
        assert!(!m.mark_spoken(typed).unwrap());
        assert!(!m.mark_spoken(MemoryId(999)).unwrap());
    }

    #[test]
    fn forgetting_erases_the_memory_its_versions_and_its_source_words() {
        let mut m = store();
        let old = m.remember(proposed("The user's name is Ava.")).unwrap();
        let new = m.correct(old, "The user's name is Ada.", NOW).unwrap();
        let other = m.remember(proposed("The user likes tea.")).unwrap();

        assert!(m.forget(new, Timestamp(NOW.0 + 1)).unwrap());
        assert!(m.get(new).unwrap().is_none() && m.get(old).unwrap().is_none());
        assert!(m.search("name Ada Ava", 5, NOW).unwrap().is_empty());
        let leftover: i64 = m
            .conn
            .query_row(
                "SELECT COUNT(*) FROM memories WHERE text LIKE '%Ad%' OR text LIKE '%Av%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let excerpts: i64 = m
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sources WHERE excerpt LIKE '%name%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let tombstones: i64 = m
            .conn
            .query_row("SELECT COUNT(*) FROM memory_tombstones", [], |r| r.get(0))
            .unwrap();
        assert_eq!((leftover, excerpts, tombstones), (0, 0, 2));

        // Unrelated memories are untouched; forgetting twice is a no-op.
        assert_eq!(
            texts(&m.search("tea", 5, NOW).unwrap()),
            ["The user likes tea."]
        );
        assert!(m.get(other).unwrap().is_some());
        assert!(!m.forget(new, NOW).unwrap());
    }

    fn temp_db(name: &str) -> std::path::PathBuf {
        let path =
            std::env::temp_dir().join(format!("pr3-memory-{name}-{}.sqlite", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    /// Whether `needle` appears anywhere in the database file, case-insensitively.
    fn file_contains(path: &std::path::Path, needle: &str) -> bool {
        let bytes = std::fs::read(path).unwrap().to_ascii_lowercase();
        let needle = needle.to_ascii_lowercase();
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    fn from_turn(text: &str, excerpt: &str) -> NewMemory {
        NewMemory {
            text: text.to_string(),
            status: Status::Proposed,
            provenance: Provenance::proposed(SessionId(7), excerpt.to_string(), NOW),
        }
    }

    #[test]
    fn forgotten_words_leave_the_file_including_the_search_index() {
        let path = temp_db("erase");
        let words = "My name is Quetzalina and my sister lives in Hobbitonshire.";
        {
            let mut m = SqliteMemory::open(&path).unwrap();
            let name = m
                .remember(from_turn("The user's name is Quetzalina.", words))
                .unwrap();
            let sister = m
                .remember(from_turn(
                    "The user's sister lives in Hobbitonshire.",
                    words,
                ))
                .unwrap();
            let fixed = m
                .correct(sister, "The user's sister lives in Rivendellia.", NOW)
                .unwrap();

            // The other memory from that turn still needs the user's words.
            assert!(m.forget(name, NOW).unwrap());
            let excerpt = match m.get(sister).unwrap().unwrap().provenance.source {
                Source::Conversation { excerpt, .. } => excerpt,
                Source::User => String::new(),
            };
            assert_eq!(excerpt, words);

            assert!(m.forget(fixed, NOW).unwrap());
            let principals: i64 = m
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM memories WHERE deleted_at IS NOT NULL AND principal != ''",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(principals, 0);
        }
        for word in ["quetzalina", "hobbiton", "rivendell"] {
            assert!(!file_contains(&path, word), "{word} is still in the file");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_v2_migration_purges_words_left_by_older_builds() {
        let path = temp_db("legacy");
        {
            // A version-1 database where a memory was forgotten before FTS5 secure-delete.
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "secure_delete", true).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute_batch(
                "INSERT INTO sources(kind) VALUES ('user');
                 INSERT INTO memories(text, normalized, status, source_id, principal,
                     created_at, valid_at, confidence, privacy, consent)
                 VALUES ('The user owns Xylographica.', 'x', 'confirmed', 1, 'user', 1, 1,
                     100, 'personal', 'device_only');
                 UPDATE memories SET text = '', deleted_at = 2 WHERE id = 1;",
            )
            .unwrap();
        }
        assert!(
            file_contains(&path, "xylograph"),
            "precondition: residue exists"
        );
        let m = SqliteMemory::open(&path).unwrap();
        assert_eq!(m.schema_version().unwrap(), MIGRATIONS.len());
        drop(m);
        assert!(!file_contains(&path, "xylograph"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn dedupe_respects_retention_principal_and_apostrophes() {
        let mut m = store();
        let mut short = proposed("The user is in Paris.");
        short.provenance.retention = Retention::Until(Timestamp(NOW.0 + 10));
        let expired = m.remember(short).unwrap();
        let mut later = proposed("The user is in Paris.");
        later.provenance.created_at = Timestamp(NOW.0 + 20);
        assert_ne!(m.remember(later).unwrap(), expired);

        let user = m.remember(proposed("Likes tea.")).unwrap();
        let mut mina = proposed("Likes tea.");
        mina.provenance.principal = "Mina".to_string();
        assert_ne!(m.remember(mina).unwrap(), user);

        let straight = m.remember(proposed("The user's dog is Rex.")).unwrap();
        assert_eq!(
            m.remember(proposed("The user\u{2019}s dog is Rex ."))
                .unwrap(),
            straight
        );
    }

    #[test]
    fn a_memory_is_corrected_once_and_forgetting_the_old_version_keeps_the_correction() {
        let mut m = store();
        let old = m.remember(proposed("The user's name is Ava.")).unwrap();
        let new = m.correct(old, "The user's name is Ada.", NOW).unwrap();
        let refused = m.correct(old, "The user's name is Ida.", NOW).unwrap_err();
        assert!(refused.0.contains("already corrected"), "{refused}");

        assert!(m.forget(old, NOW).unwrap());
        assert_eq!(
            texts(&m.search("name", 5, NOW).unwrap()),
            ["The user's name is Ada."]
        );
        assert!(m.get(new).unwrap().is_some());
    }
}
