//! Task-owned research snapshots. Deleting a task cascades to every saved source.
//! Imported documents remain the authority for local passages; no remote sync.
use crate::{SqliteMemory, error};
use pr3_memory::MemoryError;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub(crate) const MIGRATION: &str = "
CREATE TABLE research_runs(task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
 topic TEXT NOT NULL, web INTEGER NOT NULL, search_state TEXT NOT NULL, search_error TEXT, searches INTEGER NOT NULL DEFAULT 0);
CREATE TABLE research_candidates(task INTEGER NOT NULL REFERENCES research_runs(task) ON DELETE CASCADE,
 id TEXT NOT NULL, url TEXT NOT NULL, title TEXT NOT NULL, snippet TEXT NOT NULL,
 PRIMARY KEY(task,id));
CREATE TABLE research_sources(task INTEGER NOT NULL REFERENCES research_runs(task) ON DELETE CASCADE,
 source TEXT NOT NULL, title TEXT NOT NULL, location TEXT NOT NULL, text TEXT NOT NULL,
 captured_at INTEGER NOT NULL, document INTEGER REFERENCES documents(id) ON DELETE CASCADE,
 PRIMARY KEY(task,source));
CREATE TABLE research_settings(name TEXT PRIMARY KEY, value TEXT NOT NULL);
";
/// v15: checked web findings a later research task may cite as dated evidence (docs
/// RFC-003). Each belongs to the task whose report established it and goes with it.
pub(crate) const FINDINGS_MIGRATION: &str = "
CREATE TABLE research_findings(id INTEGER PRIMARY KEY AUTOINCREMENT,
 task INTEGER NOT NULL REFERENCES research_runs(task) ON DELETE CASCADE,
 question TEXT NOT NULL, quote TEXT NOT NULL, passage TEXT NOT NULL, url TEXT NOT NULL,
 title TEXT NOT NULL, location TEXT NOT NULL, captured_at INTEGER NOT NULL, found_at INTEGER NOT NULL);
CREATE INDEX research_findings_task ON research_findings(task);
CREATE INDEX research_findings_url ON research_findings(url);
CREATE VIRTUAL TABLE research_findings_fts USING fts5(question, quote, title,
 content='research_findings', content_rowid='id', tokenize='unicode61');
INSERT INTO research_findings_fts(research_findings_fts,rank) VALUES('secure-delete',1);
CREATE TRIGGER research_findings_insert AFTER INSERT ON research_findings BEGIN
 INSERT INTO research_findings_fts(rowid,question,quote,title) VALUES(new.id,new.question,new.quote,new.title); END;
CREATE TRIGGER research_findings_delete AFTER DELETE ON research_findings BEGIN
 INSERT INTO research_findings_fts(research_findings_fts,rowid,question,quote,title)
 VALUES('delete',old.id,old.question,old.quote,old.title); END;
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchProvider {
    Tavily,
    Brave,
}
impl SearchProvider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tavily => "Tavily",
            Self::Brave => "Brave Search",
        }
    }
    fn setting(self) -> &'static str {
        match self {
            Self::Tavily => "tavily_key",
            Self::Brave => "brave_key",
        }
    }
    fn value(self) -> &'static str {
        match self {
            Self::Tavily => "tavily",
            Self::Brave => "brave",
        }
    }
}

/// Web sources a research task may list: three links from its question and five results.
pub const MAX_CANDIDATES: usize = 8;
/// The longest link kept as a web source.
pub const MAX_URL_BYTES: usize = 2048;
/// Findings kept across every task; the oldest go first.
const MAX_FINDINGS: i64 = 1000;
/// Saved passages per task, and their text: a page gives at most twelve parts of up to
/// 3,000 bytes, so a task can keep about thirty pages, a source being read in full.
const MAX_TASK_SOURCES: usize = 384;
const MAX_TASK_SOURCE_BYTES: usize = 1024 * 1024;
/// Saved passage text across every task.
const MAX_SOURCE_BYTES: i64 = 16 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Research {
    pub task: u64,
    pub topic: String,
    pub web: bool,
    pub search_state: String,
    pub search_error: Option<String>,
    pub searches: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub url: String,
    pub title: String,
    pub snippet: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evidence {
    pub source: String,
    pub title: String,
    pub location: String,
    pub text: String,
    pub captured_at: u64,
    pub document: Option<i64>,
}
/// A checked quotation from a web page, kept so a later task may cite it with its date.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFinding {
    /// The user's request the report answered.
    pub question: String,
    pub quote: String,
    /// The saved page part the quotation came from.
    pub passage: String,
    pub url: String,
    pub title: String,
    /// The part's location, as its research source gives it ("URL · part 2 of 5").
    pub location: String,
    /// When PR3 saved the page, not when the report was checked.
    pub captured_at: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub id: i64,
    /// The task whose report established it.
    pub task: u64,
    #[serde(flatten)]
    pub kept: NewFinding,
    pub found_at: u64,
}
const FINDING_COLUMNS: &str =
    "f.id,f.task,f.question,f.quote,f.passage,f.url,f.title,f.location,f.captured_at,f.found_at";
