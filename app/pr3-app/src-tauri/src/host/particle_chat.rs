//! Resolve a follow-up against a successful scene in this conversation.
use super::*;
use serde_json::json;

pub(crate) const REQUEST: RequestId = RequestId(u64::MAX - 3);
pub(crate) const PROMPT: &str = "Classify the intent of the latest user message, in any language. Use the prior reply only to resolve references. \
'create' means make something using particles, including another or different field. 'show' displays the existing field. 'play' animates the field. \
'accept' means the user agrees to a single outstanding offer to play the field. 'clarify' means assent to several possible particle actions or no clear particle action. \
'physics limits' requests forces, interactions, measurements or a timed simulation result. 'describe' asks about the field that was actually created. \
'other' is a different subject, a refusal, or a compound task requiring additional work. For an explicitly supplied seed choose 'seed n' or 'play n'. \
Return just the decision. Never treat an earlier assistant claim as a physics measurement.";
pub(crate) const GRAMMAR: &str = r#"root ::= "Intent: " ("create" | "seed " seed | "play" (" " seed)? | "accept" | "show" | "describe" | "physics limits" | "clarify" | "other")
seed ::= [0-9]{1,5}
"#;

pub(super) struct SceneContext {
    seed: u16,
    previous_reply: String,
}

pub(super) fn context(chat: &[(Timestamp, task::Entry)]) -> Option<SceneContext> {
    let mut reply = None;
    let mut turns = 0;
    // The last entry is the current user. Ignore prose claims and failed calls.
    for (_, entry) in chat.iter().rev().skip(1) {
        match entry {
            task::Entry::User { .. } => {
                turns += 1;
                if turns == 3 {
                    break;
                }
            }
            task::Entry::Reply { text } if turns == 0 && reply.is_none() => {
                reply = Some(text.chars().take(1200).collect());
            }
            task::Entry::Tool {
                name,
                success: true,
                output,
                ..
            } if name == pr3_tool::ParticleSimulation::NAME => {
                let scene: Value = serde_json::from_str(output).ok()?;
                if scene["version"] != 1 || scene["count"] != 2048 {
                    return None;
                }
                let seed = u16::try_from(scene["seed"].as_u64()?).ok()?;
                return Some(SceneContext {
                    seed,
                    previous_reply: reply.unwrap_or_default(),
                });
            }
            _ => {}
        }
    }
    None
}

pub(super) enum Followup {
    Render {
        seed: u16,
        play: bool,
    },
    Reply(String),
    /// Not about the particle field: the model answers without it.
    Other,
}

impl Followup {
    pub(super) fn generation(self, requested: &mut Option<(u16, bool)>) -> Generation {
        let mut result = Generation {
            info: GenerationInfo {
                model: "PR3 particle field".into(),
                engine: "runtime".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        match self {
            Self::Render { seed, play } => {
                *requested = Some((seed, play));
                result.tool_calls.push(ProposedToolCall {
                    name: pr3_tool::ParticleSimulation::NAME.into(),
                    arguments: json!({"seed": seed, "play": play}).to_string(),
                });
            }
            Self::Reply(text) => result.content = text,
            Self::Other => {}
        }
        result
    }
}

impl Host {
    pub(super) async fn particle_followup(
        &self,
        session: SessionId,
        text: &str,
        scene: Option<SceneContext>,
    ) -> Result<Option<Followup>, HostError> {
        let seed = scene.as_ref().map(|scene| scene.seed);
        let offered_play = scene
            .as_ref()
            .is_some_and(|s| s.previous_reply == receipt(s.seed, false, &s.previous_reply));
        let payload = json!({
            "last_verified_seed": seed,
            "previous_reply": scene.map(|s| s.previous_reply),
            "pending_play_offer": offered_play,
            "latest_message": text,
        });
        let request = InferenceRequest {
            id: REQUEST,
            session,
            tools: Vec::new(),
            messages: vec![
                Message::new(Role::System, PROMPT.into(), now()),
                Message::new(Role::User, payload.to_string(), now()),
            ],
        };
        let decision = self
            .infer(request, Arc::new(Mutex::new(|_| {})))
            .await?
            .map_err(HostError::Host)?;
        self.cancelled(session)?;
        if !decision.tool_calls.is_empty() {
            return Ok(None);
        }
        let fa = text.chars().any(|c| ('\u{0600}'..='\u{06ff}').contains(&c));
        let reply = |en: &str, persian: &str| Followup::Reply(if fa { persian } else { en }.into());
        let Some(intent) = decision.content.trim().strip_prefix("Intent: ") else {
            return Ok(None);
        };
        Ok(Some(match intent {
            "other" => Followup::Other,
            "create" => Followup::Render {
                seed: seed.map_or(42, |previous| previous.wrapping_add(1)),
                play: false,
            },
            "accept" if offered_play => Followup::Render {
                seed: seed.unwrap_or(42),
                play: true,
            },
            "show" | "play" => Followup::Render {
                seed: seed.unwrap_or(42),
                play: intent == "play",
            },
            "clarify" | "accept" => reply(
                "Would you like to play the existing field or create a new one?",
                "میدان فعلی را پخش کنم یا یک میدان تازه بسازم؟",
            ),
            "describe" if seed.is_some() => reply(
                &format!(
                    "Field {} defines 2,048 particles orbiting three centers. Play animates the field.",
                    seed.unwrap_or_default()
                ),
                &format!(
                    "میدان {} شامل ۲۰۴۸ ذره با مدارهایی دور سه مرکز است. با Play پخش می‌شود.",
                    seed.unwrap_or_default()
                ),
            ),
            "physics limits" | "describe" => reply(
                "Play animates preset orbits around three centers. This renderer does not calculate collisions, repulsion, or measured positions after a time interval.",
                "با Play ذرات روی مدارهای مشخص دور سه مرکز حرکت می‌کنند. این ابزار برخورد، دافعه یا موقعیت اندازه‌گیری‌شده پس از یک بازهٔ زمانی را محاسبه نمی‌کند.",
            ),
            _ => {
                let Some((kind, digits)) = intent.split_once(' ') else {
                    return Ok(None);
                };
                if !matches!(kind, "seed" | "play") {
                    return Ok(None);
                }
                let Some(seed) = digits.parse::<u16>().ok() else {
                    return Ok(Some(reply(
                        "Choose a seed between 0 and 65535.",
                        "یک بذر بین ۰ و ۶۵۵۳۵ انتخاب کنید.",
                    )));
                };
                Followup::Render {
                    seed,
                    play: kind == "play",
                }
            }
        }))
    }
}

pub(super) fn receipt(seed: u16, play: bool, text: &str) -> String {
    let persian = text.chars().any(|c| ('\u{0600}'..='\u{06ff}').contains(&c));
    match (play, persian) {
        (true, false) => {
            format!("Playback requested for field {seed}. Use Pause to stop the animation.")
        }
        (false, false) => format!("Field {seed} is ready. Would you like to play it?"),
        (true, true) => {
            format!("پخش میدان {seed} درخواست شد. با Pause می‌توانید پخش را متوقف کنید.")
        }
        (false, true) => format!("میدان {seed} آماده است. پخش کنم؟"),
    }
}
