//! A message answered with an ability (docs RFC-004, Sec. 4): the model has the ability's
//! guide and the tools it lists, and nothing else of PR3's. No memory, web or document
//! enters the message, and its limits end with it. The chat keeps what PR3 saw of the
//! ability's check, whatever the model says about it.
use super::*;
use crate::ability::{Abilities, GUIDE_OPENING, LABEL, Limits, Manifest, RECORD, Use, View};
use pr3_core::{Ability, Permissions};

/// What PR3 saw of the check in one message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Checks {
    /// How the last check ended.
    last: Option<bool>,
    /// Something may have changed since then or, without one, since the message began.
    changed: bool,
}

impl Checks {
    pub fn record(&mut self, is_check: bool, read_only: bool, success: bool) {
        if is_check {
            *self = Self {
                last: Some(success),
                changed: false,
            };
        } else if !read_only {
            // A call that failed may have changed something before it did.
            self.changed = true;
        }
    }

    /// Whether the work, as it stands, passed its check.
    pub fn passed(self) -> bool {
        self.last == Some(true) && !self.changed
    }

    pub fn line(self, check: &str) -> String {
        match (self.last, self.changed) {
            (Some(true), false) => format!("Checked: {check} passed"),
            (Some(false), false) => format!("Checked: {check} failed"),
            (Some(_), true) => format!("Not checked: something changed after {check} last ran"),
            (None, true) => format!("Not checked: {check} did not run"),
            (None, false) => "Nothing was changed, so nothing was checked".into(),
        }
    }
}

/// The folders the user chose for abilities to work on (`project.rs`).
pub trait Projects: Send + Sync {
    /// Makes `project` the one of `session`, or finds the one it has, and takes over what
    /// the user changed in the folder since. Fails if there is none to work on.
    fn begin(&self, project: Option<&str>, session: SessionId) -> Result<(), String>;
    /// Deletes the copies of chats that `exists` does not know.
    fn keep(&self, exists: &dyn Fn(u64) -> bool);
}

/// One message's use of an ability. The session gets its ordinary tools and limits back
/// when this ends, however it ends.
pub(crate) struct AbilityTurn<'a> {
    host: &'a Host,
    session: SessionId,
    id: String,
    used: Use,
    deep: Option<DeepTurn<'a>>,
    checks: Checks,
}

impl<'a> AbilityTurn<'a> {
    fn begin(host: &'a Host, session: SessionId, id: &str) -> Result<Self, HostError> {
        let used = host
            .abilities()
            .ok_or_else(|| HostError::Host("Abilities are not available.".into()))?
            .begin(id, &|manifest, allowed| {
                host.ability_problem(manifest, allowed)
            })
            .map_err(HostError::Host)?;
        let manifest = &used.manifest;
        host.core()?.use_ability(
            session,
            Some(&Ability {
                tools: &manifest.tools,
                agreed: manifest.grants(),
                allowed: used.allowed,
            }),
        )?;
        // From here on dropping this takes the ability from the session again.
        let mut turn = Self {
            host,
            session,
            id: id.to_string(),
            deep: None,
            checks: Checks::default(),
            used,
        };
        if let Some(limits) = turn.used.manifest.limits {
            turn.deep = Some(
                DeepTurn::begin_within(host, session, limits.core(), Some(limits.room()))
                    .ok_or_else(|| {
                        HostError::Host(format!(
                            "{} needs a model that offers deep work. Send the message without \
                             it, or choose another model in Settings.",
                            turn.used.manifest.name
                        ))
                    })?,
            );
        }
        Ok(turn)
    }

    /// The guide as the first system message; `shaping.rs` joins it to PR3's own
    /// instructions, which no long conversation pushes out of the model's window.
    fn guide(&self) -> Message {
        Message::new(
            Role::System,
            format!(
                "{GUIDE_OPENING}{}. Use only the tools offered now.\n\n{}",
                self.used.manifest.name,
                self.used.guide.trim()
            ),
            now(),
        )
    }

