//! PR3's prompts, apart from any engine: how a conversation and its tools are written
//! in each Qwen family's chat format, with a host-owned boundary around tool data, and
//! how the model's output is read back into an answer and tool calls. PR3 renders its
//! prompts itself rather than leaving it to a runtime's template, so a model answers the
//! same way, under the same defences, on llama.cpp in the app and on a model server
//! behind `pr3-node` (docs Sec. 4.3).
//!
//! Only template delimiters are control text ([`Piece::control`]); an engine
//! must tokenize every other piece as plain text, so words that spell a marker can never
//! open a turn.

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

mod answer;
mod evidence;
mod fit;
mod outline;
mod output;
mod prompt;
mod report_grammar;
mod text;
mod tool;
mod wire;

use std::sync::Arc;

pub use crate::answer::{Once, answer};
pub use crate::evidence::saved_evidence_view;
#[doc(hidden)]
pub use crate::evidence::{citation_view, extends_coverage, saved_evidence_with_budgets};
pub use crate::fit::{Budget, Fitted, fit};
pub use crate::output::Output;
pub use crate::prompt::{
    CONCLUSION_REPORT_SCHEMA_KEY, COVERAGE_REPORT_SCHEMA_KEY, Piece, PromptFormat,
    QUOTATION_REPORT_SCHEMA_KEY, REQUIRED_READ_SCHEMA_KEY, Rendered, TAGS, TURN_MARKERS, render,
};
pub use crate::report_grammar::build as report_grammar;
pub use crate::text::{BlockExtractor, ThinkFilter, Utf8Stream};
pub use crate::tool::{CALL_CLOSE, CALL_OPEN, ToolCallText, ToolDef};
pub use crate::wire::{Chat, to_wire};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    System,
    User,
    Assistant,
    /// A tool result, written into the prompt as a `<tool_response>` block.
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
    /// The calls an assistant turn made; the engine writes them in the model's format.
    pub tool_calls: Vec<ToolCallText>,
    /// Host-owned, transient saved-source view. Only this Tool message may have
    /// its evidence excerpted to fit the input budget; it never gains authority.
    pub saved_evidence: bool,
    /// What the model thought before this step. Only the engine that wrote it fills this
    /// in, for the message being worked on; nothing outside the engine sees it.
    pub reasoning: Option<Arc<Reasoning>>,
}

/// A model's reasoning before one step, exactly as it was written, with the tag that
/// ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reasoning {
    pub text: String,
    /// The same as the engine's tokens. Tokenizing the text again could split it
    /// differently, and the engine would then have to read all of it once more.
    pub tokens: Vec<i32>,
}

impl ChatMessage {
    pub fn new(role: ChatRole, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            saved_evidence: false,
            reasoning: None,
        }
    }
}

/// Private saved evidence selected for one diagnostic inference pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptEvidence {
    pub prompt_tokens: u32,
    pub answer_reservation: u32,
    /// The selected saved-source views AFTER fitting, in prompt order. Private
    /// text: returned only when explicitly enabled by a diagnostic caller.
    pub source_views: Vec<String>,
}

/// One model turn: the visible answer plus any tool calls it made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatOutput {
    /// A final answer, or unverified planning context when `tool_calls` is nonempty.
    /// Tool-call context must not be displayed as a completed answer.
    pub text: String,
    /// As written by the model; the caller validates them.
    pub tool_calls: Vec<ToolCallText>,
    pub prompt_tokens: u32,
    /// Prompt tokens an earlier call had already processed, so this one skipped them.
    pub reused_tokens: u32,
    pub completion_tokens: u32,
    /// The answer reached its length limit before the model ended it.
    pub truncated: bool,
    /// Actual generations, including the separate answer pass after tool use.
    pub inference_passes: u32,
    /// First-pass cache accounting, separate from the aggregate cost above. For a
    /// two-pass answer this is the planning pass, which still benefits from read-ahead.
    pub first_pass_prompt_tokens: u32,
    pub first_pass_reused_tokens: u32,
    /// Opt-in evidence diagnostics, one entry per actual inference pass.
    pub prompt_evidence: Vec<PromptEvidence>,
}

/// What one answer may change from the engine's settings: for a long, exact output such
/// as a program, where a chat answer's length and sampling do not fit.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AnswerSettings {
    /// Longest answer, in tokens, instead of the engine's. The context window still
    /// bounds it.
    pub max_new_tokens: Option<u32>,
    /// Instead of the engine's temperature.
    pub temperature: Option<f32>,
    /// Instead of the engine's presence penalty. Code repeats tokens by nature,
    /// so a program wants 0.
    pub presence_penalty: Option<f32>,
}

#[derive(Debug)]
pub enum EngineError {
    Backend(String),
    Load(String),
    Template(String),
    /// The conversation does not fit the context window even with only the last message.
    ContextFull {
        prompt_tokens: usize,
        n_ctx: u32,
    },
    Decode(String),
    /// Not enough free memory for deep work's larger window.
    NoRoom {
        n_ctx: u32,
    },
    /// The engine was stopped, for example because the app is quitting.
    Stopped,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Backend(e) => write!(f, "llama.cpp backend: {e}"),
            Self::Load(e) => write!(f, "could not load model: {e}"),
            Self::Template(e) => write!(f, "chat template: {e}"),
            Self::ContextFull {
                prompt_tokens,
                n_ctx,
            } => write!(
                f,
                "message too long for the model ({prompt_tokens} tokens; context is {n_ctx})"
            ),
            Self::Decode(e) => write!(f, "model failed while generating: {e}"),
            Self::NoRoom { n_ctx } => write!(
                f,
                "not enough free memory for deep work ({n_ctx} tokens of context); close \
                 other apps, or turn Deep work off"
            ),
            Self::Stopped => write!(f, "the model was stopped"),
        }
    }
}

impl std::error::Error for EngineError {}
