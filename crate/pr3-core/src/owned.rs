//! [`crate::view::Input`] in owned form, which the crate root exports: for hosts that
//! queue, store or send inputs, as the browser does. [`Input::with_view`] is the one place
//! that turns it into the borrowed form the core reads.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::types::{RequestId, SessionId, Timestamp};
use crate::view;

/// Everything the host can tell the core: [`crate::view::Input`], field for field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    Utterance {
        session: SessionId,
        content: String,
        notes: Vec<String>,
        at: Timestamp,
    },
    Abort {
        session: SessionId,
        reason: String,
        at: Timestamp,
    },
    ModelOutput {
        request: RequestId,
        content: String,
        tool_calls: Vec<ProposedToolCall>,
        info: GenerationInfo,
        at: Timestamp,
    },
    ModelFailed {
        request: RequestId,
        reason: String,
        at: Timestamp,
    },
    ToolOutcome {
        call_id: String,
        success: bool,
        output: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<String>,
        at: Timestamp,
    },
}

impl Input {
    /// Lends the input to `f` in borrowed form. A closure, since the lists of notes,
    /// sources and calls are borrowed one by one and live only for the call.
    pub(crate) fn with_view<R>(&self, f: impl FnOnce(view::Input<'_>) -> R) -> R {
        fn strs(texts: &[String]) -> Vec<&str> {
            texts.iter().map(String::as_str).collect()
        }
        match self {
            Self::Utterance {
                session,
                content,
                notes,
                at,
            } => f(view::Input::Utterance {
                session: *session,
                content,
                notes: &strs(notes),
                at: *at,
            }),
            Self::Abort {
                session,
                reason,
                at,
            } => f(view::Input::Abort {
                session: *session,
                reason,
                at: *at,
            }),
            Self::ModelOutput {
                request,
                content,
                tool_calls,
                info,
                at,
            } => f(view::Input::ModelOutput {
                request: *request,
                content,
                tool_calls: &tool_calls
                    .iter()
                    .map(ProposedToolCall::view)
                    .collect::<Vec<_>>(),
                info: info.view(),
                at: *at,
            }),
            Self::ModelFailed {
                request,
                reason,
                at,
            } => f(view::Input::ModelFailed {
                request: *request,
                reason,
                at: *at,
            }),
            Self::ToolOutcome {
                call_id,
                success,
                output,
                sources,
                at,
            } => f(view::Input::ToolOutcome {
                call_id,
                success: *success,
                output,
                sources: &strs(sources),
                at: *at,
            }),
        }
    }
}

/// A tool call as the model proposed it: untrusted, not yet validated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedToolCall {
    pub name: String,
    /// Raw JSON text as the model wrote it.
    pub arguments: String,
}

impl ProposedToolCall {
    pub fn view(&self) -> view::ProposedToolCall<'_> {
        view::ProposedToolCall {
            name: &self.name,
            arguments: &self.arguments,
        }
    }
}

/// What the backend reports about one generation; feeds the trace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerationInfo {
    pub model: String,
    pub engine: String,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    /// The answer reached its length limit before the model ended it. Missing from
    /// hosts and paired computers that do not report it yet.
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub truncated: bool,
}

impl GenerationInfo {
    pub fn view(&self) -> view::GenerationInfo<'_> {
        view::GenerationInfo {
            model: &self.model,
            engine: &self.engine,
            prompt_tokens: self.prompt_tokens,
            completion_tokens: self.completion_tokens,
            truncated: self.truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_tool_outcomes_without_sources_still_deserialize() {
        let input: Input = serde_json::from_str(
            r#"{"type":"tool_outcome","call_id":"call-1","success":true,"output":"hello","at":1}"#,
        )
        .unwrap();
        assert!(matches!(input, Input::ToolOutcome { sources, .. } if sources.is_empty()));
    }
}
