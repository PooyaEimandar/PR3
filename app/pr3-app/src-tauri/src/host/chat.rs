//! Composer choices are user input, never inferred from a source or model call.
//! Tool selection uses the ordinary inference round and existing core counters.
use super::*;
use pr3_tool::research::{ANSWER, READ, SEARCH};
use pr3_tool::research_scope::SourceScope;
use serde::{Deserialize, Serialize};

pub(super) mod document_lookup;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChatControls {
    pub web: bool,
    pub websites: String,
    pub document_ids: Vec<i64>,
}

pub(super) struct TurnRouting<'a> {
    pub utterance: &'a str,
    pub controls: Option<ChatControls>,
    pub research: bool,
    pub documents: Option<document_lookup::Lookup>,
}
impl ChatControls {
    pub fn validate(&self) -> Result<(), String> {
        pr3_memory_sqlite::documents::validate_document_ids(&self.document_ids)
            .map_err(|e| e.to_string())?;
        if !self.document_ids.is_empty() && (self.web || !self.websites.trim().is_empty()) {
            return Err("A selection from Documents requires local search.".into());
        }
        if self.websites.len() > 200 {
            return Err("Use up to 200 bytes for website domains".into());
        }
        if !self.websites.trim().is_empty() {
            if !self.web {
                return Err("Enable Web before choosing websites".into());
            }
            if let Some(problem) =
                SourceScope::from_topic(&format!("Sources only: {}", self.websites)).problem()
            {
                return Err(problem.into());
            }
        }
        Ok(())
    }
}

/// Only a standalone full-name lookup qualifies for automatic web discovery.
/// Personal-context questions and requests with additional instructions keep normal routing.
pub(super) fn lookup_name(text: &str) -> Option<String> {
    let question = pr3_tool::research::command(text)
        .map_or(text, |(topic, _)| topic)
        .trim();
    if let Some(name) = pr3_tool::research::persian_name(question) {
        return Some(name);
    }
    let words = question
        .trim_end_matches('?')
        .split_whitespace()
        .collect::<Vec<_>>();
    let [who, is, name @ ..] = words.as_slice() else {
        return None;
    };
    if !who.eq_ignore_ascii_case("who")
        || !is.eq_ignore_ascii_case("is")
        || !name.iter().all(|word| {
            word.starts_with(char::is_uppercase)
                && word
                    .chars()
                    .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
                && !matches!(
                    word.to_ascii_lowercase().as_str(),
                    "my" | "our" | "your" | "his" | "her" | "their"
                )
        })
    {
        return None;
    }
    pr3_tool::research::named_subject_request(question, &[], question)
}

// Fast paths for explicit requests and saved-source continuations. Other wording,
// including other languages, can select research_sources in the ordinary model
// round. No classifier, hidden model query or extra execution budget is added.
pub(super) fn direct_research(text: &str, saved: bool, chat: &[(Timestamp, task::Entry)]) -> bool {
    let t = text.trim().to_lowercase();
    if pr3_tool::research::web_followup(text)
        || pr3_tool::research::ai_recommendation(text)
        || pr3_tool::research::command(text).is_some()
        || pr3_tool::research::release_question(text)
    {
        return true;
    }
    let asks = [
        "research ",
        "please research ",
        "can you research ",
        "look up ",
        "search the web ",
        "search my documents",
        "search these documents",
    ];
    asks.iter().any(|p| t.starts_with(p))
        || (["compare", "summar", "find", "quote", "what", "which"]
            .iter()
            .any(|p| t.starts_with(p))
            && ["document", "source", "paper", "file", "https://"]
                .iter()
                .any(|p| t.contains(p)))
        || (saved
            && (matches!(t.trim_end_matches(['.', '!']), "continue" | "resume")
                || t.starts_with("correction:"))
            && last_turn_used_research(chat))
        || (saved
            && [
                "continue research",
                "continue the research",
                "resume research",
                "resume the research",
                "using only the saved",
                "use only the saved",
                "use the saved",
                "now quote",
            ]
            .iter()
            .any(|p| t.starts_with(p)))
}

fn last_turn_used_research(chat: &[(Timestamp, task::Entry)]) -> bool {
    chat.iter()
        .rev()
        .skip(1)
        .take_while(|(_, entry)| !matches!(entry, task::Entry::User { .. }))
        .any(|(_, entry)| match entry {
            task::Entry::Tool { name, .. } => pr3_tool::research::is_tool(name),
            task::Entry::Reply { text } => text == pr3_tool::research::NO_ANSWER,
            _ => false,
        })
}

