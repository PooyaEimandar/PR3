//! User-facing status is derived from runtime results, never model assertions.
use super::Entry;

#[derive(Default)]
pub(super) struct Results {
    saved: usize,
    corrected: usize,
    known: usize,
    review: usize,
    proposed: usize,
    failed: usize,
    /// Of `saved` and `corrected`: what the user told PR3 in their own words, kept by
    /// the host from a `remember` call (its row carries the kept memory).
    told: usize,
    requested: bool,
    unknown: bool,
    /// What PR3 saw of the check of the ability that answered (docs RFC-004).
    checked: Option<String>,
}
impl Results {
    pub fn record(&mut self, entry: &Entry) {
        match entry {
            Entry::User { text } => {
                *self = Self::default();
                self.requested = memory_request(text);
            }
            Entry::Failed { reason } if super::unknown(reason) => self.unknown = true,
            Entry::Tool { output, .. } if super::unknown(output) => self.unknown = true,
            Entry::Tool {
                name,
                success,
                output,
                arguments,
                ..
            } => match (name.as_str(), success) {
                (crate::ability::RECORD, _) => self.checked = Some(output.clone()),
                ("remember", true) if let Some(kept) = told(arguments) => match kept {
                    Kept { pending: true, .. } => self.proposed += 1,
                    Kept { replaced, .. } => {
                        self.told += 1;
                        if replaced.is_some() {
                            self.corrected += 1
                        } else {
                            self.saved += 1
                        }
                    }
                },
                ("remember", true) if output.ends_with(", already confirmed by the user.") => {
                    self.known += 1
                }
                ("save_memory", true) => self.saved += 1,
                ("correct_memory", true) => self.corrected += 1,
                ("review_memory", true) => self.review += 1,
                ("remember", true) => self.proposed += 1,
                ("remember", false) if output == crate::memory::STILL_WAITING => {}
                ("save_memory" | "correct_memory" | "remember" | "review_memory", false) => {
                    self.failed += 1
                }
                _ => {}
            },
            _ => {}
        }
    }
    pub fn line(&self) -> String {
        let mut parts = Vec::new();
        for (n, suffix) in [
            (self.saved, "saved"),
            (self.corrected, "corrected"),
            (self.known, "already confirmed"),
            (self.proposed, "saved for review"),
        ] {
            if n > 0 {
                parts.push(format!(
                    "{n} memory note{} {suffix}",
                    if n == 1 { "" } else { "s" }
                ));
            }
        }
        if self.review > 0 {
            parts.push("Memory update needs your review; nothing changed".into());
        }
        if self.failed > 0 {
            parts.push(format!(
                "{} memory save{} failed",
                self.failed,
                if self.failed == 1 { "" } else { "s" }
            ));
        }
        if parts.is_empty() && self.requested {
            parts.push("No new memory saved".into());
        }
        parts.extend(self.checked.clone());
        if self.unknown {
            parts.push("Action outcome unknown; check its destination before retrying".into());
        }
        parts.join(" · ")
    }
    fn operations(&self) -> usize {
        self.saved + self.corrected + self.known + self.proposed + self.review + self.failed
    }
    pub fn card_line(&self) -> String {
        if self.operations() == 0 && !self.requested && !self.unknown && self.checked.is_none() {
            "Reply ready".into()
        } else {
            self.line()
        }
    }
    pub fn needs_review(&self) -> bool {
        self.review > 0
    }
    pub fn review_reason(&self) -> &'static str {
        "Needs attention: review the memory update"
    }
    pub fn incomplete(&self) -> bool {
        self.unknown || self.failed > 0 || (self.requested && self.operations() == 0)
    }
    pub fn completion(&self, asked: &str, generated: &str) -> Option<String> {
        if self.operations() > 0 {
            // The model's answer stands beside the status line the runtime shows when
            // nothing failed or waits on a choice, and it claims no completion beyond
            // what the user told PR3 and PR3 kept. A proposal is not a completion.
            let settled = self.failed == 0
                && self.review == 0
                && !self.unknown
                && !generated.trim().is_empty();
            if settled && (self.told == self.operations() || !completion_claim(generated)) {
                return None;
            }
            return Some(self.line());
        }
        if memory_request(asked) {
            return Some(format!(
                "No action was completed for this request. {}",
                self.line()
            ));
        }
        completion_claim(generated).then(|| "No action was recorded for that claim.".into())
    }
}
#[derive(serde::Deserialize)]
struct Kept {
    #[serde(default)]
    pending: bool,
    replaced: Option<serde_json::Value>,
}

/// The memory a `remember` row says the host kept from the user's words, if any.
fn told(arguments: &str) -> Option<Kept> {
    #[derive(serde::Deserialize)]
    struct Row {
        kept: Kept,
    }
    serde_json::from_str::<Row>(arguments)
        .ok()
        .map(|row| row.kept)
}