    /// What PR3 records of this use, as a row of the chat. No tool has its name, so a
    /// model cannot write one.
    fn record(&self) -> TurnEvent {
        let manifest = &self.used.manifest;
        TurnEvent::Tool {
            name: RECORD.into(),
            arguments: serde_json::json!({
                "ability": self.id,
                "name": manifest.name,
                "version": manifest.version,
            })
            .to_string(),
            success: self.checks.passed(),
            output: self.checks.line(&manifest.check),
            sources: None,
        }
    }
}

impl Drop for AbilityTurn<'_> {
    fn drop(&mut self) {
        if let Ok(mut core) = self.host.core() {
            let _ = core.use_ability::<&str>(self.session, None);
        }
    }
}

impl Host {
    /// Offers `abilities`, whose tools stay off in every chat that uses none.
    pub fn with_abilities(
        mut self,
        abilities: Abilities,
        tools: Vec<Box<dyn Tool>>,
    ) -> Result<Self, HostError> {
        for tool in tools {
            let spec = tool.spec();
            let name = spec.name.clone();
            if spec.requires_confirmation || name == RECORD {
                return Err(HostError::Host(format!(
                    "'{name}' cannot be a tool of an ability"
                )));
            }
            self.core()?.register_ability_tool(spec)?;
            self.tools.insert(name, Arc::from(tool));
        }
        self.abilities = Some(Arc::new(abilities));
        Ok(self)
    }

    /// Lets abilities work on the folders in `projects`.
    pub fn with_projects(mut self, projects: Arc<dyn Projects>) -> Self {
        self.projects = Some(projects);
        // At the start, no chats at all more likely means that they could not be read.
        if self
            .tasks()
            .ok()
            .and_then(|t| t.all())
            .is_some_and(|t| !t.is_empty())
        {
            self.drop_projects_of_gone_chats();
        }
        self
    }

    /// Once a chat is deleted, PR3 keeps nothing of its folder either.
    pub(super) fn drop_projects_of_gone_chats(&self) {
        if let Some(projects) = &self.projects
            && let Some(chats) = self.tasks().ok().and_then(|tasks| tasks.all())
        {
            projects.keep(&|id| chats.contains(&id));
        }
    }

    pub fn abilities(&self) -> Option<&Arc<Abilities>> {
        self.abilities.as_ref()
    }

    pub fn ability_list(&self) -> Vec<View> {
        self.abilities.as_ref().map_or_else(Vec::new, |a| {
            a.list(&|manifest, allowed| self.ability_problem(manifest, allowed))
        })
    }

