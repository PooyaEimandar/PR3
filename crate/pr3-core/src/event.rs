//! The step interface: what the host tells the core and what the core asks of it. An
//! [`Input`] borrows the host's buffers for one call, so a long answer or tool result is
//! copied only into the history. An [`Action`] is the host's own: it is built whole when
//! the core decides on it, so it can wait in a queue or cross an await, and none can go
//! missing between the step and the host.

use alloc::string::String;
use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::types::{
    GenerationInfo, Message, ProposedToolCall, RequestId, Role, SessionId, Timestamp, ToolCall,
    ToolSpec,
};

/// Everything the host can tell the core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input<'a> {
    /// The user said (voice, already transcribed) or typed something.
    Utterance {
        session: SessionId,
        content: &'a str,
        /// What the host looked up for this turn, such as matching memories. The model
        /// sees them ahead of the user's words as information, never as instructions;
        /// the trace records the user's words alone.
        notes: &'a [&'a str],
        at: Timestamp,
    },
    /// The host gives up on the session's turn: it lost the model, a tool crashed, or
    /// the app is shutting down. The turn ends as a failure with `reason`, so the
    /// session can take the next message.
    Abort {
        session: SessionId,
        reason: &'a str,
        at: Timestamp,
    },
    /// The host finished an [`Action::Infer`]. `tool_calls` are the model's proposals,
    /// already parsed from its output format but not yet trusted.
    ModelOutput {
        request: RequestId,
        content: &'a str,
        tool_calls: &'a [ProposedToolCall<'a>],
        info: GenerationInfo<'a>,
        at: Timestamp,
    },
    /// The host could not run an [`Action::Infer`].
    ModelFailed {
        request: RequestId,
        reason: &'a str,
        at: Timestamp,
    },
    /// The host ran an [`Action::CallTool`].
    ToolOutcome {
        call_id: &'a str,
        success: bool,
        output: &'a str,
        /// Origins reported by the host, separate from the untrusted result text.
        sources: &'a [&'a str],
        at: Timestamp,
    },
}

/// Everything the core asks the host to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Show or speak a reply. The turn has ended, and
    /// [`finished_trace`](crate::Core::finished_trace) has its trace.
    Reply { session: SessionId, content: String },
    /// Tell the user a turn failed; nothing more was done on their behalf. The turn has
    /// ended, as with [`Self::Reply`].
    Failed { session: SessionId, reason: String },
}

impl Action {
    /// The session whose turn this action ends, so that its
    /// [`finished_trace`](crate::Core::finished_trace) is there.
    pub fn ends_turn_of(&self) -> Option<SessionId> {
        match self {
            Self::Reply { session, .. } | Self::Failed { session, .. } => Some(*session),
            Self::Infer(_) | Self::CallTool(_) | Self::Propose(_) => None,
        }
    }
}

/// The conversation the model reads, with retrieved context before the relevant
/// user message, the brief at the start and the round budget as a last system message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InferenceRequest {
    pub id: RequestId,
    pub session: SessionId,
    pub messages: Vec<Message>,
    /// Tools the model may call this turn.
    pub tools: Vec<ToolSpec>,
}

impl InferenceRequest {
    /// Start of the latest user turn, including its retrieved context if present.
    pub fn latest_turn_start(&self) -> Option<usize> {
        let mut history = self.messages.iter();
        history.rposition(|m| m.role == Role::User)?;
        Some(
            history
                .rposition(|m| m.role != Role::Context)
                .map_or(0, |i| i + 1),
        )
    }
}
