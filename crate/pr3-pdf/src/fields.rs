//! Rank short, labelled rows independently of how often a term appears in
//! body paragraphs. Approximate matching is for retrieval only.
pub struct FieldQuery {
    terms: Vec<String>,
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
}

impl FieldQuery {
    pub fn new(query: &str) -> Self {
        let terms = words(query)
            .filter(|t| (4..=40).contains(&t.chars().count()))
            .take(16)
            .map(str::to_lowercase)
            .collect();
        Self { terms }
    }

    pub fn score(&self, line: &str) -> usize {
        if self.terms.is_empty() || line.len() > 512 {
            return 0;
        }
        let line = line.trim();
        // Older scans have no tab boundaries. A transition from a short
        // title-case label into a block of capitals can still identify a row.
        let (label, value) = if let Some(pair) = line.split_once(['\t', ':', '：']) {
            pair
        } else {
            let mut value = line;
            for word in line.split_whitespace().take(6) {
                if !word.starts_with(char::is_uppercase) || !word.contains(char::is_lowercase) {
                    break;
                }
                value = value[word.len()..].trim_start();
            }
            let label = &line[..line.len() - value.len()];
            if value.chars().filter(|c| c.is_uppercase()).take(3).count() < 3 {
                return 0;
            }
            (label, value)
        };
        if label.is_empty() || !value.chars().any(char::is_alphanumeric) || words(label).count() > 6
        {
            return 0;
        }
        words(label)
            .map(|word| {
                let word = word.to_lowercase();
                self.terms
                    .iter()
                    .map(|term| {
                        if term == &word {
                            2
                        } else if term.chars().count() >= 5
                            && term.chars().all(char::is_alphabetic)
                            && word.chars().all(char::is_alphabetic)
                            && term.chars().count().abs_diff(word.chars().count()) <= 1
                            && strsim::osa_distance(term, &word) == 1
                        {
                            1
                        } else {
                            0
                        }
                    })
                    .max()
                    .unwrap_or(0)
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_labels_without_promoting_mentions_or_changing_numbers() {
        let exact = FieldQuery::new("Which project?");
        let typo = FieldQuery::new("Which projcet?");
        for row in ["Project\tOrchid", "Project: Orchid", "Project Code ORCHID"] {
            assert!(exact.score(row) > typo.score(row));
            assert!(typo.score(row) > 0);
        }
        assert_eq!(exact.score("The project was approved yesterday."), 0);
        assert_eq!(exact.score("Notes\tSee project plan"), 0);
        assert_eq!(FieldQuery::new("50231").score("50232\tOrchid"), 0);
    }
}
