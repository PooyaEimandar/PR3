//! Fitting a conversation into a model's context window, measured with the engine's own
//! tokenizer: whole exchanges are dropped from the start, and saved source evidence is
//! excerpted before any user context is, never the system prompt or the last question.

use crate::{ChatMessage, ChatRole, EngineError, PromptFormat, Rendered, ToolDef, render};

/// What [`fit`] fits a prompt into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// Context window in tokens: prompt plus answer.
    pub n_ctx: u32,
    /// Longest answer, in tokens; at most half the window is kept for it.
    pub max_new_tokens: u32,
    /// Whether the prompt allows the model's reasoning block.
    pub thinking: bool,
}

/// A prompt that fits, and the messages it was rendered from (some evidence excerpted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fitted<P> {
    pub prompt: P,
    pub window: Vec<ChatMessage>,
}

/// Renders `messages` with `tools` and measures each candidate with `tokenize`, which
/// returns the engine's prompt and its length in tokens. If the whole conversation would
/// not leave room for an answer, whole exchanges are dropped from the start — never the
/// system prompt and never the last question; if even that does not fit, the message is
/// too long.
pub fn fit<P>(
    format: PromptFormat,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    budget: Budget,
    tokenize: &mut dyn FnMut(&Rendered) -> (P, usize),
) -> Result<Fitted<P>, EngineError> {
    let n_ctx = budget.n_ctx as usize;
    let room_for_answer = budget.max_new_tokens.min(budget.n_ctx / 2) as usize;
    let (system, rest) = match messages.split_first() {
        Some((first, rest)) if first.role == ChatRole::System => (Some(first), rest),
        _ => (None, messages),
    };
    let roles: Vec<ChatRole> = rest.iter().map(|m| m.role).collect();
    let mut longest = 0;
    for start in window_starts(&roles) {
        let window: Vec<&ChatMessage> = system
            .into_iter()
            .chain(rest.get(start..).unwrap_or_default())
            .collect();
        let (prompt, tokens) = tokenize(&render(format, &window, tools, budget.thinking));
        if tokens + room_for_answer <= n_ctx {
            return Ok(Fitted {
                prompt,
                window: window.into_iter().cloned().collect(),
            });
        }
        longest = longest.max(tokens);
        // A saved-source view can be reduced without changing the stored evidence,
        // current request, host status, or tool-call budget. Measure each candidate
        // with the actual model tokenizer and the complete protected template,
        // before dropping historical user context from this window.
        let window: Vec<ChatMessage> = window.into_iter().cloned().collect();
        let query = window
            .iter()
            .rev()
            .find(|m| m.role == ChatRole::User)
            .map(|m| m.content.as_str())
            .unwrap_or_default();
        // Keep complete conditional passages from distinct sources before
        // shrinking every passage to a fragment. Source diversity still
        // reserves one slot per origin in each candidate view.
        let preferred = [
            &[800, 800, 800, 800][..],
            &[800, 800, 800],
            &[800, 500, 400],
            &[500, 500, 500, 500],
            &[800, 800],
            &[500, 500, 500],
            &[500, 500],
            &[300, 300, 300, 300],
            &[200, 200, 200, 200],
            &[300, 300],
            &[160],
        ];
        // A repair error adds trusted context and can make a two-source view
        // fit before a balanced three-source view. Keep the first fit as the
        // fallback, then try a bounded set of refinements from the original
        // evidence. Replace it only if primary quotations and existing lexical
        // coverage survive and the fully tokenized prompt still fits.
        let refinements = [
            &[500, 500, 500][..],
            &[400, 500, 400],
            &[500, 400, 400],
            &[400, 400, 400],
        ];
        let mut selected: Option<(P, Vec<ChatMessage>)> = None;
        for (refinement, budgets) in preferred
            .into_iter()
            .map(|b| (false, b))
            .chain(refinements.into_iter().map(|b| (true, b)))
        {
            if selected.is_some() && !refinement {
                continue;
            }
            let mut compact = window.clone();
            let mut changed = false;
            for message in &mut compact {
                if message.role == ChatRole::Tool
                    && message.saved_evidence
                    && let Some(content) = crate::evidence::saved_evidence_with_budgets(
                        &message.content,
                        query,
                        "",
                        budgets,
                    )
                {
                    message.content = content;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            if let Some((_, prior)) = &selected {
                let mut added = false;
                let preserves = compact.iter().zip(prior).all(|(candidate, baseline)| {
                    if candidate.content == baseline.content {
                        return true;
                    }
                    let improved = candidate.role == ChatRole::Tool
                        && candidate.saved_evidence
                        && crate::evidence::extends_coverage(
                            &candidate.content,
                            &baseline.content,
                            query,
                        );
                    added |= improved;
                    improved
                });
                if !preserves || !added {
                    continue;
                }
            }
            let (prompt, tokens) = tokenize(&render(
                format,
                &compact.iter().collect::<Vec<_>>(),
                tools,
                budget.thinking,
            ));
            if tokens + room_for_answer <= n_ctx {
                selected = Some((prompt, compact));
            }
        }
        if let Some((prompt, window)) = selected {
            return Ok(Fitted { prompt, window });
        }
    }
    Err(EngineError::ContextFull {
        prompt_tokens: longest,
        n_ctx: budget.n_ctx,
    })
}

/// Where the prompt window may start among the messages after the system prompt, longest
/// window first: the whole conversation (minus leading tool results, which would have
/// lost their call), then from each later question. Never past the last question.
fn window_starts(roles: &[ChatRole]) -> Vec<usize> {
    let first = roles
        .iter()
        .position(|r| *r != ChatRole::Tool)
        .unwrap_or(roles.len());
    let mut starts = vec![first];
    starts.extend(
        roles
            .iter()
            .enumerate()
            .skip(first + 1)
            .filter(|(_, r)| **r == ChatRole::User)
            .map(|(i, _)| i),
    );
    starts
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChatRole::{Assistant as A, Tool as T, User as U};

    #[test]
    fn windows_drop_whole_exchanges_but_never_the_last_question() {
        assert_eq!(window_starts(&[U, A, T, A, U, A, U]), [0, 4, 6]);
        // Leading tool results lost their call; the long tool result never becomes
        // the start of a window without its question.
        assert_eq!(window_starts(&[T, T, A, U]), [2, 3]);
        assert_eq!(window_starts(&[U, A, T]), [0]);
        assert_eq!(window_starts(&[]), [0]);
    }
}
