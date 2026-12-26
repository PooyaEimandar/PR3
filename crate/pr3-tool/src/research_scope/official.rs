//! Recognizes "use only official sources". The two words alone are not a request:
//! "What is the only official language of Brazil?" asks about the world, and a
//! wrong match blocks every website and document for the rest of the chat.

/// What the user can limit research to. "Documents" is left out: "needs only
/// official documents" is usually about paperwork.
const SOURCES: &[&str] = &[
    "source",
    "sources",
    "website",
    "websites",
    "site",
    "sites",
    "webpage",
    "webpages",
    "page",
    "pages",
    "documentation",
    "docs",
    "publications",
];
/// Words that may stand between "only" and "official": "only cite facts from the".
const LEADS: &[&str] = &[
    "use",
    "using",
    "cite",
    "citing",
    "quote",
    "search",
    "searching",
    "read",
    "reading",
    "check",
    "consult",
    "trust",
    "accept",
    "include",
    "rely",
    "relying",
    "look",
    "take",
    "information",
    "info",
    "data",
    "facts",
    "results",
    "evidence",
    "from",
    "on",
    "at",
    "with",
    "via",
    "the",
    "their",
    "its",
    "any",
    "primary",
    "and",
    "or",
];
/// "The only official site" describes the site. "s" is what is left of "Brazil's".
const DESCRIBES: &[&str] = &[
    "the", "a", "an", "s", "its", "their", "his", "her", "our", "your", "my", "this", "that",
];
/// These end the noun phrase, so a later source word belongs to something else.
const PREPOSITIONS: &[&str] = &[
    "of", "in", "with", "for", "on", "from", "to", "at", "by", "and", "or",
];

fn limits(word: &str) -> bool {
    matches!(word, "only" | "exclusively" | "solely")
}

/// `lower` is the lowercase message.
pub(super) fn sources_only(lower: &str) -> bool {
    lower
        .split(['.', '?', '!', ';', ':', ',', '\n', '(', ')'])
        .any(|clause| {
            let words: Vec<&str> = clause
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .collect();
            (0..words.len()).any(|at| words[at] == "official" && limited(&words, at))
        })
}

fn limited(words: &[&str], official: usize) -> bool {
    let Some((first, last)) = phrase(words, official) else {
        return false;
    };
    // "official-only sources"
    if words[first..last].iter().any(|word| limits(word)) {
        return true;
    }
    // "official sources only", but not "the official site only lists three".
    if words.get(last + 1).is_some_and(|word| limits(word))
        && words
            .get(last + 2)
            .is_none_or(|word| matches!(*word, "please" | "thanks" | "and" | "when"))
    {
        return true;
    }
    // "only use official sources", but not "the only official source".
    let before = words[..first]
        .iter()
        .rposition(|word| !LEADS.contains(word));
    before.is_some_and(|at| {
        limits(words[at])
            && !at
                .checked_sub(1)
                .is_some_and(|i| DESCRIBES.contains(&words[i]))
    })
}

/// The words from "official" to the source it describes, in either order:
/// "official government sources" or "sources that are official".
fn phrase(words: &[&str], official: usize) -> Option<(usize, usize)> {
    let after = words[official + 1..]
        .iter()
        .take(3)
        .take_while(|word| !PREPOSITIONS.contains(word))
        .position(|word| SOURCES.contains(word));
    if let Some(offset) = after {
        return Some((official, official + 1 + offset));
    }
    let noun = official.checked_sub(3)?;
    (SOURCES.contains(&words[noun])
        && matches!(words[noun + 1], "that" | "which")
        && matches!(words[noun + 2], "is" | "are"))
    .then_some((noun, official))
}

#[cfg(test)]
mod tests {
    use super::sources_only;

    #[test]
    fn a_request_to_limit_sources_is_recognized() {
        for text in [
            "Compare plans using only official sources",
            "Compare Nori prices using official sources only.",
            "Use official sources only",
            "Only use the official documentation",
            "Only cite information from official websites, and be brief",
            "Rely exclusively on official government sources",
            "I only trust official sites",
            "Official-only sources please",
            "Compare rates. Official sources only, please",
            "Use only websites that are official",
            "Use primary and official sources only",
        ] {
            assert!(sources_only(&text.to_lowercase()), "{text}");
        }
    }

    #[test]
    fn a_question_that_only_mentions_both_words_is_not() {
        for text in [
            "What is the only official language of Brazil?",
            "Which countries have only one official language?",
            "Is English the only official language, and what do other sites say?",
            "What is the only official website of the Louvre?",
            "What is Brazil's only official site for visas?",
            "Why does the official site only show prices in euros?",
            "I only speak English, what do the official pages say?",
            "Does the visa need only official documents?",
            "Which countries use only official languages in documentation?",
            "Is the official ball used exclusively in finals?",
            "Use official SQLite documentation",
            "Only the official",
            "official",
            "",
        ] {
            assert!(!sources_only(&text.to_lowercase()), "{text}");
        }
    }
}