fn finding(r: &rusqlite::Row<'_>) -> rusqlite::Result<Finding> {
    Ok(Finding {
        id: r.get(0)?,
        task: crate::unsigned(r.get(1)?),
        kept: NewFinding {
            question: r.get(2)?,
            quote: r.get(3)?,
            passage: r.get(4)?,
            url: r.get(5)?,
            title: r.get(6)?,
            location: r.get(7)?,
            captured_at: crate::unsigned(r.get(8)?),
        },
        found_at: crate::unsigned(r.get(9)?),
    })
}
fn invalid(message: &str) -> MemoryError {
    MemoryError(message.into())
}

/// Moves task `from`'s research to `to`, for a split whose moved steps began it: the
/// run, its candidates and its saved sources, whose names say which task they belong
/// to. They are renamed for `to`, and so are the citations in `to`'s chat, so a moved
/// report still opens its sources and `from` is no longer a research task.
pub(crate) fn move_research(
    tx: &rusqlite::Transaction<'_>,
    from: i64,
    to: i64,
) -> Result<(), MemoryError> {
    let (source, renamed) = (format!("research:{from}:"), format!("research:{to}:"));
    let (candidate, recast) = (format!("candidate:{from}:"), format!("candidate:{to}:"));
    tx.execute(
        "INSERT INTO research_runs(task,topic,web,search_state,search_error,searches)
         SELECT ?2,topic,web,search_state,search_error,searches FROM research_runs WHERE task=?1",
        params![from, to],
    )
    .map_err(error)?;
    tx.execute(
        "UPDATE research_candidates SET task=?2, id=replace(id,?3,?4) WHERE task=?1",
        params![from, to, candidate, recast],
    )
    .map_err(error)?;
    tx.execute(
        "UPDATE research_sources SET task=?2, source=replace(source,?3,?4) WHERE task=?1",
        params![from, to, source, renamed],
    )
    .map_err(error)?;
    tx.execute(
        "UPDATE research_findings SET task=?2 WHERE task=?1",
        params![from, to],
    )
    .map_err(error)?;
    tx.execute("DELETE FROM research_runs WHERE task=?1", [from])
        .map_err(error)?;
    tx.execute(
        "UPDATE messages SET text=replace(replace(text,?2,?3),?4,?5),
         arguments=replace(replace(arguments,?2,?3),?4,?5),
         sources=replace(replace(sources,?2,?3),?4,?5) WHERE task_id=?1",
        params![to, source, renamed, candidate, recast],
    )
    .map_err(error)?;
    Ok(())
}

fn sql_id(value: u64) -> Result<i64, MemoryError> {
    i64::try_from(value).map_err(|_| invalid("Research identifier exceeds storage range"))
}

/// Compact exact references for model arguments. Canonical IDs remain the storage,
/// audit and UI authority. Binding the task prevents reuse in a different task;
/// resolution rejects collisions rather than matching a prefix or guessing.
pub fn source_reference(task: u64, source: &str) -> String {
    reference("s", task, source)
}
pub fn candidate_reference(task: u64, candidate: &str) -> String {
    reference("c", task, candidate)
}
fn reference(kind: &str, task: u64, id: &str) -> String {
    let hash = pr3_core::trusted::Hash::of(&[
        b"pr3-research-reference-v1",
        kind.as_bytes(),
        &task.to_le_bytes(),
        id.as_bytes(),
    ])
    .to_hex();
    format!("{kind}:{}", &hash[..16])
}
fn unique_reference<T>(mut matches: impl Iterator<Item = T>) -> Result<Option<T>, MemoryError> {
    let found = matches.next();
    if matches.next().is_some() {
        return Err(invalid(
            "Ambiguous research reference; use the complete source ID",
        ));
    }
    Ok(found)
}