fn memory_request(text: &str) -> bool {
    let text = text.trim().to_lowercase();
    let text = ["please ", "can you ", "could you ", "would you "]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(&text);
    [
        "remember that ",
        "remember:",
        "remember my ",
        "remember our ",
        "save to memory",
        "update memory",
        "correct memory",
    ]
    .iter()
    .any(|p| text.starts_with(p))
}
fn completion_claim(text: &str) -> bool {
    text.split(['\n', '.', '!', '?']).any(|line| {
        let line = line
            .trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '_' | '#' | '"'))
            .to_lowercase();
        matches!(
            line.as_str(),
            "done" | "sent" | "saved" | "completed" | "all done"
        ) || [
            "i sent ",
            "i've sent ",
            "i have sent ",
            "i saved ",
            "i've saved ",
            "i have saved ",
            "i updated ",
            "i've updated ",
            "i have updated ",
            "i completed ",
            "i've completed ",
            "email sent",
            "saved to memory",
            "your email has been sent",
            "the email has been sent",
            "your email was sent",
            "the email was sent",
            "task completed",
            "memory updated",
            "i prepared the email",
            "i've prepared the email",
            "i have prepared the email",
            "i drafted the email",
            "i've drafted the email",
            "i have drafted the email",
            "the email is prepared",
            "your email is prepared",
            "email prepared",
            "email drafted",
            "email ready",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_visual_and_requested_memory_have_different_status() {
        let mut r = Results::default();
        r.record(&Entry::User {
            text: "Make a particle field".into(),
        });
        r.record(&Entry::Failed {
            reason: "identical tool call".into(),
        });
        assert!(r.line().is_empty());
        assert!(!r.completion("Yes", "Done!").unwrap().contains("memory"));
        r.record(&Entry::User {
            text: "Remember my deadline".into(),
        });
        assert_eq!(r.line(), "No new memory saved");
        assert!(r.incomplete());
    }

    #[test]
    fn status_uses_current_results_and_never_mentions_removed_connectors() {
        let mut r = Results::default();
        for claim in [
            "Your email has been sent.",
            "I have updated your memory.",
            "Email drafted.",
        ] {
            assert!(
                r.completion("hello", claim)
                    .unwrap()
                    .starts_with("No action")
            );
        }
        assert!(r.line().is_empty());
        assert!(
            r.completion("hello", "I've sent everything.")
                .unwrap()
                .starts_with("No action")
        );
        r.record(&Entry::Tool {
            name: "remember".into(),
            arguments: "{}".into(),
            success: true,
            output: "review".into(),
            sources: None,
        });
        assert_eq!(
            r.completion("hello", "Done!").unwrap(),
            "1 memory note saved for review"
        );
        r.record(&Entry::User {
            text: "Remember my deadline".into(),
        });
        assert!(r.incomplete());
        assert!(!r.line().contains("email"));
    }

    #[test]
    fn the_answer_to_what_the_user_told_stands_once_it_is_kept() {
        let row = |kept: &str| Entry::Tool {
            name: "remember".into(),
            arguments: format!(r#"{{"kept":{kept}}}"#),
            success: true,
            output: "Saved to memory as #2.".into(),
            sources: None,
        };
        let mut r = Results::default();
        r.record(&Entry::User {
            text: "Ryan is my son, not your sibling.".into(),
        });
        r.record(&row(r#"{"id":2,"text":"Ryan is the user's son.","pending":false,"replaced":{"id":1,"text":"Ryan is PR3's sibling."},"overlaps":[]}"#));
        assert_eq!(r.line(), "1 memory note corrected");
        assert_eq!(
            r.completion("Ryan is my son.", "Got it, Ryan is your son."),
            None
        );
        assert_eq!(
            r.completion("Ryan is my son.", " ").unwrap(),
            "1 memory note corrected"
        );
        r.record(&row(r#"{"id":3,"text":"Sara is the user's wife.","pending":true,"replaced":null,"overlaps":[]}"#));
        // An answer stands beside a proposal; a claim of saving it does not.
        assert_eq!(r.completion("Ryan is my son.", "Got it."), None);
        assert_eq!(
            r.completion("Ryan is my son.", "Saved.").unwrap(),
            "1 memory note corrected · 1 memory note saved for review"
        );
        let mut r = Results::default();
        r.record(&row(r#"{"id":2,"text":"Ryan is the user's son.","pending":false,"replaced":null,"overlaps":[]}"#));
        assert_eq!(r.line(), "1 memory note saved");
        assert_eq!(r.completion("Ryan is my son.", "Noted."), None);
    }
}
