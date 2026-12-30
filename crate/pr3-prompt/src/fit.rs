//! Fitting a conversation into a model's context window, measured with the engine's own
//! tokenizer: whole exchanges are dropped from the start, and saved source evidence is
//! excerpted before any user context is, never the system prompt or the last question.
//! What the model thought before earlier steps goes before all of that.

use crate::outline::{CUTS, outline};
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
    /// Whether older tool results of the last question's own turn may be cut to their ends
    /// when even that turn alone does not fit: for deep work, whose turns outgrow any
    /// window. Otherwise such a turn is too long.
    pub outline: bool,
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
    // Freed a quarter of the window at a time: until the turn has grown by that much, each
    // step leaves out the same, so the engine keeps what it has read.
    let quarter = (n_ctx / 4).max(1);
    let forgotten;
    let messages = if messages.iter().any(|m| m.reasoning.is_some()) {
        let mut goal = 0;
        loop {
            let (window, more) = forget(messages, goal);
            let refs: Vec<_> = window.iter().collect();
            let (prompt, tokens) = tokenize(&render(format, &refs, tools, budget.thinking));
            if tokens + room_for_answer <= n_ctx {
                return Ok(Fitted { prompt, window });
            }
            if !more {
                forgotten = messages
                    .iter()
                    .map(|m| ChatMessage {
                        reasoning: None,
                        ..m.clone()
                    })
                    .collect::<Vec<_>>();
                break &forgotten;
            }
            goal = if goal == 0 {
                (tokens + room_for_answer - n_ctx).div_ceil(quarter) * quarter
            } else {
                goal + quarter
            };
        }
    } else {
        messages
    };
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
    if budget.outline
        && let Some(start) = window_starts(&roles).pop()
    {
        let window: Vec<ChatMessage> = system
            .into_iter()
            .chain(rest.get(start..).unwrap_or_default())
            .cloned()
            .collect();
        let mut measure = |window: &[ChatMessage]| {
            let window: Vec<_> = window.iter().collect();
            tokenize(&render(format, &window, tools, budget.thinking))
        };
        let over = (measure(&window).1 + room_for_answer).saturating_sub(n_ctx);
        for cut in CUTS {
            let mut goal = over.div_ceil(quarter) * quarter;
            loop {
                let (window, more) = outline(&window, goal, cut);
                let (prompt, tokens) = measure(&window);
                if tokens + room_for_answer <= n_ctx {
                    return Ok(Fitted { prompt, window });
                }
                if !more {
                    break;
                }
                goal += quarter;
            }
        }
    }
    Err(EngineError::ContextFull {
        prompt_tokens: longest,
        n_ctx: budget.n_ctx,
    })
}

