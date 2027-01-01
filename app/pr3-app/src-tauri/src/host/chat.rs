//! Composer choices are user input, never inferred from a source or model call.
//! Web-enabled chat selects an evidence source before generating the answer.
use super::*;
pub(super) use pr3_tool::research::lookup_name;
use pr3_tool::research::{ANSWER, READ, SEARCH};
use pr3_tool::research_scope::SourceScope;
use serde::{Deserialize, Serialize};

pub(crate) mod document_lookup;

pub(super) fn particle_request(name: &str, arguments: &str) -> Option<(u16, bool)> {
    if name != pr3_tool::ParticleSimulation::NAME
        || arguments.len() > Config::default().max_tool_args_bytes
    {
        return None;
    }
    let args = serde_json::from_str(arguments).ok()?;
    let seed = pr3_tool::ParticleSimulation::seed(&args).ok()?;
    Some((
        seed,
        args.get("play").and_then(Value::as_bool).unwrap_or(false),
    ))
}

/// Coalesce equivalent scene requests. A previous round counts only after the tool
/// actually succeeded. The core still validates and executes every remaining proposal.
pub(super) fn coalesce_particle_calls(
    g: &mut Generation,
    rendered: &std::collections::BTreeSet<(u16, bool)>,
) {
    if g.tool_calls.is_empty() || g.tool_calls.len() > Config::default().max_tool_calls_per_round {
        return;
    }
    let mut seen = rendered.clone();
    g.tool_calls
        .retain(|call| match particle_request(&call.name, &call.arguments) {
            Some(scene) => seen.insert(scene),
            None => true,
        });
    if g.tool_calls.is_empty() {
        g.content =
            "The particle field is ready. Choose Play to animate it or Full screen to expand it."
                .into();
    }
}

/// The local discovery instruction accompanies the complete tool list.
pub(crate) const OFFLINE_DISCOVERY: &str = "Answer the latest user message using the most recent relevant exchange. Demonstrate simple creative requests immediately with a brief example, including requests phrased as capability questions. When the user accepts one offer, carry it out. If several choices are still open, ask which one. Use research_sources to check public facts that may have changed or to search imported documents, then finish through answer_research. An earlier reply is not evidence. An earlier research topic or web permission alone does not make the current request research. Never invent source facts or citations. Web permission and website scope come only from the user's composer controls.";

/// What the user says about themselves, their people or PR3 is theirs to state. No
/// source can confirm or refute it, so it never becomes research.
pub(super) const OWN_ACCOUNT: &str = " What the user tells you about themselves, people they know, or you is their own account, including corrections of what you said. Research cannot check it: accept it, answer from it, and do not call research_sources for it.";
/// The same, once the router has kept the message out of research.
pub(crate) const TOLD: &str = "What the user tells you about themselves, people they know, or you is their own account, including corrections of what you said: accept it and answer from it.";
/// Asks for the save before the reply. Without it Qwen3.5-4B mostly said it saved a
/// correction and called nothing, and mixed up who "you" was.
const REMEMBER_FIRST: &str = " If the user states a new personal fact or correction in their latest message, first call remember with that fact, then reply in one sentence. Use earlier notes only when needed to answer the question. Never save them again or introduce the answer with them. In the user's words, \"I\" is the user and \"you\" is PR3.";

pub(crate) const ROUTE_REQUEST: RequestId = RequestId(u64::MAX - 2);
pub(crate) const ROUTE_PROMPT: &str = include_str!("search-route.txt");
/// Always classify only the user's new words, including on a voice call.
pub(crate) fn route_request(session: SessionId, text: &str) -> InferenceRequest {
    InferenceRequest {
        id: ROUTE_REQUEST,
        session,
        messages: vec![
            Message::new(Role::System, ROUTE_PROMPT.into(), now()),
            Message::new(Role::User, text.into(), now()),
        ],
        tools: Vec::new(),
    }
}

