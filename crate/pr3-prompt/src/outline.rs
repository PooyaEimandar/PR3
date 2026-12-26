//! Making room in a long turn: older tool results, and the longest arguments of older
//! calls, are cut to their ends in the prompt, oldest first. The conversation itself
//! keeps them whole. Every message stays in its place, so the model still sees what it
//! did and in which order.

use serde_json::Value;

use crate::{ChatMessage, ChatRole};

/// How much a cut leaves of a text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cut {
    /// Texts no longer than this stay as they are: cutting them would free next to nothing.
    short: usize,
    /// What stays of a longer one, at its start and at its end.
    head: usize,
    tail: usize,
}

/// Tried in this order: the second is for a turn of a hundred steps or more.
pub(crate) const CUTS: [Cut; 2] = [
    Cut {
        short: 1200,
        head: 400,
        tail: 200,
    },
    Cut {
        short: 240,
        head: 80,
        tail: 0,
    },
];
/// Text rarely has more bytes to a token than this, so counting freed bytes this way
/// promises no more room than there will be.
const BYTES_PER_TOKEN: usize = 4;

/// `window` with its oldest long texts cut until that frees about `goal` tokens, and
/// whether there was enough to cut. Never touches what the user wrote, saved evidence
/// (which has its own excerpts), or the latest message.
pub(crate) fn outline(window: &[ChatMessage], goal: usize, cut: Cut) -> (Vec<ChatMessage>, bool) {
    let mut shorter = window.to_vec();
    let latest = window
        .iter()
        .rposition(|m| m.role != ChatRole::System)
        .unwrap_or_default();
    let mut freed = 0;
    for message in shorter.iter_mut().take(latest) {
        if freed / BYTES_PER_TOKEN >= goal {
            return (shorter, true);
        }
        if message.role == ChatRole::Tool && !message.saved_evidence {
            freed += cut.apply(&mut message.content);
        }
        for call in &mut message.tool_calls {
            if call.arguments.len() <= cut.short {
                continue;
            }
            // Cut inside the strings, so the arguments stay the JSON object they are.
            let Ok(Value::Object(mut arguments)) = serde_json::from_str(&call.arguments) else {
                continue;
            };
            for value in arguments.values_mut() {
                if let Value::String(text) = value {
                    cut.apply(text);
                }
            }
            let written = Value::Object(arguments).to_string();
            freed += call.arguments.len().saturating_sub(written.len());
            call.arguments = written;
        }
    }
    (shorter, freed / BYTES_PER_TOKEN >= goal)
}

impl Cut {
    /// Cuts the middle out of a long text and says so in its place; returns the bytes
    /// freed.
    fn apply(self, text: &mut String) -> usize {
        if text.len() <= self.short {
            return 0;
        }
        let before = text.len();
        // Between characters, a little inside what may stay.
        let (mut from, mut to) = (self.head, before - self.tail);
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        while !text.is_char_boundary(to) {
            to += 1;
        }
        text.replace_range(
            from..to,
            &format!(
                "\n[{} bytes left out here to make room; read them again if they are needed]\n",
                to - from
            ),
        );
        before.saturating_sub(text.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToolCallText;

    fn call(arguments: String) -> ChatMessage {
        ChatMessage {
            tool_calls: vec![ToolCallText {
                name: "write_file".into(),
                arguments,
            }],
            ..ChatMessage::new(ChatRole::Assistant, "")
        }
    }

    #[test]
    fn the_oldest_results_go_first_and_only_as_many_as_needed() {
        let long = |c: char| format!("first {}last", c.to_string().repeat(8000));
        let window = [
            ChatMessage::new(ChatRole::System, long('s')),
            ChatMessage::new(ChatRole::User, long('u')),
            call("{}".into()),
            ChatMessage::new(ChatRole::Tool, long('a')),
            ChatMessage::new(ChatRole::Tool, long('b')),
            ChatMessage::new(ChatRole::Tool, long('c')),
            ChatMessage::new(ChatRole::System, "Execution budget"),
        ];
        let (shorter, enough) = outline(&window, 1500, CUTS[0]);
        assert!(enough);
        assert_eq!(shorter.len(), window.len());
        for untouched in [0, 1, 2, 4, 5, 6] {
            assert_eq!(shorter[untouched], window[untouched], "{untouched}");
        }
        let cut = &shorter[3].content;
        assert!(
            cut.starts_with("first a") && cut.ends_with("alast"),
            "{cut}"
        );
        assert!(cut.contains("bytes left out") && cut.len() < 800, "{cut}");

        // Never the latest result, however much is asked for.
        let (shorter, enough) = outline(&window, 1_000_000, CUTS[0]);
        assert!(!enough);
        assert!(shorter[4].content.len() < 800);
        assert_eq!(shorter[5], window[5]);
        let (shortest, _) = outline(&window, 1_000_000, CUTS[1]);
        assert!(shortest[4].content.len() < 240);
        assert_eq!(shortest[5], window[5]);
    }

    #[test]
    fn long_arguments_stay_a_json_object_and_text_is_cut_between_characters() {
        let text = "é".repeat(4000);
        let arguments = serde_json::json!({"path": "a.py", "content": text}).to_string();
        let mut evidence = ChatMessage::new(ChatRole::Tool, "e".repeat(5000));
        evidence.saved_evidence = true;
        let window = [
            call(arguments),
            evidence.clone(),
            call(format!("not JSON {}", "x".repeat(3000))),
            ChatMessage::new(ChatRole::Tool, "ok"),
        ];
        let (shorter, _) = outline(&window, 1_000_000, CUTS[0]);
        let args: Value = serde_json::from_str(&shorter[0].tool_calls[0].arguments).unwrap();
        assert_eq!(args["path"], "a.py");
        let content = args["content"].as_str().unwrap();
        assert!(content.starts_with('é') && content.ends_with('é') && content.len() < 800);
        assert_eq!(shorter[1], evidence, "saved evidence has its own excerpts");
        assert_eq!(shorter[2], window[2]);
    }
}
