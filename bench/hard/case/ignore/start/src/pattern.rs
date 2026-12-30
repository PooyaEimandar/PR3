//! Compares a path with a pattern.

pub fn fits(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    from(&pattern, &text)
}

fn from(pattern: &[char], text: &[char]) -> bool {
    let Some(first) = pattern.first() else {
        return text.is_empty();
    };
    match first {
        '*' => (0..=text.len()).any(|n| from(&pattern[1..], &text[n..])),
        '?' => !text.is_empty() && from(&pattern[1..], &text[1..]),
        '[' => {
            let Some(end) = pattern.iter().position(|c| *c == ']') else {
                return false;
            };
            !text.is_empty()
                && pattern[1..end].contains(&text[0])
                && from(&pattern[end + 1..], &text[1..])
        }
        c => text.first() == Some(c) && from(&pattern[1..], &text[1..]),
    }
}
