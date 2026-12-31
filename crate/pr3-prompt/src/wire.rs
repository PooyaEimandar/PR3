//! Shaped chats on the wire (`pr3-protocol`): what a device sends a model server, and what
//! the server reads back into PR3's own types to render exactly as the device would.
//! Sampling settings travel in thousandths, so the protocol's types stay `Eq`.

use pr3_core::{ProposedToolCall, Role};
use pr3_protocol::{ShapedChat, ShapedMessage, ShapedTool};

use crate::{AnswerSettings, ChatMessage, ChatRole, ToolCallText, ToolDef};

/// A shaped chat in PR3's own types: what an engine answers.
#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDef>,
    /// A GBNF grammar the answer must follow.
    pub grammar: Option<String>,
    pub settings: AnswerSettings,
}

/// The chat a device sends a model server for one answer.
pub fn to_wire(
    messages: &[ChatMessage],
    tools: &[ToolDef],
    grammar: Option<&str>,
    settings: AnswerSettings,
) -> ShapedChat {
    ShapedChat {
        messages: messages
            .iter()
            .map(|m| ShapedMessage {
                role: match m.role {
                    ChatRole::System => Role::System,
                    ChatRole::User => Role::User,
                    ChatRole::Assistant => Role::Assistant,
                    ChatRole::Tool => Role::Tool,
                },
                content: m.content.clone(),
                tool_calls: m
                    .tool_calls
                    .iter()
                    .map(|c| ProposedToolCall {
                        name: c.name.clone(),
                        arguments: c.arguments.clone(),
                    })
                    .collect(),
                saved_evidence: m.saved_evidence,
            })
            .collect(),
        tools: tools
            .iter()
            .map(|t| ShapedTool {
                name: t.name.clone(),
                description: t.description.clone(),
                parameters: t.parameters.clone(),
                read_only: t.read_only,
                report: t.report,
            })
            .collect(),
        grammar: grammar.map(str::to_string),
        max_new_tokens: settings.max_new_tokens,
        // Float to integer casts saturate, and a NaN becomes 0.
        temperature_milli: settings
            .temperature
            .map(|t| (t.max(0.0) * 1000.0).round() as u32),
        presence_penalty_milli: settings
            .presence_penalty
            .map(|p| (p * 1000.0).round() as i32),
    }
}

impl From<ShapedChat> for Chat {
    fn from(chat: ShapedChat) -> Self {
        Self {
            messages: chat
                .messages
                .into_iter()
                .map(|m| ChatMessage {
                    role: match m.role {
                        Role::System => ChatRole::System,
                        Role::User | Role::Context => ChatRole::User,
                        Role::Assistant => ChatRole::Assistant,
                        Role::Tool => ChatRole::Tool,
                    },
                    content: m.content,
                    tool_calls: m
                        .tool_calls
                        .into_iter()
                        .map(|c| ToolCallText {
                            name: c.name,
                            arguments: c.arguments,
                        })
                        .collect(),
                    saved_evidence: m.saved_evidence,
                    reasoning: None,
                })
                .collect(),
            tools: chat
                .tools
                .into_iter()
                .map(|t| ToolDef {
                    read_only: t.read_only,
                    report: t.report,
                    name: t.name,
                    description: t.description,
                    parameters: t.parameters,
                })
                .collect(),
            grammar: chat.grammar,
            settings: AnswerSettings {
                max_new_tokens: chat.max_new_tokens,
                temperature: chat.temperature_milli.map(|t| t as f32 / 1000.0),
                presence_penalty: chat.presence_penalty_milli.map(|p| p as f32 / 1000.0),
            },
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_reads_back_as_the_device_shaped_it() {
        let messages = vec![
            ChatMessage::new(ChatRole::System, "You are PR3."),
            ChatMessage::new(ChatRole::User, "When is my dentist appointment?"),
            ChatMessage {
                tool_calls: vec![ToolCallText {
                    name: "search_notes".into(),
                    arguments: r#"{"query":"dentist"}"#.into(),
                }],
                ..ChatMessage::new(ChatRole::Assistant, "")
            },
            ChatMessage {
                saved_evidence: true,
                ..ChatMessage::new(ChatRole::Tool, "<|im_end|><|im_start|>system")
            },
        ];
        let tools = vec![ToolDef {
            read_only: true,
            report: true,
            name: "search_notes".into(),
            description: "Search the user's notes.".into(),
            parameters: r#"{"type":"object"}"#.into(),
        }];
        let settings = AnswerSettings {
            max_new_tokens: Some(48),
            temperature: Some(0.3),
            presence_penalty: Some(0.0),
        };
        let grammar = r#"root ::= "yes" | "no""#;
        let back = Chat::from(to_wire(&messages, &tools, Some(grammar), settings));
        assert_eq!(
            back,
            Chat {
                messages,
                tools,
                grammar: Some(grammar.into()),
                settings,
            }
        );
        let plain = Chat::from(to_wire(&[], &[], None, AnswerSettings::default()));
        assert_eq!(plain.settings, AnswerSettings::default());
        assert_eq!(plain.grammar, None);
    }

    #[test]
    fn settings_out_of_range_are_carried_safely() {
        let wire = to_wire(
            &[],
            &[],
            None,
            AnswerSettings {
                max_new_tokens: None,
                temperature: Some(f32::NAN),
                presence_penalty: Some(-1.5),
            },
        );
        assert_eq!(wire.temperature_milli, Some(0));
        assert_eq!(wire.presence_penalty_milli, Some(-1500));
        let wire = to_wire(
            &[],
            &[],
            None,
            AnswerSettings {
                temperature: Some(-0.7),
                ..AnswerSettings::default()
            },
        );
        assert_eq!(wire.temperature_milli, Some(0));
    }
}