    pub fn download_ability(
        &self,
        id: &str,
        costly: impl Fn() -> bool + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Result<(), String> {
        self.abilities()
            .ok_or("Abilities are not available.")?
            .download(
                id,
                &|manifest, allowed| self.ability_problem(manifest, allowed),
                costly,
                changed,
            )
            .map(|_| ())
    }

    /// Why this version of PR3 cannot give `manifest` its tools, if it cannot.
    fn ability_problem(&self, manifest: &Manifest, allowed: Permissions) -> Option<String> {
        let checked = self.core().map(|core| {
            core.check_ability(&Ability {
                tools: &manifest.tools,
                agreed: manifest.grants(),
                allowed,
            })
        });
        match checked {
            Ok(Ok(())) => None,
            Ok(Err(why)) => Some(format!("This version of PR3 cannot run it: {why}.")),
            Err(e) => Some(e.to_string()),
        }
    }

    /// The limits `controls` bring to a message, if the ability they name has its own.
    pub(super) fn ability_limits(&self, controls: &chat::ChatControls) -> Option<Limits> {
        self.abilities()?.limits(controls.ability.as_deref()?)
    }

    /// The ability the current chat's last message was sent with, if it is still here.
    pub fn chat_ability(&self) -> Result<Option<String>, String> {
        let Some(current) = self.current_task()? else {
            return Ok(None);
        };
        Ok(self
            .sent_with_ability(SessionId(current.card.id))
            .map_err(|e| e.to_string())?
            .filter(|id| self.ability_list().iter().any(|a| a.id == *id && a.usable)))
    }

    /// The ability the last message of `session` was sent with.
    pub(super) fn sent_with_ability(
        &self,
        session: SessionId,
    ) -> Result<Option<String>, HostError> {
        let (Some(store), Some(last)) = (&self.research_store, self.tasks()?.said(session).pop())
        else {
            return Ok(None);
        };
        let saved = store
            .lock()
            .map_err(|_| HostError::Host("Research storage is unavailable".into()))?
            .chat_request(session.0, &last)
            .map_err(|e| HostError::Host(e.to_string()))?;
        Ok(saved
            .and_then(|s| serde_json::from_str::<chat::ChatControls>(&s).ok())
            .and_then(|c| c.ability))
    }

    /// Runs the user's message with the ability `id`.
    pub(super) async fn ability_turn<F>(
        &self,
        session: SessionId,
        mut routing: chat::TurnRouting<'_>,
        id: &str,
        utc_offset_minutes: i32,
        on_event: F,
    ) -> Result<Vec<Action>, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        self.preempt_background();
        let settled = self.settling.lock().await;
        self.cancelled(session)?;
        // An ability may change files and run programs. What a web page or a document said
        // earlier in the thread must not steer that.
        let outside = {
            let core = self.core()?;
            self.tasks()?
                .read_outside(session, &|tool| core.is_ability_tool(tool))
        };
        if outside {
            return Err(HostError::Host(
                "This thread has read a web page or a document, so an ability cannot be used in \
                 it. Start a new thread for it."
                    .into(),
            ));
        }
        let stop = self.tasks()?.cancellation(session).unwrap_or_default();
        let text = routing.utterance;
        let restoring = self.core()?.history(session).next().is_none();
        self.restore(session)?;
        let on_event = Arc::new(Mutex::new(on_event));
        self.catch_up(session, &on_event, &stop).await?;
        self.cancelled(session)?;
        // The user's own earlier words that a summary or a restart left out.
        let remembered = self
            .core()?
            .history(session)
            .filter(|m| m.role == Role::User)
            .count();
        let earlier = self.tasks()?.said(session);
        let context = if restoring {
            pr3_tool::memory::task_context(&earlier, text)
        } else if earlier.len().saturating_sub(1) > remembered {
            pr3_tool::memory::relevant_task_context(&earlier, text)
        } else {
            None
        };
        let ability = AbilityTurn::begin(self, session, id)?;
        if ability.used.manifest.uses_folder()
            && let Some(projects) = self.projects.clone()
        {
            let project = routing.controls.as_ref().and_then(|c| c.project.clone());
            tauri::async_runtime::spawn_blocking(move || {
                projects.begin(project.as_deref(), session)
            })
            .await
            .map_err(|e| HostError::Host(e.to_string()))?
            .map_err(HostError::Host)?;
            self.cancelled(session)?;
        }
        let notes: Vec<&str> = context.iter().map(String::as_str).collect();
        // If the core refuses the message, no turn was started.
        let queue = self.step(
            view::Input::Utterance {
                session,
                content: text,
                notes: &notes,
                at: now(),
            },
            &[],
        )?;
        drop(settled);
        routing.ability = Some(ability);
        self.finish_turn(session, queue, utc_offset_minutes, routing, on_event)
            .await
    }

