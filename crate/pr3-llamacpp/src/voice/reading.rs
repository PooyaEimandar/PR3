//! How sure the call model was of a word it heard: a word nearly as likely as the one it
//! wrote is kept, for the [`Writer`](super::Writer) to choose between the two readings.

/// A second reading can only come from the model that heard the audio. Keep a close
/// runner-up for one complete word, never a partial token, number or punctuation.
#[derive(Default)]
pub(super) struct Alternatives(Vec<(std::ops::Range<usize>, String, f32)>);

impl Alternatives {
    pub(super) fn consider(&mut self, offset: usize, piece: &[u8], second: &[u8], gap: f32) {
        // The first word often has no leading space. Elsewhere such a token
        // could be a suffix of the preceding word, so don't replace it.
        fn word(bytes: &[u8], first: bool) -> Option<&str> {
            let token = std::str::from_utf8(bytes).ok()?;
            let text = token.strip_prefix(' ').or(first.then_some(token))?;
            (text.chars().count() >= 3 && text.chars().all(char::is_alphabetic)).then_some(text)
        }
        if (0.0..=CLOSE_MARGIN).contains(&gap)
            && let (Some(a), Some(b)) = (word(piece, offset == 0), word(second, offset == 0))
            && a.to_lowercase() != b.to_lowercase()
        {
            let end = offset + piece.len();
            self.0.push((end - a.len()..end, b.into(), gap));
        }
    }

    pub(super) fn reading(self, said: &str) -> Option<String> {
        let (range, word, _) = self
            .0
            .into_iter()
            .filter(|(range, _, _)| {
                said.get(range.clone()).is_some()
                    && said[range.end..].chars().next().is_none_or(|c| {
                        c.is_whitespace()
                            || matches!(c, ',' | '.' | '?' | '!' | ':' | ';' | '،' | '؟')
                    })
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let mut other = said.to_owned();
        other.replace_range(range, &word);
        Some(other)
    }
}

/// Uncertainty is measured at the decoder, before any chat model sees the
/// text. A one-logit margin means the leading piece is at most e times as
/// likely as the alternative. This is a relative score, not a probability
/// that the word is correct.
pub(super) const CLOSE_MARGIN: f32 = 1.0;

pub(super) fn term(text: &str) -> &str {
    text.trim_end_matches(['.', ',', '?', '!', '،', '؟', '。', '！', '？'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_close_complete_recognizer_words_can_change() {
        let mut candidates = Alternatives::default();
        candidates.consider(0, b" send", b" tend", 0.2);
        candidates.consider(8, b" files", b" tiles", 0.6);
        candidates.consider(14, b" today", b" later", 2.0);
        assert_eq!(
            candidates.reading(" sending files today.").as_deref(),
            Some(" sending tiles today.")
        );
        let mut candidates = Alternatives::default();
        candidates.consider(0, b" nine", b" 9", 0.1);
        candidates.consider(5, b" Cats", b" cats", 0.1);
        assert!(candidates.reading(" nine Cats").is_none());
    }

    #[test]
    fn initial_words_need_no_space_but_suffixes_stay_literal() {
        let mut candidates = Alternatives::default();
        candidates.consider(0, "Écrire".as_bytes(), "Décrire".as_bytes(), 0.4);
        assert_eq!(
            candidates.reading("Écrire le plan?").as_deref(),
            Some("Décrire le plan?")
        );
        let mut candidates = Alternatives::default();
        candidates.consider(2, b"load", b"code", 0.1);
        assert_eq!(candidates.reading("Upload the file."), None);
        let mut candidates = Alternatives::default();
        candidates.consider(0, b"Draw", b"Drop", 0.1);
        assert_eq!(candidates.reading("Drawing a circle."), None);
    }
}
