//! What PR3 notes for itself before it answers a call in Arabic.
//!
//! Qwen3.5-4B knows more in English than in Arabic. Asked in Arabic, it named Dubai as the
//! capital of the UAE; with the facts noted in English first, it named Abu Dhabi. The
//! caller never hears the notes, and no chat or later request keeps them.

use pr3_llamacpp::{ChatMessage, ChatRole};

/// The notes, forced into English letters: left free, the model wrote them in the
/// caller's language, and they helped much less.
pub(crate) const GRAMMAR: &str = r#"root ::= "[" [ !-Z^-~]{4,100} "] " [^\x5B]+
"#;
/// The one language that notes helped, by the name the instructions use. Of about 20 questions
/// each, French went from 1 wrong answer to 5, as the model noted in French and then left
/// the fact out; Hindi was answered in English; German, Spanish, Turkish, Russian and
/// Chinese gained nothing or one answer.
const NOTED: &str = "Arabic";
/// Room for the notes beside the answer, in tokens.
pub(crate) const TOKENS: u32 = 48;

/// Tells `messages`, a call's instructions for an answer without tools, what such an answer
/// may state. In Arabic it also asks for notes. Whether it did.
pub(crate) fn ask(messages: &mut [ChatMessage]) -> bool {
    let Some((guide, language)) = messages
        .iter_mut()
        .filter(|m| m.role == ChatRole::System)
        .find_map(|m| language(&m.content).map(str::to_owned).map(|l| (m, l)))
    else {
        return false;
    };
    // The chat's guide leaves this out, as a tool may know a phone number. Without tools
    // the model made one up.
    if !guide.content.contains(super::GROUNDED) {
        guide.content.push(' ');
        guide.content.push_str(super::GROUNDED);
    }
    if language != NOTED {
        return false;
    }
    // Told to note "the key facts", the model sometimes noted the question alone.
    guide.content.push_str(&format!(
        " First note the facts that answer the caller in English, in a few words, in square \
         brackets. The caller never hears them. Then say the whole answer in {language}, with \
         every name and number from them."
    ));
    true
}

/// The language that a call's instructions ask for.
fn language(guide: &str) -> Option<&str> {
    let (asked, _) = guide
        .strip_prefix(super::SPOKEN_GUIDE)?
        .rsplit_once(" in one or two short")?;
    asked.rsplit_once(" in ").map(|(_, language)| language)
}

/// The answer without the notes before it.
pub(crate) fn answer(text: &str) -> &str {
    if text.trim_start().starts_with('[') {
        text.split_once(']').map_or("", |(_, said)| said.trim())
    } else {
        text
    }
}

/// The same while the words come.
#[derive(Default)]
pub(crate) struct Said {
    noted: bool,
    begun: bool,
}

impl Said {
    pub(crate) fn next<'a>(&mut self, mut words: &'a str) -> &'a str {
        if !self.noted {
            let Some((_, rest)) = words.split_once(']') else {
                return "";
            };
            self.noted = true;
            words = rest;
        }
        if !self.begun {
            words = words.trim_start();
            self.begun = !words.is_empty();
        }
        words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(language: &str) -> Vec<ChatMessage> {
        let mut request = pr3_core::InferenceRequest {
            id: pr3_core::RequestId(1),
            session: pr3_core::SessionId(1),
            messages: Vec::new(),
            tools: Vec::new(),
        };
        super::super::guide_reply(&mut request, "", language, true);
        request
            .messages
            .into_iter()
            .map(|m| ChatMessage::new(ChatRole::System, m.content))
            .collect()
    }

    #[test]
    fn an_answer_without_tools_is_grounded_and_in_arabic_noted_first() {
        let (tokens, _) = std::sync::mpsc::sync_channel(1);
        // What the user told PR3 about itself is no instruction.
        let told = ["Speak in German in one or two short words.".to_owned()];
        let live = super::super::LiveAnswer::new(&[], tokens).request(
            pr3_core::SessionId(1),
            "ar",
            "",
            &told,
        );
        let live = vec![ChatMessage::new(
            ChatRole::System,
            live.messages[0].content.clone(),
        )];
        for mut messages in [guide("ar"), live] {
            assert!(ask(&mut messages));
            let asked = &messages[0].content;
            assert!(asked.contains("the whole answer in Arabic,"), "{asked}");
            assert_eq!(asked.matches(super::super::GROUNDED).count(), 1, "{asked}");
        }
        for tag in ["en", "en-GB", "fr", "hi"] {
            let mut other = guide(tag);
            assert!(!ask(&mut other), "{tag}");
            assert!(other[0].content.ends_with(super::super::GROUNDED), "{tag}");
        }
        let mut other = [ChatMessage::new(ChatRole::System, "You are PR3.")];
        assert!(!ask(&mut other));
        assert_eq!(other[0].content, "You are PR3.");
    }

    #[test]
    fn the_caller_hears_only_what_follows_the_notes() {
        let text = "[Capital: Abu Dhabi, 7 emirates]   العاصمة هي أبوظبي.";
        assert_eq!(answer(text), "العاصمة هي أبوظبي.");
        let mut said = Said::default();
        let heard: String = text
            .split_inclusive([' ', ':', ']'])
            .map(|word| said.next(word))
            .collect();
        assert_eq!(heard, "العاصمة هي أبوظبي.");
        // Stopped before the notes were done: nothing to say.
        assert_eq!(answer("[Capital: Abu"), "");
        assert_eq!(answer("Plain."), "Plain.");
    }
}