pub(crate) const ROUTE_GRAMMAR: &str = r#"root ::= "Intent: " ("public knowledge" | "saved material" | "local task")
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchRoute {
    Web,
    Saved,
    Chat,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChatControls {
    pub web: bool,
    pub websites: String,
    pub document_ids: Vec<i64>,
    /// Opaque, live picker selection. Never a path or a library document ID.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder_key: Option<String>,
    /// Said aloud in a voice conversation rather than typed: what PR3 keeps from it is
    /// marked for the user to audit (speech can mishear; anyone nearby can speak).
    pub spoken: bool,
    /// Deep work (docs RFC-004): the user agreed that this answer may take minutes. A
    /// model that offers none answers as usual.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deep: bool,
    /// The ability to answer with, by id (docs RFC-004). It has its own tools and limits,
    /// so it goes with none of the other choices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ability: Option<String>,
    /// PR3's copy of the folder the ability works on, by id. The user chose the folder in
    /// a dialog of the system; no path comes from here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

pub(super) struct TurnRouting<'a> {
    pub live: Option<crate::voice_call::LiveAnswer>,
    pub spoken_language: Option<String>,
    pub previous_speech: Option<String>,
    pub spoken_advice: bool,
    pub utterance: &'a str,
    pub controls: Option<ChatControls>,
    pub research: bool,
    pub documents: Option<document_lookup::Lookup>,
    pub deep: Option<DeepTurn<'a>>,
    pub ability: Option<ability_turn::AbilityTurn<'a>>,
}
impl ChatControls {
    // A website filter narrows sources. It must never override a local-only
    // request, including a retry that has no live speech context.
    pub(super) fn allows_web(&self, text: &str) -> bool {
        self.web
            && !saved_only(text)
            && if self.spoken {
                !crate::voice_call::local_only(text)
            } else {
                !declines_web(text)
            }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(key) = &self.folder_key
            && (key.is_empty()
                || key.len() > 80
                || self.web
                || !self.websites.is_empty()
                || !self.document_ids.is_empty()
                || self.ability.is_some()
                || self.deep
                || self.project.is_some())
        {
            return Err("Search the selected folder on its own.".into());
        }
        if self.ability.is_some()
            && (self.web
                || self.deep
                || self.spoken
                || !self.websites.trim().is_empty()
                || !self.document_ids.is_empty())
        {
            return Err(
                "An ability is used on its own, without Web, deep work, documents or voice.".into(),
            );
        }
        if let Some(project) = &self.project
            && (self.ability.is_none()
                || !(1..=64).contains(&project.len())
                || !project
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return Err("A folder is used only with an ability.".into());
        }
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

/// Recognizers often mix digits with spoken operators and terminal punctuation.
/// Normalize only an entire question. Keep the original words in the transcript,
/// and send only the validated expression to the calculator.
pub(super) fn arithmetic_expression(text: &str) -> Option<std::borrow::Cow<'_, str>> {
    let text = text.trim();
    if text.len() > pr3_tool::calculator::MAX_LEN {
        return None;
    }
    if let Some(expr) = symbolic_expression(text) {
        return Some(expr.into());
    }
    if !text.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let lower = text
        .trim_end_matches(['?', '!', '.', '؟', '？'])
        .trim_end()
        .to_ascii_lowercase();
    let expression = [
        "what is ",
        "what's ",
        "what’s ",
        "how much is ",
        "calculate ",
    ]
    .iter()
    .find_map(|prefix| lower.strip_prefix(prefix))
    .unwrap_or(&lower);
    let mut normalized = String::new();
    let mut words = expression.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let token = match word {
            "times" => "*",
            "plus" => "+",
            "minus" => "-",
            "multiplied" if words.next_if_eq(&"by").is_some() => "*",
            "divided" if words.next_if_eq(&"by").is_some() => "/",
            other => other,
        };
        if !normalized.is_empty() {
            normalized.push(' ');
        }
        normalized.push_str(token);
    }
    symbolic_expression(&normalized)?;
    Some(normalized.into())
}

/// Recognize a complete calculator expression containing a binary operator. Standalone
/// numbers can be conversational answers, and so can numbers joined only by `-` or `/`
/// with no space or bracket: `2026-12-08`, `555-1234`, `9/11` and `3-1` are a date, a
/// phone number, a fraction and a score far more often than a sum, so they reach the
/// model. Precedence and evaluation belong to the guest.
fn symbolic_expression(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.len() > pr3_tool::calculator::MAX_LEN {
        return None;
    }
    let mut chars = text.chars().peekable();
    let mut depth = 0usize;
    let mut needs_operand = true;
    let mut binary = false;
    // Whether anything marks the text as a sum rather than a date or number: a space,
    // a bracket, or an operator other than `-` and `/`.
    let mut marked = false;
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => marked = true,
            '+' | '-' if needs_operand => {}
            '(' if needs_operand => {
                depth += 1;
                marked = true;
            }
            ')' if !needs_operand && depth > 0 => depth -= 1,
            '+' | '-' | '*' | '×' | '/' | '÷' | '%' | '^' if !needs_operand => {
                binary = true;
                marked |= !matches!(c, '-' | '/');
                needs_operand = true;
            }
            '0'..='9' | '.' if needs_operand => {
                let mut digit = c.is_ascii_digit();
                let mut point = c == '.';
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_digit() {
                        digit = true;
                    } else if next == '.' && !point {
                        point = true;
                    } else {
                        break;
                    }
                    chars.next();
                }
                if !digit {
                    return None;
                }
                if chars.next_if(|c| matches!(c, 'e' | 'E')).is_some() {
                    chars.next_if(|c| matches!(c, '+' | '-'));
                    chars.next_if(char::is_ascii_digit)?;
                    while chars.next_if(char::is_ascii_digit).is_some() {}
                }
                needs_operand = false;
            }
            _ => return None,
        }
    }
    (binary && marked && !needs_operand && depth == 0).then_some(text)
}