/// `messages` without the reasoning of the oldest steps, as many as free `goal` tokens, and
/// whether there was enough to free. The latest step keeps its own.
fn forget(messages: &[ChatMessage], goal: usize) -> (Vec<ChatMessage>, bool) {
    let mut shorter = messages.to_vec();
    let latest = messages
        .iter()
        .rposition(|m| m.reasoning.is_some())
        .unwrap_or_default();
    let mut freed = 0;
    for message in shorter.iter_mut().take(latest) {
        if freed >= goal {
            return (shorter, true);
        }
        if let Some(reasoning) = message.reasoning.take() {
            freed += reasoning.tokens.len();
        }
    }
    (shorter, freed >= goal)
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

    /// Four bytes to a token, as text is.
    fn fit_in(
        n_ctx: u32,
        outline: bool,
        messages: &[ChatMessage],
    ) -> Result<Fitted<String>, EngineError> {
        let budget = Budget {
            n_ctx,
            max_new_tokens: n_ctx / 4,
            thinking: false,
            outline,
        };
        fit(PromptFormat::Qwen4, messages, &[], budget, &mut |r| {
            let text: String = r.pieces.iter().map(|p| p.text.as_str()).collect();
            let tokens = text.len().div_ceil(4);
            (text, tokens)
        })
    }

    #[test]
    fn old_reasoning_makes_room_before_anything_else_does() {
        let step = |n: usize| {
            [
                ChatMessage {
                    reasoning: Some(std::sync::Arc::new(crate::Reasoning {
                        text: format!("thought {n} {}</think>", "word ".repeat(400)),
                        tokens: vec![0; 500],
                    })),
                    ..ChatMessage::new(A, format!("step {n}"))
                },
                ChatMessage::new(T, format!("file {n}: {}", "text ".repeat(80))),
            ]
        };
        let mut messages = vec![
            ChatMessage::new(ChatRole::System, "Rules."),
            ChatMessage::new(U, "An earlier question."),
            ChatMessage::new(A, "An earlier answer."),
            ChatMessage::new(U, "Read them all."),
        ];
        let fit_all = |messages: &[ChatMessage]| {
            let budget = Budget {
                n_ctx: 4000,
                max_new_tokens: 1000,
                thinking: true,
                outline: true,
            };
            fit(PromptFormat::Qwen4, messages, &[], budget, &mut |r| {
                let text: String = r.pieces.iter().map(|p| p.text.as_str()).collect();
                let tokens = text.len().div_ceil(4);
                (text, tokens)
            })
            .unwrap()
        };
        let mut starts = Vec::new();
        for n in 0..9 {
            messages.extend(step(n));
            let Fitted { prompt, window } = fit_all(&messages);
            assert!(prompt.len().div_ceil(4) + 1000 <= 4000);
            // Nothing else was touched, and what is left are the latest steps.
            assert_eq!(window.len(), messages.len());
            assert!(
                window
                    .iter()
                    .zip(&messages)
                    .all(|(a, b)| a.content == b.content)
            );
            let kept: Vec<bool> = window
                .iter()
                .filter(|m| m.role == A)
                .skip(1)
                .map(|m| m.reasoning.is_some())
                .collect();
            assert!(kept.is_sorted() && kept.ends_with(&[true]), "{kept:?}");
            starts.push(kept.iter().filter(|k| !**k).count());
        }
        // Two go at a time, so that not every step has to be read again, but never the
        // latest while there is room for it.
        assert_eq!(starts, [0, 0, 0, 2, 2, 4, 6, 7, 8], "without reasoning");

        // With no room even then, the rest gives way as it always did.
        messages.push(ChatMessage::new(T, "long ".repeat(3000)));
        messages.push(ChatMessage::new(T, "end"));
        let window = fit_all(&messages).window;
        assert!(window.iter().all(|m| m.reasoning.is_none()));
        assert!(window.iter().any(|m| m.content.contains("bytes left out")));
    }

    #[test]
    fn a_turn_longer_than_the_window_keeps_its_outline_and_a_steady_start() {
        let step = |n: usize| {
            [
                ChatMessage {
                    tool_calls: vec![crate::ToolCallText {
                        name: "read_file".into(),
                        arguments: format!(r#"{{"path":"{n}.txt"}}"#),
                    }],
                    ..ChatMessage::new(A, "")
                },
                ChatMessage::new(T, format!("file {n}: {}", "text ".repeat(800))),
            ]
        };
        let mut messages = vec![
            ChatMessage::new(ChatRole::System, "Rules."),
            ChatMessage::new(U, "Read them all."),
        ];
        let mut starts = Vec::new();
        for n in 0..90 {
            messages.extend(step(n));
            let whole = fit_in(32_768, false, &messages);
            let fitted = fit_in(32_768, true, &messages).unwrap();
            assert_eq!(fitted.window.len(), messages.len(), "no step is dropped");
            assert_eq!(fitted.window.last(), messages.last());
            assert_eq!(fitted.window[1], messages[1]);
            match whole {
                Ok(whole) => assert_eq!(whole, fitted, "nothing is cut before it must be"),
                Err(e) => {
                    assert!(matches!(e, EngineError::ContextFull { .. }));
                    starts.push(
                        fitted
                            .window
                            .iter()
                            .filter(|m| m.content.contains("bytes left out"))
                            .count(),
                    );
                }
            }
        }
        // Several steps in a row cut the same results, until there is little left to cut.
        assert!(starts.len() > 50, "{starts:?}");
        let mut steady = starts[..30].to_vec();
        steady.dedup();
        assert!(steady.len() <= 6, "{starts:?}");
    }

    #[test]
    fn an_outline_cannot_make_a_message_of_the_user_fit() {
        let messages = [ChatMessage::new(U, "long ".repeat(8000))];
        assert!(matches!(
            fit_in(4096, true, &messages),
            Err(EngineError::ContextFull { .. })
        ));
    }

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
