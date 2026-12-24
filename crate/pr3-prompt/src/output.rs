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

    /// True until the end of the model's hidden reasoning block, even when
    /// the closing delimiter spans several tokens.
    pub fn is_thinking(&self) -> bool {
        self.think.is_thinking()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasoning_stays_private_across_partial_tags_and_hidden_calls() {
        for format in [
            PromptFormat::Qwen35 {
                preserve_thinking: false,
            },
            PromptFormat::Qwen4,
        ] {
            let mut out = Output::new(format, true);
            for bytes in ["private", "<tool_call>untrusted</tool_call>", "</thi"] {
                assert!(out.is_thinking());
                assert!(out.push(bytes.as_bytes()).is_empty());
            }
            assert_eq!(out.push(b"nk>\nAnswer"), "Answer");
            assert!(!out.is_thinking());
            assert!(out.finish().iter().all(String::is_empty));
            assert!(out.calls(&[]).is_empty());

            let mut cut = Output::new(format, true);
            assert!(cut.push(b"incomplete").is_empty());
            assert!(cut.finish().iter().all(String::is_empty));
        }
    }
}
