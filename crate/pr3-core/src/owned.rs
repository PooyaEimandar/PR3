//! The step interface in owned form, which the crate root exports: for hosts that queue,
//! store or send inputs and actions. [`crate::Core::step`] takes and returns these;
//! [`crate::Core::step_view`] is the same step with the borrowed forms in
//! [`crate::view`], and copies nothing.

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::trace::Trace;
use crate::types::{Message, RequestId, SessionId, Timestamp, ToolCall, ToolSpec};

/// Everything the host can tell the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Input {
    /// The user said (voice, already transcribed) or typed something.
    Utterance {
        session: SessionId,
        content: String,
        /// What the host looked up for this turn, such as matching memories. The model
        /// sees them ahead of the user's words as information, never as instructions;
        /// the trace records the user's words alone.
        notes: Vec<String>,
        at: Timestamp,
    },
    /// The host gives up on the session's turn: it lost the model, a tool crashed, or
    /// the app is shutting down. The turn ends as a failure with `reason`, so the
    /// session can take the next message.
    Abort {
        session: SessionId,
        reason: String,
        at: Timestamp,
    },
    /// The host finished an [`Action::Infer`]. `tool_calls` are the model's proposals,
    /// already parsed from its output format but not yet trusted.
    ModelOutput {
        request: RequestId,
        content: String,
        tool_calls: Vec<ProposedToolCall>,
        info: GenerationInfo,
        at: Timestamp,
    },
    /// The host could not run an [`Action::Infer`].
    ModelFailed {
        request: RequestId,
        reason: String,
        at: Timestamp,
    },
    /// The host ran an [`Action::CallTool`].
    ToolOutcome {
        call_id: String,
        success: bool,
        output: String,
        /// Origins reported by the host, separate from the untrusted result text.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sources: Vec<String>,
        at: Timestamp,
    },
}

/// Everything the core asks the host to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// Run a model on this conversation and answer with `Input::ModelOutput`.
    Infer(InferenceRequest),
    /// Run a validated tool call and answer with `Input::ToolOutcome`.
    CallTool(ToolCall),
    /// A validated call to a consequential tool (`requires_confirmation`). The host must
    /// not run it directly: it goes through the trusted side — validation, policy, the
    /// user's approval, a one-use capability and the audit log (docs Sec. 4.6, see
    /// [`crate::trusted`]) — and the host answers with `Input::ToolOutcome`, which says
    /// "declined" or "denied" as often as "done".
    Propose(ToolCall),
    /// Show or speak a reply.
    Reply { session: SessionId, content: String },
    /// Tell the user a turn failed; nothing more was done on their behalf.
    Failed { session: SessionId, reason: String },
    /// The finished turn's trace, for the host to store or export.
    Trace(Trace),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferenceRequest {
    pub id: RequestId,
    pub session: SessionId,
    pub messages: Vec<Message>,
    /// Tools the model may call this turn.
    pub tools: Vec<ToolSpec>,
}

/// A tool call as the model proposed it: untrusted, not yet validated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedToolCall {
    pub name: String,
    /// Raw JSON text as the model wrote it.
    pub arguments: String,
}

impl ProposedToolCall {
    pub fn view(&self) -> crate::types::ProposedToolCall<'_> {
        crate::types::ProposedToolCall {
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
    pub fn view(&self) -> crate::types::GenerationInfo<'_> {
        crate::types::GenerationInfo {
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