impl SqliteMemory {
    pub fn clear_chat_request(&mut self, task: u64) -> Result<(), MemoryError> {
        self.conn
            .execute("DELETE FROM chat_requests WHERE task=?1", [sql_id(task)?])
            .map_err(error)?;
        Ok(())
    }
    pub fn save_chat_request(
        &mut self,
        task: u64,
        text: &str,
        controls: &str,
    ) -> Result<(), MemoryError> {
        if controls.len() > 1024 {
            return Err(invalid("Chat controls are too long"));
        }
        let hash = pr3_core::trusted::Hash::of(&[text.as_bytes()]).to_hex();
        self.conn.execute("INSERT INTO chat_requests VALUES(?1,?2,?3) ON CONFLICT(task) DO UPDATE SET utterance_hash=excluded.utterance_hash, controls=excluded.controls",
            params![sql_id(task)?, hash, controls]).map_err(error)?;
        Ok(())
    }
    pub fn chat_request(&self, task: u64, text: &str) -> Result<Option<String>, MemoryError> {
        let hash = pr3_core::trusted::Hash::of(&[text.as_bytes()]).to_hex();
        self.conn
            .query_row(
                "SELECT controls FROM chat_requests WHERE task=?1 AND utterance_hash=?2",
                params![sql_id(task)?, hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)
    }

    /// Only the host's actual user request may change the search topic or web
    /// permission. The host carries forward the task's narrowed website scope.
    pub fn configure_chat_research(
        &mut self,
        task: u64,
        topic: &str,
        web: bool,
    ) -> Result<(), MemoryError> {
        if self.research(task)?.is_none() {
            return self.begin_research(task, topic, web);
        }
        if topic.trim().is_empty() || topic.len() > 512 || topic.chars().any(char::is_control) {
            return Err(invalid(
                "Use a research question of 1–512 UTF-8 bytes on one line",
            ));
        }
        self.conn.execute("UPDATE research_runs SET search_state=CASE WHEN ?3=0 THEN 'disabled' WHEN topic<>?2 OR web=0 THEN 'pending' ELSE search_state END, search_error=CASE WHEN topic<>?2 OR web<>?3 THEN NULL ELSE search_error END, topic=?2, web=?3 WHERE task=?1",
            params![sql_id(task)?,topic,web]).map_err(error)?;
        Ok(())
    }

    pub fn research_source_reference(
        &self,
        task: u64,
        id: &str,
    ) -> Result<Option<Evidence>, MemoryError> {
        if !id.starts_with("s:") {
            return self.research_source(task, id);
        }
        let found = unique_reference(
            self.research_sources(task)?
                .into_iter()
                .filter(|s| source_reference(task, &s.source) == id),
        )?;
        match found {
            Some(s) => self.research_source(task, &s.source),
            None => Ok(None),
        }
    }

    pub fn research_candidate_reference(
        &self,
        task: u64,
        id: &str,
    ) -> Result<Option<Candidate>, MemoryError> {
        unique_reference(
            self.research_candidates(task)?
                .into_iter()
                .filter(|c| c.id == id || candidate_reference(task, &c.id) == id),
        )
    }

    /// Includes snapshots saved before a stopped turn could persist tool metadata.
    pub fn research_document_tasks(&self, document: i64) -> Result<Vec<u64>, MemoryError> {
        self.conn
            .prepare("SELECT DISTINCT task FROM research_sources WHERE document=?1")
            .map_err(error)?
            .query_map([document], |r| Ok(crate::unsigned(r.get(0)?)))
            .map_err(error)?
            .collect::<Result<_, _>>()
            .map_err(error)
    }

    pub fn begin_research(&mut self, task: u64, topic: &str, web: bool) -> Result<(), MemoryError> {
        if topic.trim().is_empty() || topic.len() > 512 || topic.chars().any(|c| c.is_control()) {
            return Err(invalid(
                "Use a research topic of 1–512 UTF-8 bytes on one line",
            ));
        }
        if let Some(previous) = self.research(task)? {
            return if previous.topic == topic && previous.web == web {
                Ok(())
            } else {
                Err(invalid(
                    "Start a new research task to change the topic or web permission",
                ))
            };
        }
        self.conn
            .execute(
                "INSERT INTO research_runs(task,topic,web,search_state,search_error) VALUES(?1,?2,?3,?4,NULL)",
                params![sql_id(task)?, topic, web, if web { "pending" } else { "disabled" }],
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn research(&self, task: u64) -> Result<Option<Research>, MemoryError> {
        self.conn
            .query_row(
                "SELECT topic,web,search_state,search_error,searches FROM research_runs WHERE task=?1",
                [sql_id(task)?],
                |r| {
                    Ok(Research {
                        task,
                        topic: r.get(0)?,
                        web: r.get(1)?,
                        search_state: r.get(2)?,
                        search_error: r.get(3)?,
                        searches: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(error)
    }
    pub fn research_search_result(
        &mut self,
        task: u64,
        failure: Option<&str>,
    ) -> Result<(), MemoryError> {
        self.conn
            .execute(
                "UPDATE research_runs SET search_state=?2,search_error=?3 WHERE task=?1",
                params![
                    sql_id(task)?,
                    if failure.is_some() {
                        "failed"
                    } else {
                        "complete"
                    },
                    failure
                ],
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn mark_research_search(&mut self, task: u64) -> Result<(), MemoryError> {
        self.conn
            .execute(
                "UPDATE research_runs SET searches=min(searches+1,1000000) WHERE task=?1",
                [sql_id(task)?],
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn research_candidates(&self, task: u64) -> Result<Vec<Candidate>, MemoryError> {
        self.conn
            .prepare(
                "SELECT id,url,title,snippet FROM research_candidates WHERE task=?1 ORDER BY rowid",
            )
            .map_err(error)?
            .query_map([sql_id(task)?], |r| {
                Ok(Candidate {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    title: r.get(2)?,
                    snippet: r.get(3)?,
                })
            })
            .map_err(error)?
            .collect::<Result<_, _>>()
            .map_err(error)
    }
    pub fn add_research_candidate(
        &mut self,
        task: u64,
        url: &str,
        title: &str,
        snippet: &str,
    ) -> Result<(), MemoryError> {
        if url.len() > MAX_URL_BYTES || title.len() > 400 || snippet.len() > 800 {
            return Err(invalid("Search result exceeds research limits"));
        }
        let id = format!(
            "candidate:{task}:{}",
            &pr3_core::trusted::Hash::of(&[url.as_bytes()]).to_hex()[..32]
        );
        if self.research_candidates(task)?.iter().any(|c| c.id == id) {
            return Ok(());
        }
        if self.research_candidates(task)?.len() >= MAX_CANDIDATES {
            return Err(invalid("This research task already has eight web sources"));
        }
        self.conn
            .execute(
                "INSERT INTO research_candidates VALUES(?1,?2,?3,?4,?5)",
                params![sql_id(task)?, id, url, title, snippet],
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn save_research_sources(
        &mut self,
        task: u64,
        sources: &[Evidence],
    ) -> Result<(), MemoryError> {
        let existing = self.research_sources(task)?;
        let new: Vec<_> = sources
            .iter()
            .filter(|s| !existing.iter().any(|old| old.source == s.source))
            .collect();
        let extra: usize = new.iter().map(|s| s.text.len()).sum();
        let global: i64 = self
            .conn
            .query_row(
                "SELECT coalesce(sum(length(CAST(text AS BLOB))),0) FROM research_sources",
                [],
                |r| r.get(0),
            )
            .map_err(error)?;
        if existing.len() + new.len() > MAX_TASK_SOURCES
            || existing.iter().map(|s| s.text.len()).sum::<usize>() + extra > MAX_TASK_SOURCE_BYTES
        {
            return Err(invalid(
                "This research task holds as many saved passages as it can (384 passages or 1 MiB). Answer from the sources already saved, or ask in a new task to read more.",
            ));
        }
        if global + extra as i64 > MAX_SOURCE_BYTES {
            return Err(invalid(
                "Research storage is full (16 MiB). Delete an old research task first.",
            ));
        }
        let tx = self.conn.transaction().map_err(error)?;
        for source in new {
            if source.source.len() > 200
                || source.title.len() > 400
                || source.location.len() > 2200
                || source.text.len() > 3000
                || source.text.trim().is_empty()
            {
                return Err(invalid("Source exceeds research limits"));
            }
            tx.execute(
                "INSERT INTO research_sources VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![
                    sql_id(task)?,
                    source.source,
                    source.title,
                    source.location,
                    source.text,
                    sql_id(source.captured_at)?,
                    source.document
                ],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)
    }
    pub fn research_sources(&self, task: u64) -> Result<Vec<Evidence>, MemoryError> {
        self.conn.prepare("SELECT source,title,location,text,captured_at,document FROM research_sources WHERE task=?1 ORDER BY rowid").map_err(error)?
            .query_map([sql_id(task)?],|r| Ok(Evidence{source:r.get(0)?,title:r.get(1)?,location:r.get(2)?,text:r.get(3)?,captured_at:crate::unsigned(r.get(4)?),document:r.get(5)?})).map_err(error)?
            .collect::<Result<_,_>>().map_err(error)
    }
    pub fn research_source(
        &self,
        task: u64,
        source: &str,
    ) -> Result<Option<Evidence>, MemoryError> {
        let found = self
            .research_sources(task)?
            .into_iter()
            .find(|s| s.source == source);
        if let Some(ref evidence) = found
            && evidence.document.is_some()
            && self.document_passage(source)?.is_none()
        {
            return Ok(None);
        }
        Ok(found)
    }
    /// Keeps a task's checked findings. A quotation already kept from the same page is
    /// kept once, from the newest capture; past the global bound the oldest go.
    pub fn keep_research_findings(
        &mut self,
        task: u64,
        found_at: u64,
        findings: &[NewFinding],
    ) -> Result<usize, MemoryError> {
        let tx = self.conn.transaction().map_err(error)?;
        let mut kept = 0;
        for f in findings {
            if f.question.trim().is_empty()
                || f.question.len() > 1024
                || f.quote.trim().is_empty()
                || f.quote.len() > 500
                || f.passage.len() > 3000
                || !f.passage.contains(&f.quote)
                || f.url.is_empty()
                || f.url.len() > MAX_URL_BYTES
                || f.title.len() > 400
                || f.location.len() > 2200
            {
                return Err(invalid("Finding exceeds research limits"));
            }
            let newer: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM research_findings WHERE url=?1 AND quote=?2 AND captured_at>?3)",
                    params![f.url, f.quote, sql_id(f.captured_at)?],
                    |r| r.get(0),
                )
                .map_err(error)?;
            if newer {
                continue;
            }
            tx.execute(
                "DELETE FROM research_findings WHERE url=?1 AND quote=?2",
                params![f.url, f.quote],
            )
            .map_err(error)?;
            tx.execute(
                "INSERT INTO research_findings(task,question,quote,passage,url,title,location,captured_at,found_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![
                    sql_id(task)?,
                    f.question,
                    f.quote,
                    f.passage,
                    f.url,
                    f.title,
                    f.location,
                    sql_id(f.captured_at)?,
                    sql_id(found_at)?
                ],
            )
            .map_err(error)?;
            kept += 1;
        }
        tx.execute(
            "DELETE FROM research_findings WHERE id NOT IN
             (SELECT id FROM research_findings ORDER BY found_at DESC, id DESC LIMIT ?1)",
            [MAX_FINDINGS],
        )
        .map_err(error)?;
        tx.commit().map_err(error)?;
        Ok(kept)
    }
    /// Findings other tasks kept that share words with `query`, best first. The words
    /// are matched as data, never as an FTS expression.
    pub fn matching_research_findings(
        &self,
        task: u64,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Finding>, MemoryError> {
        let expression = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .take(24)
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        if expression.is_empty() {
            return Ok(Vec::new());
        }
        self.conn
            .prepare(&format!(
                "SELECT {FINDING_COLUMNS} FROM research_findings_fts x
                 JOIN research_findings f ON f.id=x.rowid
                 WHERE research_findings_fts MATCH ?1 AND f.task<>?2
                 ORDER BY bm25(research_findings_fts, 4.0, 1.0, 1.0), f.found_at DESC LIMIT ?3"
            ))
            .map_err(error)?
            .query_map(
                params![
                    expression,
                    sql_id(task)?,
                    i64::try_from(limit).unwrap_or(i64::MAX)
                ],
                finding,
            )
            .map_err(error)?
            .collect::<Result<_, _>>()
            .map_err(error)
    }
    /// Every kept finding, newest first, or one task's.
    pub fn research_findings(&self, task: Option<u64>) -> Result<Vec<Finding>, MemoryError> {
        let task = task.map(sql_id).transpose()?;
        self.conn
            .prepare(&format!(
                "SELECT {FINDING_COLUMNS} FROM research_findings f
                 WHERE ?1 IS NULL OR f.task=?1 ORDER BY f.found_at DESC, f.id DESC"
            ))
            .map_err(error)?
            .query_map([task], finding)
            .map_err(error)?
            .collect::<Result<_, _>>()
            .map_err(error)
    }
    /// Forgets one finding. Its task, chat and saved sources stay.
    pub fn forget_research_finding(&mut self, id: i64) -> Result<bool, MemoryError> {
        self.conn
            .execute("DELETE FROM research_findings WHERE id=?1", [id])
            .map(|n| n > 0)
            .map_err(error)
    }
    /// Forgets a task's findings, or every finding.
    pub fn forget_research_findings(&mut self, task: Option<u64>) -> Result<usize, MemoryError> {
        let task = task.map(sql_id).transpose()?;
        self.conn
            .execute(
                "DELETE FROM research_findings WHERE ?1 IS NULL OR task=?1",
                [task],
            )
            .map_err(error)
    }
    /// A page read again: findings quoting text it no longer holds are withdrawn.
    pub fn withdraw_changed_research_findings(
        &mut self,
        url: &str,
        parts: &[String],
    ) -> Result<usize, MemoryError> {
        // A quotation may span lines that a page edit higher up moves into two parts.
        let page = parts.join("\n");
        let gone = self
            .conn
            .prepare("SELECT id,quote FROM research_findings WHERE url=?1")
            .map_err(error)?
            .query_map([url], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?
            .into_iter()
            .filter(|(_, quote)| !page.contains(quote.as_str()))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        for id in &gone {
            self.forget_research_finding(*id)?;
        }
        Ok(gone.len())
    }
    /// Preserve a pre-provider-selection Brave setup; new installations use Tavily.
    pub fn research_search_provider(&self) -> Result<SearchProvider, MemoryError> {
        let saved: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM research_settings WHERE name='provider'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        match saved.as_deref() {
            Some("tavily") => Ok(SearchProvider::Tavily),
            Some("brave") => Ok(SearchProvider::Brave),
            Some(_) => Err(invalid(
                "Unknown search provider. Choose one in Settings → Web.",
            )),
            None if self.research_search_configured(SearchProvider::Brave)? => {
                Ok(SearchProvider::Brave)
            }
            None => Ok(SearchProvider::Tavily),
        }
    }
    pub fn set_research_search_provider(
        &mut self,
        provider: SearchProvider,
    ) -> Result<(), MemoryError> {
        self.conn.execute(
            "INSERT INTO research_settings VALUES('provider',?1) ON CONFLICT(name) DO UPDATE SET value=excluded.value",
            [provider.value()],
        ).map_err(error)?;
        Ok(())
    }
    pub fn research_search_configured(
        &self,
        provider: SearchProvider,
    ) -> Result<bool, MemoryError> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM research_settings WHERE name=?1)",
                [provider.setting()],
                |r| r.get(0),
            )
            .map_err(error)
    }
    /// App-owned secret: never passed to model tools, conversation exports or sync.
    pub fn research_search_key(
        &self,
        provider: SearchProvider,
    ) -> Result<Option<String>, MemoryError> {
        self.conn
            .query_row(
                "SELECT value FROM research_settings WHERE name=?1",
                [provider.setting()],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)
    }
    pub fn set_research_search_key(
        &mut self,
        provider: SearchProvider,
        key: &str,
    ) -> Result<(), MemoryError> {
        if !key.is_empty()
            && (!(16..=512).contains(&key.len()) || !key.bytes().all(|c| c.is_ascii_graphic()))
        {
            return Err(invalid("Enter a valid search API key without spaces"));
        }
        let selected = self.research_search_provider()?;
        let tx = self.conn.transaction().map_err(error)?;
        // Freeze the legacy/default selection before removing or adding a key.
        tx.execute(
            "INSERT OR IGNORE INTO research_settings VALUES('provider',?1)",
            [selected.value()],
        )
        .map_err(error)?;
        if key.is_empty() {
            tx.execute(
                "DELETE FROM research_settings WHERE name=?1",
                [provider.setting()],
            )
            .map_err(error)?;
        } else {
            tx.execute("INSERT INTO research_settings VALUES(?1,?2) ON CONFLICT(name) DO UPDATE SET value=excluded.value",[provider.setting(),key]).map_err(error)?;
        }
        tx.commit().map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TaskRecord, TaskState};
    use pr3_memory::Timestamp;
    fn task(db: &mut SqliteMemory, id: u64) {
        db.save_task(&TaskRecord {
            id,
            title: "Research plans".into(),
            parent: None,
            state: TaskState::Done,
            updated_at: Timestamp(1),
        })
        .unwrap();
        db.begin_research(id, "Compare plans", false).unwrap();
    }
    fn evidence() -> Evidence {
        Evidence {
            source: "research:1:source".into(),
            title: "Plan".into(),
            location: "https://example.org/".into(),
            text: "Price is 40.".into(),
            captured_at: 1,
            document: None,
        }
    }
    #[test]
    fn snapshots_and_scope_survive_restart_and_task_deletion_erases_them() {
        let dir = std::env::temp_dir().join(format!("pr3-research-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("db.sqlite");
        let mut db = SqliteMemory::open(&path).unwrap();
        task(&mut db, 1);
        task(&mut db, 2);
        db.save_research_sources(1, &[evidence()]).unwrap();
        db.add_research_candidate(1, "https://example.org/", "Plan", "")
            .unwrap();
        let source_ref = source_reference(1, "research:1:source");
        let candidate_id = db.research_candidates(1).unwrap()[0].id.clone();
        let candidate_ref = candidate_reference(1, &candidate_id);
        assert!(
            db.research_source(2, "research:1:source")
                .unwrap()
                .is_none()
        );
        // Identical text/IDs in another task still have distinct references.
        db.save_research_sources(2, &[evidence()]).unwrap();
        assert!(
            db.research_source_reference(2, &source_ref)
                .unwrap()
                .is_none()
        );
        assert!(
            db.research_candidate_reference(2, &candidate_ref)
                .unwrap()
                .is_none()
        );
        assert!(db.begin_research(1, "Changed topic", true).is_err());
        drop(db);
        let mut db = SqliteMemory::open(&path).unwrap();
        assert_eq!(db.research_sources(1).unwrap()[0].text, "Price is 40.");
        assert_eq!(
            db.research_source_reference(1, &source_ref)
                .unwrap()
                .unwrap()
                .source,
            "research:1:source"
        );
        assert_eq!(
            db.research_candidate_reference(1, &candidate_ref)
                .unwrap()
                .unwrap()
                .id,
            candidate_id
        );
        for wrong in [
            &source_ref[..source_ref.len() - 1],
            "research:1:",
            "s:0000000000000000",
        ] {
            assert!(db.research_source_reference(1, wrong).unwrap().is_none());
        }
        assert_eq!(db.research(1).unwrap().unwrap().topic, "Compare plans");
        db.delete_task(1, Timestamp(2)).unwrap();
        assert!(db.research(1).unwrap().is_none());
        assert!(db.research_sources(1).unwrap().is_empty());
        assert!(db.research_candidates(1).unwrap().is_empty());
        assert!(
            db.research_source_reference(1, &source_ref)
                .unwrap()
                .is_none()
        );
        assert!(
            db.research_candidate_reference(1, &candidate_ref)
                .unwrap()
                .is_none()
        );
        assert!(db.research(2).unwrap().is_some());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
    fn kept(quote: &str, captured_at: u64) -> NewFinding {
        NewFinding {
            question: "What does the public plan cost?".into(),
            quote: quote.into(),
            passage: format!("Plans. {quote} Other text."),
            url: "https://example.org/plan".into(),
            title: "Plan".into(),
            location: "https://example.org/plan · part 1 of 1".into(),
            captured_at,
        }
    }
    #[test]
    fn a_finding_lives_and_dies_with_its_task() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        for id in [1, 2, 3] {
            task(&mut db, id);
        }
        let quote = "The plan costs 40.";
        assert_eq!(
            db.keep_research_findings(1, 5, &[kept(quote, 3)]).unwrap(),
            1
        );
        let found = db.matching_research_findings(2, "public plan", 3).unwrap();
        assert_eq!((found.len(), found[0].task), (1, 1));
        assert_eq!(found[0].kept, kept(quote, 3));
        assert!(
            db.matching_research_findings(1, "public plan", 3)
                .unwrap()
                .is_empty(),
            "a task never reuses its own findings"
        );
        for hostile in ["\" OR * NEAR(", "", "plan\" OR \"x"] {
            db.matching_research_findings(2, hostile, 3).unwrap();
        }
        db.delete_task(1, Timestamp(6)).unwrap();
        assert!(db.research_findings(None).unwrap().is_empty());
        assert!(
            db.matching_research_findings(2, "public plan", 3)
                .unwrap()
                .is_empty()
        );
        let indexed = |db: &SqliteMemory| -> i64 {
            db.conn
                .query_row("SELECT COUNT(*) FROM research_findings_fts", [], |r| {
                    r.get(0)
                })
                .unwrap()
        };
        assert_eq!(indexed(&db), 0, "the search index forgets with the task");
        db.keep_research_findings(2, 7, &[kept(quote, 3)]).unwrap();
        assert_eq!(indexed(&db), 1);
        assert_eq!(db.research_findings(Some(2)).unwrap().len(), 1);
        db.erase_tasks_finished_before(Timestamp(100), Timestamp(100))
            .unwrap();
        assert!(db.research_findings(None).unwrap().is_empty());
        assert!(
            db.matching_research_findings(3, "public plan", 3)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn a_quotation_is_kept_once_from_its_newest_capture_and_goes_when_its_page_changes() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        for id in [1, 2, 3] {
            task(&mut db, id);
        }
        let quote = "The plan costs 40.";
        db.keep_research_findings(1, 5, &[kept(quote, 3)]).unwrap();
        db.keep_research_findings(2, 8, &[kept(quote, 6)]).unwrap();
        let all = db.research_findings(None).unwrap();
        assert_eq!((all.len(), all[0].task, all[0].kept.captured_at), (1, 2, 6));
        assert_eq!(
            db.keep_research_findings(3, 9, &[kept(quote, 4)]).unwrap(),
            0,
            "an older capture does not replace a newer one"
        );
        assert_eq!(db.research_findings(None).unwrap()[0].task, 2);
        assert_eq!(
            db.withdraw_changed_research_findings(
                "https://example.org/plan",
                &[format!("Plans. {quote}")]
            )
            .unwrap(),
            0
        );
        assert_eq!(
            db.withdraw_changed_research_findings(
                "https://example.org/plan",
                &["Plans. The plan now costs 50.".into()]
            )
            .unwrap(),
            1
        );
        assert!(db.research_findings(None).unwrap().is_empty());
        // A listed quotation still on the page, now split across two of its parts.
        let listed = "Plans:\n- 40 a month";
        db.keep_research_findings(3, 12, &[kept(listed, 12)])
            .unwrap();
        assert_eq!(
            db.withdraw_changed_research_findings(
                "https://example.org/plan",
                &["New notice. Plans:".into(), "- 40 a month".into()]
            )
            .unwrap(),
            0
        );
        assert_eq!(db.forget_research_findings(Some(3)).unwrap(), 1);
        // The cap keeps the newest.
        let cap = MAX_FINDINGS as usize;
        let many = (0..cap + 5)
            .map(|n| kept(&format!("Plan {n} costs {n}."), n as u64))
            .collect::<Vec<_>>();
        for (n, finding) in many.iter().enumerate() {
            db.keep_research_findings(3, n as u64, std::slice::from_ref(finding))
                .unwrap();
        }
        let capped = db.research_findings(None).unwrap();
        assert_eq!(capped.len(), cap);
        assert!(capped.iter().all(|f| f.found_at >= 5));
        assert_eq!(db.forget_research_findings(None).unwrap(), cap);
        db.keep_research_findings(1, 10, &[kept(quote, 10), kept("Other text.", 10)])
            .unwrap();
        let id = db.research_findings(None).unwrap()[0].id;
        assert!(db.forget_research_finding(id).unwrap());
        assert!(!db.forget_research_finding(id).unwrap());
        assert_eq!(db.forget_research_findings(Some(1)).unwrap(), 1);
        let mut unquoted = kept(quote, 11);
        unquoted.passage = "Nothing about prices.".into();
        assert!(db.keep_research_findings(1, 11, &[unquoted]).is_err());
        assert!(db.research_findings(None).unwrap().is_empty());
    }
    #[test]
    fn a_task_keeps_about_thirty_full_pages_and_says_when_it_is_full() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        task(&mut db, 1);
        // A page read whole: twelve parts of 2,900 bytes.
        let page = |n: usize| {
            (0..12)
                .map(|part| Evidence {
                    source: format!("research:1:page{n}:{part}"),
                    text: format!("{n}-{part} ")
                        .repeat(1000)
                        .chars()
                        .take(2900)
                        .collect(),
                    ..evidence()
                })
                .collect::<Vec<_>>()
        };
        let mut pages = 0;
        let full = loop {
            match db.save_research_sources(1, &page(pages)) {
                Ok(()) => pages += 1,
                Err(full) => break full.to_string(),
            }
        };
        assert_eq!(pages, 30, "a fourth page had already failed");
        assert!(full.contains("This research task holds as many saved passages as it can"));
        assert!(
            !full.contains("Delete an old research task"),
            "advice that would not help: the limit is per task"
        );
        task(&mut db, 2);
        let mut other = evidence();
        other.source = "research:2:source".into();
        db.save_research_sources(2, &[other]).unwrap();
    }
    #[test]
    fn ambiguous_references_are_never_resolved_by_first_match() {
        assert!(unique_reference(["one", "two"].into_iter()).is_err());
        assert_eq!(unique_reference(["one"].into_iter()).unwrap(), Some("one"));
        assert_eq!(unique_reference(std::iter::empty::<&str>()).unwrap(), None);
    }
    #[test]
    fn removal_bounds_and_credentials_do_not_mix_with_evidence() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        task(&mut db, 1);
        let document = db.import_document("plan.md", "Price is 40.").unwrap();
        let passage = db.search_documents("Price").unwrap().remove(0);
        let mut source = evidence();
        source.source = passage.source;
        source.document = Some(document.id);
        db.save_research_sources(1, &[source.clone()]).unwrap();
        db.remove_document(document.id).unwrap();
        assert!(db.research_source(1, &source.source).unwrap().is_none());
        let mut oversized = evidence();
        oversized.text = "x".repeat(3001);
        assert!(
            db.save_research_sources(1, &[evidence(), oversized])
                .is_err()
        );
        assert!(
            db.research_sources(1).unwrap().is_empty(),
            "batch rolls back"
        );
        let secret = "synthetic-key-not-a-real-credential";
        for provider in [SearchProvider::Tavily, SearchProvider::Brave] {
            db.set_research_search_key(provider, secret).unwrap();
            assert_eq!(
                db.research_search_key(provider).unwrap().as_deref(),
                Some(secret)
            );
            assert!(db.set_research_search_key(provider, "bad\nheader").is_err());
            assert!(
                db.set_research_search_key(provider, &"x".repeat(513))
                    .is_err()
            );
        }
        assert!(
            !serde_json::to_string(&db.research(1).unwrap())
                .unwrap()
                .contains(secret)
        );
        db.continuity_init(&"a".repeat(64)).unwrap();
        assert_eq!(
            db.continuity_generation().unwrap(),
            0,
            "keys do not enter the sync journal"
        );
        for provider in [SearchProvider::Tavily, SearchProvider::Brave] {
            db.set_research_search_key(provider, "").unwrap();
            assert!(!db.research_search_configured(provider).unwrap());
            assert!(db.research_search_key(provider).unwrap().is_none());
        }
        assert!(db.begin_research(u64::MAX, "topic", false).is_err());
    }

    #[test]
    fn provider_selection_preserves_legacy_brave_and_isolates_keys_across_restart() {
        use SearchProvider::{Brave, Tavily};
        let path =
            std::env::temp_dir().join(format!("pr3-search-settings-{}.sqlite", std::process::id()));
        let mut db = SqliteMemory::open(&path).unwrap();
        assert_eq!(db.research_search_provider().unwrap(), Tavily);
        // The exact row written by the original Brave-only app.
        db.conn
            .execute(
                "INSERT INTO research_settings VALUES('brave_key',?1)",
                ["synthetic-legacy-brave-key"],
            )
            .unwrap();
        assert_eq!(db.research_search_provider().unwrap(), Brave);
        db.set_research_search_key(Tavily, "synthetic-tavily-key")
            .unwrap();
        assert_eq!(
            db.research_search_provider().unwrap(),
            Brave,
            "saving does not silently switch providers"
        );
        db.set_research_search_key(Brave, "").unwrap();
        assert_eq!(
            db.research_search_provider().unwrap(),
            Brave,
            "removing does not enable a different provider"
        );
        assert!(db.research_search_configured(Tavily).unwrap());
        drop(db);
        let mut db = SqliteMemory::open(&path).unwrap();
        assert_eq!(db.research_search_provider().unwrap(), Brave);
        assert!(!db.research_search_configured(Brave).unwrap());
        assert_eq!(
            db.research_search_key(Tavily).unwrap().as_deref(),
            Some("synthetic-tavily-key")
        );
        db.set_research_search_provider(Tavily).unwrap();
        drop(db);
        let db = SqliteMemory::open(&path).unwrap();
        assert_eq!(db.research_search_provider().unwrap(), Tavily);
        assert!(serde_json::from_str::<SearchProvider>("\"https://attacker.example\"").is_err());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
