//! Route questions about files to their imported snapshots; content questions use passage tools.
use super::*;
use pr3_tool::documents::Inspection;
mod table;

pub(crate) struct Lookup {
    pub inspection: Option<Inspection>,
    pub ids: Vec<i64>,
    pub query: String,
    attachments: bool,
    field: Option<String>,
    cell: Option<table::Question>,
}

// A file reference gives the next question a local scope only in a document conversation.
fn referenced_subject(question: &str) -> Option<&str> {
    if !matches!(
        question.split_whitespace().next()?,
        "what"
            | "what's"
            | "what’s"
            | "when"
            | "where"
            | "which"
            | "who"
            | "how"
            | "does"
            | "is"
            | "are"
    ) {
        return None;
    }
    let (subject, noun) = question.rsplit_once(' ')?;
    if !matches!(
        noun,
        "form" | "forms" | "file" | "files" | "document" | "documents"
    ) {
        return None;
    }
    let (subject, determiner) = subject.rsplit_once(' ')?;
    if !matches!(determiner, "this" | "that" | "these" | "those" | "the") {
        return None;
    }
    let (subject, preposition) = subject.rsplit_once(' ')?;
    matches!(preposition, "on" | "in" | "from" | "for" | "of").then_some(subject)
}

fn page_title(question: &str) -> Option<u32> {
    let words: Vec<_> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    if !words.iter().any(|w| matches!(*w, "title" | "heading")) {
        return None;
    }
    words.windows(2).find_map(|w| match w {
        ["first", "page"] | ["page", "one"] => Some(1),
        ["page", n] => n.parse().ok(),
        _ => None,
    })
}

pub(super) fn bare_referent(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_end_matches(['?', '؟', '.', '!'])
            .trim_end()
            .to_lowercase()
            .as_str(),
        "what is this" | "what's this" | "what’s this" | "این چیه" | "این چیست"
    )
}

impl Host {
    pub(in crate::host) fn document_lookup(
        &self,
        session: SessionId,
        text: &str,
        controls: &ChatControls,
    ) -> Result<Option<Lookup>, HostError> {
        let lower = text
            .trim()
            .trim_end_matches(['?', '؟', '.', '!'])
            .trim_end()
            .to_lowercase();
        let prefix = lower.strip_prefix("search my documents:");
        let q = prefix
            .unwrap_or(&lower)
            .trim()
            .trim_start_matches("please ");
        let mut normalized = q.to_owned();
        for noun in ["documents", "files", "forms"] {
            for subject in ["these two", "the two", "both", "the selected", "these"] {
                normalized = normalized.replace(&format!("{subject} {noun}"), "these");
            }
        }
        let inspection = match normalized.as_str() {
            "what are these"
            | "what documents do i have"
            | "list my documents"
            | "list my files"
            | "identify these" => Some(Inspection::Identify),
            "are these identical"
            | "are they identical"
            | "are they the same"
            | "are these the same"
            | "are these the same file"
            | "are these duplicates"
            | "are they duplicates"
            | "are these exact duplicates"
            | "are these byte-for-byte identical" => Some(Inspection::Compare),
            "what is this file" | "what is this document" | "what is this pdf" => {
                Some(Inspection::Referent)
            }
            _ if bare_referent(q) => Some(Inspection::Referent),
            _ => page_title(q).map(Inspection::PageTitle),
        };
        let file_reference = matches!(
            inspection,
            Some(Inspection::Referent | Inspection::PageTitle(_))
        );
        let followup = matches!(
            q,
            "what should i attach" | "what do i need to attach" | "what should i include"
        );
        let subject = referenced_subject(q);
        let tasks = self.tasks()?;
        let chat = tasks.chat_entries(session);
        let choice = if prefix.is_none() {
            table::Question::followup(q, chat)
        } else {
            None
        };
        let answering_group = choice.is_some();
        let cell = choice.or_else(|| table::Question::parse(subject.unwrap_or(q)));
        if inspection.is_none()
            && !followup
            && subject.is_none()
            && cell.is_none()
            && controls.document_ids.is_empty()
        {
            return Ok(None);
        }
        let previous = chat
            .iter()
            .rev()
            .skip(1)
            .take_while(|(_, e)| !matches!(e, task::Entry::User { .. }))
            .find_map(|(_, e)| match e {
                task::Entry::Tool {
                    name,
                    success,
                    sources,
                    ..
                } => {
                    let sources = sources.as_deref().unwrap_or_default();
                    let document_tool = matches!(
                        name.as_str(),
                        pr3_tool::documents::SEARCH | pr3_tool::documents::ANSWER
                    );
                    Some(
                        (document_tool
                            || (*success
                                && !sources.is_empty()
                                && sources.iter().all(|s| s.starts_with("document:"))))
                        .then_some(sources),
                    )
                }
                _ => None,
            })
            .flatten();
        let named = q
            .split_whitespace()
            .any(|w| matches!(w, "documents" | "files" | "forms"));
        let explicit =
            prefix.is_some() || (named && subject.is_none()) || !controls.document_ids.is_empty();
        if !explicit && previous.is_none() && !file_reference {
            return Ok(None);
        }
        let said = tasks.said(session);
        let prior_file_turn = previous.is_some();
        let previous = previous.map(<[_]>::to_vec);
        drop(tasks);
        let run = self.research_state(session)?;
        if !controls.websites.trim().is_empty()
            || SourceScope::from_user(
                run.as_ref().map_or(text, |r| r.topic.as_str()),
                said.iter().map(String::as_str),
            )
            .restricted()
        {
            if !controls.document_ids.is_empty()
                || (file_reference && !bare_referent(q) && q.contains("pdf"))
            {
                return Err(HostError::Host("This chat has a website restriction. Start a new chat to search selected files.".into()));
            }
            return Ok(None);
        }
        let mut ids = controls.document_ids.clone();
        // An explicit library request starts fresh. A continuation resolves its previous
        // immutable references against this device before using local row IDs.
        if ids.is_empty()
            && prefix.is_none()
            && (answering_group || subject.is_some() || !q.contains("my "))
            && (previous.is_some() || file_reference)
        {
            let Some(store) = &self.research_store else {
                return Ok(None);
            };
            let db = store
                .lock()
                .map_err(|_| HostError::Host("Document library unavailable".into()))?;
            if let Some(question) = said.iter().rev().nth(1)
                && let Some(saved) = db
                    .chat_request(session.0, question)
                    .map_err(|e| HostError::Host(e.to_string()))?
            {
                let saved: ChatControls =
                    serde_json::from_str(&saved).map_err(|e| HostError::Host(e.to_string()))?;
                ids = saved.document_ids;
            }
            // Older and library-wide turns can still continue from their verified citations.
            let refs = previous.unwrap_or_default();
            if ids.is_empty() && refs.is_empty() && !file_reference {
                return Ok(None);
            }
            if ids.is_empty() {
                for source in refs {
                    let p = db
                        .document_passage(&source)
                        .map_err(|e| HostError::Host(e.to_string()))?
                        .ok_or_else(|| {
                            HostError::Host(
                                "A previously cited file is unavailable on this device.".into(),
                            )
                        })?;
                    if !ids.contains(&p.document) {
                        ids.push(p.document);
                    }
                }
            }
        }
        if inspection == Some(Inspection::Referent)
            && ids.is_empty()
            && !prior_file_turn
            && !explicit
            && said.len() > 1
            && bare_referent(q)
        {
            // The referent may be the preceding ordinary conversation.
            return Ok(None);
        }
        let subject = subject.unwrap_or(q);
        let field = ["what is ", "what's ", "what’s "]
            .iter()
            .find_map(|prefix| subject.strip_prefix(prefix))
            .map(|s| s.strip_prefix("the ").unwrap_or(s).trim())
            .filter(|s| !s.is_empty() && s.split_whitespace().count() <= 8);
        let query = if followup {
            "attach attachment attachments enclose include supporting evidence".into()
        } else if let Some(cell) = &cell {
            cell.query.clone()
        } else {
            field.unwrap_or(subject).chars().take(128).collect()
        };
        Ok(Some(Lookup {
            inspection,
            ids,
            query,
            attachments: followup,
            field: field.map(str::to_owned),
            cell,
        }))
    }
}