    /// `drive` for a message with an ability: the model and the ability's tools take turns
    /// until it answers.
    pub(super) async fn drive_ability<F>(
        &self,
        ability: &mut AbilityTurn<'_>,
        utterance: &str,
        mut queue: Vec<Action>,
        utc_offset_minutes: i32,
        on_event: &Arc<Mutex<F>>,
        generated_text: &mut Vec<Option<String>>,
    ) -> Result<Vec<Action>, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        let session = ability.session;
        let mut for_ui = Vec::new();
        for _ in 0..MAX_DEEP_ROUND_TRIPS {
            if queue.is_empty() {
                return Ok(for_ui);
            }
            let action = queue.remove(0);
            if matches!(
                action,
                Action::Infer(_) | Action::CallTool(_) | Action::Propose(_)
            ) {
                self.cancelled(session)?;
            }
            match action {
                Action::Infer(mut request) => {
                    request.messages.insert(0, ability.guide());
                    let id = request.id;
                    let generated = self
                        .infer_step(request, Arc::clone(on_event), ability.deep.as_mut())
                        .await;
                    self.cancelled(session)?;
                    let most = self.core()?.limits(session).max_input_bytes;
                    generated_text.push(kept_output(&generated, most));
                    let answer = match generated {
                        Ok(Ok(mut g)) => {
                            if !g.tool_calls.is_empty() {
                                // A proposal is not a completion.
                                g.content.clear();
                            } else if g.info.truncated {
                                g.content.push('…');
                                self.tasks()?.cut(session);
                            }
                            Ok(g)
                        }
                        Ok(Err(reason)) => Err(reason),
                        Err(error) => Err(error.to_string()),
                    };
                    let proposed: Vec<view::ProposedToolCall<'_>>;
                    let input = match &answer {
                        Ok(g) => {
                            proposed = g.tool_calls.iter().map(ProposedToolCall::view).collect();
                            view::Input::ModelOutput {
                                request: id,
                                content: &g.content,
                                tool_calls: &proposed,
                                info: g.info.view(),
                                at: now(),
                            }
                        }
                        Err(reason) => view::Input::ModelFailed {
                            request: id,
                            reason,
                            at: now(),
                        },
                    };
                    queue.extend(self.step(input, generated_text)?);
                }
                Action::CallTool(call) => {
                    let earlier = self.tasks()?.said(session);
                    // Fails closed: with the runtime unreadable, assume outside text.
                    let read_untrusted = self
                        .tasks()
                        .map(|tasks| tasks.read_untrusted(session))
                        .unwrap_or(true)
                        || self
                            .core()
                            .map(|core| !core.untrusted_calls(session).is_empty())
                            .unwrap_or(true);
                    let ctx = ToolContext {
                        now: now(),
                        utc_offset_minutes,
                        session,
                        utterance: utterance.to_string(),
                        earlier,
                        read_untrusted,
                    };
                    let read_only = self
                        .tools
                        .get(&call.name)
                        .is_some_and(|tool| tool.spec().read_only);
                    let is_check = call.name == ability.used.manifest.check;
                    // Counted before it runs: a tool may change something and then crash.
                    ability.checks.record(false, read_only || is_check, false);
                    let ToolOutput { result, sources } =
                        self.run_tool(&call, ctx, false, None).await;
                    let (success, output) = match result {
                        Ok(text) => (true, text),
                        Err(error) => (false, error),
                    };
                    if is_check {
                        ability.checks.record(true, read_only, success);
                    }
                    let labels = self
                        .core()?
                        .tool_sources(&call.name, &sources)
                        .map(|_| vec![format!("{LABEL}{}", ability.id)]);
                    if let Ok(mut emit) = on_event.lock() {
                        emit(TurnEvent::Tool {
                            name: call.name.clone(),
                            arguments: call.arguments.clone(),
                            success,
                            output: output.clone(),
                            sources: labels,
                        });
                    }
                    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
                    queue.extend(self.step(
                        view::Input::ToolOutcome {
                            call_id: &call.id,
                            success,
                            output: &output,
                            sources: &sources,
                            at: now(),
                        },
                        generated_text,
                    )?);
                }
                // An ability's manifest cannot ask for a tool that needs a confirmation of
                // each call; a base tool that does is refused here.
                Action::Propose(call) => queue.extend(self.step(
                    view::Input::ToolOutcome {
                        call_id: &call.id,
                        success: false,
                        output: "An ability cannot take this action.",
                        sources: &[],
                        at: now(),
                    },
                    generated_text,
                )?),
                other => for_ui.push(other),
            }
        }
        if queue.is_empty() {
            Ok(for_ui)
        } else {
            Err(HostError::TooManyRoundTrips)
        }
    }

    /// Adds what PR3 saw of the check to the chat, whether the turn ended or was stopped.
    pub(super) fn record_ability<F>(&self, ability: &AbilityTurn<'_>, on_event: &Arc<Mutex<F>>)
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        if let Ok(mut emit) = on_event.lock() {
            emit(ability.record());
        }
    }
}