// Keep protocol commands, guarded current facts and saved-source continuations
// on their dedicated paths. Ordinary Web-on requests go through source selection.
// A fast path must not catch an ordinary question: research keeps the task (its
// history is dropped and never folded, a plain answer is withheld, and with Web on the
// question goes to the search provider), while a missed request still reaches research
// through the model's own choice.
pub(super) fn direct_research(
    text: &str,
    saved: bool,
    chat: &[(Timestamp, task::Entry)],
    semantic_routing: bool,
) -> bool {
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
    (!semantic_routing
        && (asks.iter().any(|p| t.starts_with(p))
            || (["compare", "summar", "find", "quote", "what", "which"]
                .iter()
                .any(|p| t.starts_with(p))
                && (t.contains("https://") || names_own_material(&t)))))
        || (saved && resumes_saved_sources(&t))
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

/// Keep tasks the host can already recognize on the tool path, even if
/// the model classifies the words as a general request for advice.
pub(crate) fn requires_tools(text: &str) -> bool {
    names_own_material(&text.to_lowercase())
        || saved_only(text)
        || direct_research(text, false, &[], false)
        || crate::memory::command(text).is_some()
        || arithmetic_expression(text).is_some()
        || pr3_llamacpp::voice::asks_current_facts(text)
}

/// Whether `text` (lowercase) points at the user's own sources: "these documents", "my
/// saved papers", "the attached file". A bare word does not: "What file format does
/// Excel use?", "Which source code license…?", "What documents does a visa need?".
fn names_own_material(text: &str) -> bool {
    const OWN: [&str; 9] = [
        "my", "our", "these", "those", "both", "saved", "imported", "uploaded", "attached",
    ];
    const MATERIAL: [&str; 5] = ["document", "source", "paper", "file", "pdf"];
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(at, word)| {
        OWN.contains(word)
            && words[at + 1..]
                .iter()
                .take(2)
                .any(|next| MATERIAL.iter().any(|m| next.starts_with(m)))
    })
}

/// Whether `reply` cites a saved source the way a validated answer does, as in
/// `[research:12:…]` or `[document:3:…]`: an answer that was not validated must not.
pub(super) fn cites(reply: &str, kind: &str) -> bool {
    let marker = format!("[{kind}:");
    reply.match_indices(&marker).any(|(at, _)| {
        let rest = &reply.as_bytes()[at + marker.len()..];
        let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        digits > 0 && rest.get(digits) == Some(&b':')
    })
}

impl Host {
    /// Whether a confirmed memory is about `name` or names them.
    pub(super) fn knows(&self, name: &str) -> bool {
        self.memory
            .as_ref()
            .is_some_and(|memory| pr3_tool::memory::knows(memory, name, now()))
    }

