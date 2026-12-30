//! Compares a path with a pattern.

#[derive(Debug)]
enum Piece {
    One(char),
    Any,
    Choice {
        not: bool,
        spans: Vec<(char, char)>,
    },
    Star,
    /// `**/`
    Folders,
    /// `**` at the end
    Rest,
}

#[derive(Debug)]
pub struct Pattern(Vec<Piece>);

impl Pattern {
    /// None if a `[` is never closed.
    pub fn read(text: &str) -> Option<Self> {
        let chars: Vec<char> = text.chars().collect();
        let mut pieces = Vec::new();
        let mut at = 0;
        while let Some(&c) = chars.get(at) {
            at += 1;
            match c {
                '*' => {
                    let starts = at == 1 || chars[at - 2] == '/';
                    let two = chars.get(at) == Some(&'*');
                    match chars.get(at + 1) {
                        Some('/') if starts && two => {
                            pieces.push(Piece::Folders);
                            at += 2;
                        }
                        None if starts && two && at > 1 => {
                            pieces.push(Piece::Rest);
                            at += 1;
                        }
                        _ => pieces.push(Piece::Star),
                    }
                }
                '?' => pieces.push(Piece::Any),
                '[' => pieces.push(choice(&chars, &mut at)?),
                '\\' => {
                    pieces.push(Piece::One(chars.get(at).copied().unwrap_or(c)));
                    at += 1;
                }
                c => pieces.push(Piece::One(c)),
            }
        }
        Some(Self(pieces))
    }

    /// Follows every way to fit at once: `ends[i]` says that the pieces so far fit the first
    /// `i` characters.
    pub fn fits(&self, text: &str) -> bool {
        let text: Vec<char> = text.chars().collect();
        let mut ends = vec![false; text.len() + 1];
        ends[0] = true;
        for piece in &self.0 {
            let mut next = vec![false; text.len() + 1];
            let mut before = false;
            for (i, end) in ends.iter().enumerate() {
                let last = i.checked_sub(1).map(|i| text[i]);
                let one = i > 0 && ends[i - 1];
                next[i] = match piece {
                    Piece::One(c) => one && last == Some(*c),
                    Piece::Any => one && last != Some('/'),
                    Piece::Choice { not, spans } => {
                        one && last.is_some_and(|c| {
                            c != '/' && spans.iter().any(|(a, b)| (*a..=*b).contains(&c)) != *not
                        })
                    }
                    Piece::Star => *end || (i > 0 && next[i - 1] && last != Some('/')),
                    Piece::Folders => *end || (before && last == Some('/')),
                    Piece::Rest => before,
                };
                before |= *end;
            }
            ends = next;
        }
        ends[text.len()]
    }
}

fn choice(chars: &[char], at: &mut usize) -> Option<Piece> {
    let not = chars.get(*at) == Some(&'!');
    if not {
        *at += 1;
    }
    let mut spans: Vec<(char, char)> = Vec::new();
    let first = *at;
    let one = |at: &mut usize| {
        if chars.get(*at) == Some(&'\\') {
            *at += 1;
        }
        let c = chars.get(*at).copied();
        *at += 1;
        c
    };
    loop {
        if *at > first && chars.get(*at) == Some(&']') {
            *at += 1;
            return Some(Piece::Choice { not, spans });
        }
        let from = one(at)?;
        let span = chars.get(*at) == Some(&'-') && chars.get(*at + 1).is_some_and(|c| *c != ']');
        let to = if span {
            *at += 1;
            one(at)?
        } else {
            from
        };
        spans.push((from, to));
    }
}