// Explicit instructions and directly requested form fields use the same quotation verifier.
// Keep whole passages so wrapped conditions and exclusions stay attached.
impl Lookup {
    pub(in crate::host) fn passage_answer(
        &self,
        output: &str,
        store: Option<&pr3_tool::documents::Library>,
    ) -> Option<Result<ProposedToolCall, String>> {
        if !self.attachments && self.field.is_none() && self.cell.is_none() {
            return None;
        }
        let hits: Vec<pr3_memory_sqlite::documents::Passage> = serde_json::from_str(output).ok()?;
        if let (Some(cell), Some(store)) = (&self.cell, store) {
            let db = store.lock().ok()?;
            if let Some(result) = cell.lookup(&db, &hits) {
                return Some(result.map(cite));
            }
        }
        let mut citations = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for hit in hits {
            let quote = hit.text.trim();
            let explicit = quote.split(['>', '•', '\n']).any(|line| {
                let lower = line.trim().to_ascii_lowercase();
                if let Some(field) = &self.field {
                    return lower.split_once(':').is_some_and(|(key, value)| {
                        key.trim() == field && !value.trim().is_empty()
                    });
                }
                let instruction = lower.trim_start_matches("please ");
                [
                    "attach ",
                    "enclose ",
                    "include ",
                    "do not attach ",
                    "attachments:",
                    "required attachments:",
                ]
                .iter()
                .any(|prefix| instruction.starts_with(prefix))
            });
            if !explicit {
                continue;
            }
            if quote.len() > 800 || (self.attachments && !quote.ends_with(['.', '!', '?'])) {
                return None;
            }
            if seen.insert(quote.to_owned()) {
                citations.push(serde_json::json!({"source":hit.source, "quote":quote}));
            }
        }
        (1..=3)
            .contains(&citations.len())
            .then(|| Ok(cite(citations)))
    }
}

fn cite(citations: Vec<Value>) -> ProposedToolCall {
    ProposedToolCall {
        name: pr3_tool::documents::ANSWER.into(),
        arguments: serde_json::json!({"citations":citations}).to_string(),
    }
}
