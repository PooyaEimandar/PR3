//! A model's output as it streams in: token bytes joined into UTF-8, a leading reasoning
//! block hidden, and `<tool_call>` blocks pulled out of the visible text to be parsed in
//! the model's own format. Only complete blocks become calls; the visible answer is never
//! parsed for them.

use crate::text::{BlockExtractor, ThinkFilter, Utf8Stream};
use crate::tool::{CALL_CLOSE, CALL_OPEN};
use crate::{PromptFormat, ToolCallText, ToolDef};

/// One answer's output, read piece by piece.
pub struct Output {
    format: PromptFormat,
    utf8: Utf8Stream,
    think: ThinkFilter,
    calls: BlockExtractor,
}

impl Output {
    /// For an answer in `format`, whose prompt opened the reasoning block if `thinking`
    /// and the format does that.
    pub fn new(format: PromptFormat, thinking: bool) -> Self {
        Self {
            format,
            utf8: Utf8Stream::default(),
            think: if format.opens_think(thinking) {
                ThinkFilter::inside_think()
            } else {
                ThinkFilter::default()
            },
            calls: BlockExtractor::new(CALL_OPEN, CALL_CLOSE),
        }
    }

    /// The visible text `bytes` add; empty while they are reasoning, a call or part of a
    /// character or tag.
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.calls.push(&self.think.push(&self.utf8.push(bytes)))
    }

    /// What is left once the output ends, in the order it shows: the bytes still held,
    /// then what the reasoning filter held, then what the call extractor held.
    pub fn finish(&mut self) -> [String; 3] {
        let flushed = self.think.push(&self.utf8.finish());
        let held = self.calls.push(&flushed);
        let tail = self.think.finish();
        let thought = self.calls.push(&tail);
        let call = self.calls.finish();
        [held, thought, call]
    }

    /// The calls the output made, parsed for `tools`: untrusted, for the caller to
    /// validate.
    pub fn calls(&self, tools: &[ToolDef]) -> Vec<ToolCallText> {
        self.calls
            .blocks()
            .iter()
            .map(|b| self.format.parse_call(b, tools))
            .collect()
    }
}