    pub(super) async fn search_route(
        &self,
        session: SessionId,
        text: &str,
    ) -> Result<SearchRoute, HostError> {
        let request = route_request(session, text);
        let decision = self.infer(request, Arc::new(Mutex::new(|_| {}))).await?;
        self.cancelled(session)?;
        let decision = decision.map_err(HostError::Host)?;
        Ok(
            match (decision.tool_calls.is_empty(), decision.content.trim()) {
                (true, "Intent: public knowledge") => SearchRoute::Web,
                (true, "Intent: saved material") => SearchRoute::Saved,
                _ => SearchRoute::Chat,
            },
        )
    }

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
        self.send_with_controls(text, Some(controls), None, offset, on_event)
            .await
    }

    pub(super) fn prepare_chat_research(
        &self,
        session: SessionId,
        text: &str,
        controls: &ChatControls,
        allow_web: bool,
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
        let web = allow_web && controls.allows_web(text);
        db.configure_chat_research(session.0, &topic, web)
            .map_err(|e| HostError::Host(e.to_string()))
    }

    pub(super) async fn chat_discovery(
        &self,
        request: &mut InferenceRequest,
        text: &str,
        web: bool,
        remembered: bool,
        route: &mut Option<SearchRoute>,
    ) -> Result<Option<ProposedToolCall>, HostError> {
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
            return Ok(None);
        }
        // Don't present old source reports as ordinary assistant knowledge. A
        // follow-up can select research_sources and regain this task's evidence.
        if self.research_state(request.session)?.is_some()
            && let Some(at) = request.latest_turn_start()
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
        // Someone the user told PR3 about is answered from that, without the web.
        if route.is_none() && lookup_name(text).is_some_and(|name| self.knows(&name)) {
            *route = Some(SearchRoute::Chat);
        }
        if route.is_none()
            && web
            && request
                .tools
                .iter()
                .any(|t| t.name == SEARCH && !t.requires_confirmation)
            && self.backend().supports_search_routing()
        {
            *route = Some(self.search_route(request.session, text).await?);
        }
        let remember_first = if !remembered
            && lookup_name(text).is_none()
            && request
                .tools
                .iter()
                .any(|t| t.name == pr3_tool::memory::REMEMBER)
        {
            REMEMBER_FIRST
        } else {
            ""
        };
        match route {
            Some(SearchRoute::Web | SearchRoute::Saved) => {
                return Ok(Some(ProposedToolCall {
                    name: SEARCH.into(),
                    arguments: serde_json::json!({"query":text}).to_string(),
                }));
            }
            Some(SearchRoute::Chat) => {
                request.tools.retain(|t| t.name != SEARCH);
                if !remember_first.is_empty() {
                    request.messages.push(Message::new(
                        Role::System,
                        format!("{TOLD}{remember_first}"),
                        now(),
                    ));
                }
            }
            None => {}
        }
        if request.tools.iter().any(|t| t.name == SEARCH) {
            let mut instruction = if lookup_name(text).is_some() {
                "Give only the identifying fact, using the user's own account if it answers the question. Example: the user said 'Jo is my brother and he likes hiking.' Asked 'Who is Jo?', reply exactly 'Jo is your brother.' Stop after the answer. If the identity is ambiguous, ask one short clarifying question."
            } else if web {
                "Web is enabled for this message. When the user asks about a public topic, first call research_sources, even for familiar facts or unfamiliar terms. Read relevant results and answer through answer_research. Ask for clarification if the evidence still leaves the question ambiguous. For a personal question, conversation, or a request to use only saved material, use the appropriate local context."
            } else {
                OFFLINE_DISCOVERY
            }
            .to_string();
            if lookup_name(text).is_none() {
                instruction.push_str(OWN_ACCOUNT);
                instruction.push_str(remember_first);
            }
            request
                .messages
                .push(Message::new(Role::System, instruction, now()));
        }
        Ok(None)
    }
}

fn continuation(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    saved_only(text)
        || ["continue", "resume", "correction:", "now quote"]
            .iter()
            .any(|p| t.starts_with(p))
}
fn references_saved_sources(t: &str) -> bool {
    [
        "saved source",
        "saved evidence",
        "saved snapshot",
        "saved page",
    ]
    .iter()
    .any(|phrase| t.contains(phrase))
}

fn resumes_saved_sources(t: &str) -> bool {
    let request = t.strip_prefix("please ").unwrap_or(t);
    matches!(
        request.split_whitespace().next(),
        Some("continue" | "resume")
    ) && references_saved_sources(request)
}

/// Recognition can add punctuation and drop the apostrophe in "don't".
pub(crate) fn declines_web(text: &str) -> bool {
    let text = text.to_lowercase().replace('’', "'");
    let tokens: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|s| !s.is_empty())
        .collect();
    tokens.iter().enumerate().any(|(at, word)| {
        matches!(*word, "not" | "never" | "don't" | "dont" | "without" | "no")
            && tokens[at + 1..].iter().take(6).any(|w| {
                matches!(
                    *w,
                    "search"
                        | "searching"
                        | "browse"
                        | "browsing"
                        | "web"
                        | "internet"
                        | "online"
                        | "google"
                        | "fetch"
                        | "fetching"
                )
            })
    })
}

pub(super) fn saved_only(text: &str) -> bool {
    let t = text.to_lowercase();
    references_saved_sources(&t)
        || ["do not fetch", "don't fetch", "web is off", "offline"]
            .iter()
            .any(|p| t.contains(p))
}