pub(super) fn release_reference(text: &str) -> bool {
    let lower = text.trim().trim_end_matches(['.', '?', '!']).to_lowercase();
    let Some((prefix, release)) = lower
        .split_once(" their ")
        .or_else(|| lower.split_once(" its "))
    else {
        return false;
    };
    matches!(
        prefix,
        "make sure about" | "verify" | "check" | "double-check" | "what is" | "which is"
    ) && matches!(
        release.split_whitespace().collect::<Vec<_>>().as_slice(),
        [
            "latest" | "current" | "newest",
            "model" | "release" | "version"
        ]
    )
}

/// Ask for the missing comparison criterion without inventing a ranking.
pub(super) fn comparison_clarification(text: &str, web: bool) -> Option<String> {
    if !pr3_tool::research::ai_recommendation(text) {
        return None;
    }
    let persian = text.contains("بهترین");
    let lower = text.to_lowercase();
    let specified = [
        "نوشتن",
        "ترجمه",
        "مکالمه",
        "کدنویسی",
        "ترجمان",
        "benchmark",
        "translation",
        "coding",
        "speech",
        "writing",
        "conversation",
    ]
    .iter()
    .any(|p| lower.contains(p));
    if specified && web {
        return None;
    }
    let mut answer = if specified {
        String::new()
    } else if persian {
        "برای چه کاری می‌خواهید: ترجمه، مکالمه یا نوشتن؟".into()
    } else {
        "Which task matters most to you: translation, conversation, or writing?".into()
    };
    if !specified && text.contains("عرب") {
        answer.push_str(" عربی معیار یا کدام گویش؟");
    }
    if !web {
        if !answer.is_empty() {
            answer.push(' ');
        }
        answer.push_str(if persian {
            "برای مقایسه با شواهد به‌روز، Web را روشن کنید یا یک ارزیابی مرتبط را پیوست کنید."
        } else {
            "For a current comparison, turn on Web or attach a relevant evaluation."
        });
    }
    Some(answer)
}

