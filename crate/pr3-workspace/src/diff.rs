//! What changed between two versions of a text, line by line, for the user to review.

use serde::Serialize;

/// Unchanged lines shown around a change.
const AROUND: usize = 3;
/// Largest table of the line comparison. A bigger stretch counts as wholly replaced.
const MAX_TABLE: usize = 4_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    Same,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub mark: Mark,
    pub text: String,
}

/// A stretch of changes with the lines around it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hunk {
    /// Its first line in the old and in the new text, from 1.
    pub old: usize,
    pub new: usize,
    pub lines: Vec<Line>,
}

/// Every line of both texts, in order, with what happened to it.
fn marks<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<(Mark, &'a str)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (
        old.get(start..).unwrap_or_default(),
        new.get(start..).unwrap_or_default(),
    );
    let end = old_rest
        .iter()
        .rev()
        .zip(new_rest.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let a = old_rest.get(..old_rest.len() - end).unwrap_or_default();
    let b = new_rest.get(..new_rest.len() - end).unwrap_or_default();
    let same = |lines: &[&'a str]| lines.iter().map(|l| (Mark::Same, *l)).collect::<Vec<_>>();
    let mut out = same(old.get(..start).unwrap_or_default());
    if a.len().saturating_mul(b.len()) > MAX_TABLE {
        out.extend(a.iter().map(|l| (Mark::Removed, *l)));
        out.extend(b.iter().map(|l| (Mark::Added, *l)));
    } else {
        // Length of the longest common subsequence of a[i..] and b[j..].
        let width = b.len() + 1;
        let mut longest = vec![0u32; (a.len() + 1) * width];
        let at = |table: &[u32], i: usize, j: usize| table.get(i * width + j).copied().unwrap_or(0);
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                let best = if a.get(i) == b.get(j) {
                    at(&longest, i + 1, j + 1) + 1
                } else {
                    at(&longest, i + 1, j).max(at(&longest, i, j + 1))
                };
                if let Some(cell) = longest.get_mut(i * width + j) {
                    *cell = best;
                }
            }
        }
        let (mut i, mut j) = (0, 0);
        loop {
            match (a.get(i), b.get(j)) {
                (Some(x), Some(y)) if x == y => {
                    out.push((Mark::Same, *x));
                    i += 1;
                    j += 1;
                }
                (Some(x), y) if y.is_none() || at(&longest, i + 1, j) >= at(&longest, i, j + 1) => {
                    out.push((Mark::Removed, *x));
                    i += 1;
                }
                (_, Some(y)) => {
                    out.push((Mark::Added, *y));
                    j += 1;
                }
                (_, None) => break,
            }
        }
    }
    out.extend(same(
        old_rest.get(old_rest.len() - end..).unwrap_or_default(),
    ));
    out
}

/// The changes from `old` to `new`, and how many lines were added and removed.
pub fn hunks(old: &str, new: &str) -> (Vec<Hunk>, usize, usize) {
    let (a, b): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let marks = marks(&a, &b);
    let count = |m: Mark| marks.iter().filter(|(mark, _)| *mark == m).count();
    let changed: Vec<usize> = marks
        .iter()
        .enumerate()
        .filter(|(_, (mark, _))| *mark != Mark::Same)
        .map(|(i, _)| i)
        .collect();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for i in changed {
        let (from, to) = (i.saturating_sub(AROUND), (i + AROUND + 1).min(marks.len()));
        match spans.last_mut() {
            Some((_, last)) if from <= *last => *last = to,
            _ => spans.push((from, to)),
        }
    }
    let hunks = spans
        .into_iter()
        .map(|(from, to)| {
            let before = marks.get(..from).unwrap_or_default();
            let line = |skip: Mark| 1 + before.iter().filter(|(m, _)| *m != skip).count();
            Hunk {
                old: line(Mark::Added),
                new: line(Mark::Removed),
                lines: marks
                    .get(from..to)
                    .unwrap_or_default()
                    .iter()
                    .map(|(mark, text)| Line {
                        mark: *mark,
                        text: (*text).to_string(),
                    })
                    .collect(),
            }
        })
        .collect();
    (hunks, count(Mark::Added), count(Mark::Removed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applying the marks to the old text gives the new one, and the other way round.
    #[test]
    fn the_marks_hold_both_texts_whatever_they_are() {
        let mut seed = 7u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for _ in 0..400 {
            let mut text = || {
                let n = next(12);
                (0..n)
                    .map(|_| ["a", "b", "c", ""][next(4) as usize])
                    .collect::<Vec<_>>()
            };
            let (old, new) = (text(), text());
            let marks = marks(&old, &new);
            let side = |skip: Mark| {
                marks
                    .iter()
                    .filter(|(m, _)| *m != skip)
                    .map(|(_, t)| *t)
                    .collect::<Vec<_>>()
            };
            assert_eq!(side(Mark::Added), old);
            assert_eq!(side(Mark::Removed), new);
            let (_, added, removed) = hunks(&old.join("\n"), &new.join("\n"));
            assert!(added <= new.len() && removed <= old.len());
        }
    }

    #[test]
    fn a_hunk_shows_the_change_with_three_lines_around_it() {
        let old: Vec<String> = (1..=20).map(|n| n.to_string()).collect();
        let mut new = old.clone();
        new[9] = "ten".into();
        new.push("21".into());
        let (hunks, added, removed) = hunks(&old.join("\n"), &new.join("\n"));
        assert_eq!((hunks.len(), added, removed), (2, 2, 1));
        assert_eq!((hunks[0].old, hunks[0].new), (7, 7));
        let shown: Vec<_> = hunks[0]
            .lines
            .iter()
            .map(|l| (l.mark, l.text.as_str()))
            .collect();
        assert_eq!(shown[3], (Mark::Removed, "10"));
        assert_eq!(shown[4], (Mark::Added, "ten"));
        assert_eq!(shown.len(), 8);
        assert_eq!((hunks[1].old, hunks[1].lines.len()), (18, 4));
    }

    #[test]
    fn a_huge_change_is_shown_as_replaced_without_a_huge_table() {
        let old: String = (0..3_000).map(|n| format!("a{n}\n")).collect();
        let new: String = (0..3_000).map(|n| format!("b{n}\n")).collect();
        assert_eq!(hunks(&old, &new).1, 3_000);
    }
}
