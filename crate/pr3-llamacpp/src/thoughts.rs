//! What the model thought before each step of the message it is working on, so the next
//! step goes on from there instead of thinking it all again. It stays in the engine's
//! memory until deep work ends: the caller never gets it, and nothing saves it. Pure
//! bookkeeping, tested without a model.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use crate::{ChatMessage, ChatRole, ToolCallText};
use pr3_prompt::Reasoning;

/// Steps kept, more than a message can take.
const MOST: usize = 64;

struct Thought {
    /// The conversation it was written after.
    after: u64,
    /// The tools the step then called.
    calls: Vec<String>,
    reasoning: Arc<Reasoning>,
}

#[derive(Default)]
pub(crate) struct Thoughts(VecDeque<Thought>);

impl Thoughts {
    /// Keeps `reasoning`, which led from `messages` to `calls`, in place of an earlier try
    /// at the same step.
    pub fn keep(&mut self, messages: &[ChatMessage], calls: &[ToolCallText], reasoning: Reasoning) {
        let mut conversation = DefaultHasher::new();
        for message in messages {
            add(message, &mut conversation);
        }
        let after = conversation.finish();
        self.0.retain(|t| t.after != after);
        if self.0.len() >= MOST {
            self.0.pop_front();
        }
        self.0.push_back(Thought {
            after,
            calls: calls.iter().map(|c| c.name.clone()).collect(),
            reasoning: Arc::new(reasoning),
        });
    }

    /// Gives the steps since the last question their reasoning back. A step gets it only
    /// if the whole conversation before it is the one it was written after, so no chat can
    /// get another's.
    pub fn recall(&self, messages: &mut [ChatMessage]) {
        let question = messages.iter().rposition(|m| m.role == ChatRole::User);
        let mut conversation = DefaultHasher::new();
        for (i, message) in messages.iter_mut().enumerate() {
            if message.role == ChatRole::Assistant && question.is_some_and(|q| i > q) {
                let after = conversation.finish();
                // The host may have shortened a call it refused, so only the names count.
                message.reasoning = self
                    .0
                    .iter()
                    .find(|t| t.after == after)
                    .filter(|t| {
                        t.calls
                            .iter()
                            .eq(message.tool_calls.iter().map(|c| &c.name))
                    })
                    .map(|t| Arc::clone(&t.reasoning));
            }
            add(message, &mut conversation);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// Adds what a message says. The host's own status messages come and go between steps.
fn add(message: &ChatMessage, conversation: &mut DefaultHasher) {
    if message.role == ChatRole::System {
        return;
    }
    std::mem::discriminant(&message.role).hash(conversation);
    message.content.hash(conversation);
    for call in &message.tool_calls {
        call.name.hash(conversation);
        call.arguments.hash(conversation);
    }
    message.tool_calls.len().hash(conversation);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChatRole::{Assistant as A, System as S, Tool as T, User as U};

    fn call(name: &str) -> ChatMessage {
        ChatMessage {
            tool_calls: vec![ToolCallText {
                name: name.into(),
                arguments: "{}".into(),
            }],
            ..ChatMessage::new(A, "")
        }
    }

    fn thought(text: &str) -> Reasoning {
        Reasoning {
            text: format!("{text}</think>"),
            tokens: vec![1, 2],
        }
    }

    fn texts(messages: &[ChatMessage]) -> Vec<Option<&str>> {
        messages
            .iter()
            .map(|m| m.reasoning.as_ref().map(|r| r.text.as_str()))
            .collect()
    }

    #[test]
    fn each_step_gets_back_what_was_thought_before_it() {
        let mut thoughts = Thoughts::default();
        let mut messages = vec![
            ChatMessage::new(S, "Rules."),
            ChatMessage::new(U, "Fix it."),
        ];
        for (tool, text) in [("list", "look first"), ("list", "look again")] {
            let step = call(tool);
            thoughts.keep(&messages, &step.tool_calls, thought(text));
            messages.push(step);
            messages.push(ChatMessage::new(T, "a.rs"));
        }
        // A status that is there for one step only changes nothing.
        messages.insert(4, ChatMessage::new(S, "Two calls left."));
        thoughts.recall(&mut messages);
        assert_eq!(
            texts(&messages),
            [
                None,
                None,
                Some("look first</think>"),
                None,
                None,
                Some("look again</think>"),
                None
            ]
        );

        // The next question starts afresh, as does everything once deep work ends.
        messages.push(ChatMessage::new(A, "Done."));
        messages.push(ChatMessage::new(U, "Thanks."));
        thoughts.recall(&mut messages);
        assert!(texts(&messages[8..]).iter().all(Option::is_none));
        thoughts.clear();
        let mut messages = messages[..7].to_vec();
        thoughts.recall(&mut messages);
        assert!(texts(&messages).iter().all(Option::is_none));
    }

    #[test]
    fn another_conversation_never_gets_it() {
        let mut thoughts = Thoughts::default();
        let mine = [ChatMessage::new(U, "Fix it."), call("list")];
        thoughts.keep(&mine[..1], &mine[1].tool_calls, thought("mine"));
        for other in [
            vec![ChatMessage::new(U, "Fix this."), call("list")],
            vec![
                ChatMessage::new(U, "Hello"),
                ChatMessage::new(A, "Hi."),
                ChatMessage::new(U, "Fix it."),
                call("list"),
            ],
            vec![ChatMessage::new(U, "Fix it."), call("read")],
        ] {
            let mut other = other;
            thoughts.recall(&mut other);
            assert!(texts(&other).iter().all(Option::is_none), "{other:?}");
        }
        let mut again = mine.to_vec();
        thoughts.recall(&mut again);
        assert!(again[1].reasoning.is_some());
    }

    #[test]
    fn a_step_tried_again_keeps_its_last_try_and_the_oldest_go_first() {
        let mut thoughts = Thoughts::default();
        let mut messages = vec![ChatMessage::new(U, "Fix it.")];
        for text in ["first", "second"] {
            thoughts.keep(&messages, &call("list").tool_calls, thought(text));
        }
        messages.push(call("list"));
        thoughts.recall(&mut messages);
        assert_eq!(texts(&messages), [None, Some("second</think>")]);
        for n in 0..MOST {
            let question = [ChatMessage::new(U, n.to_string())];
            thoughts.keep(&question, &call("list").tool_calls, thought("later"));
        }
        assert_eq!(thoughts.0.len(), MOST);
        thoughts.recall(&mut messages);
        assert_eq!(texts(&messages), [None, None]);
    }
}