impl Host {
    pub fn chat_scope(&self) -> Result<Vec<String>, String> {
        let Some(task) = self.current_task()? else {
            return Ok(vec![]);
        };
        let session = SessionId(task.card.id);
        let Some(run) = self.research_state(session).map_err(|e| e.to_string())? else {
            return Ok(vec![]);
        };
        let earlier = self.tasks().map_err(|e| e.to_string())?.said(session);
        Ok(
            SourceScope::from_user(&run.topic, earlier.iter().map(String::as_str))
                .hosts()
                .to_vec(),
        )
    }
    pub async fn send_chat<F>(
        &self,
        text: String,
        controls: ChatControls,
        offset: i32,
        on_event: F,
    ) -> Result<Vec<Action>, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        controls.validate().map_err(HostError::Host)?;
        self.send_with_controls(text, Some(controls), offset, on_event)
            .await
    }

    pub(super) fn prepare_chat_research(
        &self,
        session: SessionId,
        text: &str,
        controls: &ChatControls,
    ) -> Result<(), HostError> {
        controls.validate().map_err(HostError::Host)?;
        let earlier = self.tasks()?.said(session);
        let store = self
            .research_store
            .as_ref()
            .ok_or_else(|| HostError::Host("Research needs persistent task storage".into()))?;
        let mut db = store
            .lock()
            .map_err(|_| HostError::Host("Research storage is unavailable".into()))?;
        let previous = db
            .research(session.0)
            .map_err(|e| HostError::Host(e.to_string()))?;
        let explicit = pr3_tool::research::command(text);
        let requested = explicit.map_or(text, |(topic, _)| topic);
        let clause = if controls.websites.trim().is_empty() {
            String::new()
        } else {
            format!("Sources only: {}", controls.websites.trim())
        };
        let scope = SourceScope::from_user(
            previous.as_ref().map_or(requested, |r| r.topic.as_str()),
            earlier
                .iter()
                .map(String::as_str)
                .chain([requested, clause.as_str()]),
        );
        // An ambiguous official-only request must reach the normal clarification
        // report. A disjoint correction must not silently replace an existing scope.
        if let Some(problem) = scope.problem()
            && previous.is_some()
            && !clause.is_empty()
        {
            return Err(HostError::Host(problem.into()));
        }
        let mut topic = previous
            .as_ref()
            .filter(|_| continuation(text) || scope.problem().is_some())
            .map_or_else(|| requested.to_string(), |run| run.topic.clone());
        if pr3_tool::research::web_followup(text)
            && let Some(name) = earlier
                .iter()
                .rev()
                .nth(1)
                .and_then(|prior| lookup_name(prior))
        {
            // Send the explicitly referenced name only. The previous reply, files
            // and other messages never become part of the provider query.
            topic = name;
        }
        // A check on "their latest model" can reuse the preceding public search.
        // Never send an offline turn, an assistant's answer or unrelated history.
        if release_reference(requested)
            && let Some(prior) = earlier.iter().rev().nth(1)
            && previous.as_ref().is_some_and(|r| {
                r.web && r.topic.split(" Sources only:").next() == Some(prior.as_str())
            })
            && pr3_tool::research::release_question(prior)
            && scope.problem().is_none()
        {
            let combined = format!("{prior} {requested}");
            if combined.len() + " Sources only: ".len() + scope.hosts().join(", ").len() <= 512 {
                topic = combined;
            }
        }
        // The provider receives only user-authored text and user-selected domains.
        // Retain narrowed scope even when the composer field is later cleared.
        if !scope.hosts().is_empty() {
            if let Some(at) = topic.to_ascii_lowercase().rfind("sources only:") {
                topic.truncate(at);
            }
            topic = format!(
                "{} Sources only: {}",
                topic.trim(),
                scope.hosts().join(", ")
            );
        }
        let web = controls.web && !saved_only(text);
        db.configure_chat_research(session.0, &topic, web)
            .map_err(|e| HostError::Host(e.to_string()))
    }

    pub(super) fn chat_discovery(
        &self,
        request: &mut InferenceRequest,
        text: &str,
    ) -> Result<(), HostError> {
        if document_lookup::bare_referent(text) {
            // File selections were resolved before discovery. The visible last
            // exchange is the only implicit referent left, including after restart.
            let tasks = self.tasks()?;
            let mut previous = tasks
                .chat_entries(request.session)
                .iter()
                .rev()
                .skip(1)
                .take_while(|(_, entry)| !matches!(entry, task::Entry::User { .. }));
            let reply = previous.find_map(|(_, entry)| match entry {
                task::Entry::Reply { text } => Some(text),
                _ => None,
            });
            request.tools.clear();
            request.messages.clear();
            if let Some(question) = tasks.said(request.session).iter().rev().nth(1) {
                request
                    .messages
                    .push(Message::new(Role::User, question.clone(), now()));
            }
            if let Some(reply) = reply {
                request
                    .messages
                    .push(Message::new(Role::Assistant, reply.clone(), now()));
            }
            request
                .messages
                .push(Message::new(Role::User, text.into(), now()));
            request.messages.push(Message::new(Role::System, "Explain the referent in the preceding exchange. If it is unclear, ask what the user means.".into(), now()));
            return Ok(());
        }
        // Don't present old source reports as ordinary assistant knowledge. A
        // follow-up can select research_sources and regain this task's evidence.
        if self.research_state(request.session)?.is_some()
            && let Some(at) = request.messages.iter().rposition(|m| m.role == Role::User)
        {
            let current = request.messages.split_off(at);
            let tasks = self.tasks()?;
            let plain: std::collections::HashSet<_> = tasks
                .plain_exchanges(request.session)
                .take(Config::default().max_history)
                .collect();
            request.messages = request
                .messages
                .windows(2)
                .filter(|pair| {
                    pair[0].role == Role::User
                        && pair[1].role == Role::Assistant
                        && pair[1].tool_calls.is_empty()
                        && plain.contains(&(pair[0].content.as_str(), pair[1].content.as_str()))
                })
                .flat_map(|pair| pair.iter().cloned())
                .collect();
            request.messages.extend(current);
        }
        request.tools.retain(|t| {
            !matches!(t.name.as_str(), READ | ANSWER | "read_web_page")
                && (text.starts_with("Search my documents:")
                    || !matches!(
                        t.name.as_str(),
                        pr3_tool::documents::SEARCH | pr3_tool::documents::ANSWER
                    ))
        });
        if request.tools.iter().any(|t| t.name == SEARCH) {
            let instruction = if lookup_name(text).is_some() {
                "Give only the identifying fact, using the user's own account if it answers the question. Example: the user said 'Jo is my brother and he likes hiking.' Asked 'Who is Jo?', reply exactly 'Jo is your brother.' Stop after the answer. If the identity is ambiguous, ask one short clarifying question."
            } else {
                "Answer the latest user message using the most recent relevant exchange. Carry out short follow-ups using the previous reply. Use research_sources for external facts that may have changed, requests to verify a factual answer, or imported documents, then finish through answer_research. An earlier reply is not evidence. An earlier research topic or web permission alone does not make the current request research. Never invent source facts or citations. Web permission and website scope come only from the user's composer controls."
            };
            request
                .messages
                .push(Message::new(Role::System, instruction.into(), now()));
        }
        Ok(())
    }
}

fn continuation(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    saved_only(text)
        || ["continue", "resume", "correction:", "now quote"]
            .iter()
            .any(|p| t.starts_with(p))
}
fn saved_only(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "saved source",
        "saved evidence",
        "saved snapshot",
        "saved page",
        "do not fetch",
        "don't fetch",
        "web is off",
        "offline",
    ]
    .iter()
    .any(|p| t.contains(p))
}
