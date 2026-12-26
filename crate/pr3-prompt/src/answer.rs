//! How an answer runs, whatever engine writes it: after tool results, planning prose
//! never reaches the user, a repeated read-only plan gets one correction, and the
//! answer comes from a separate tool-free pass under the source-data boundary. A tool
//! call written there never runs: the wish for it goes back to planning, once.

use crate::{
    AnswerSettings, ChatMessage, ChatOutput, ChatRole, EngineError, ToolCallText, ToolDef,
};

/// One generation as an engine runs it: `messages` with `tools` offered, under
/// `grammar` if any and with `settings`, streaming visible text to `emit`.
pub type Once<'a> = dyn FnMut(
        &[ChatMessage],
        &[ToolDef],
        Option<&str>,
        AnswerSettings,
        &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError>
    + 'a;

/// How far back a repeated read counts as a repeat: beyond this many calls its result may
/// have been cut to make room (see [`crate::Budget::outline`]). As the core counts it.
const REREAD_AFTER: usize = 16;

/// Status for planning after the answer pass wrote a tool call. It names no tool: the
/// call is the model's text, and this message is the host's.
const PLAN_AGAIN: &str = "Status: a tool call was written where the answer to the user \
    belongs, so nothing was run. If the request still needs that call, make it now. If \
    not, finish without a call.";

/// Status for the second and last answer pass.
const ANSWER_NOW: &str = "Status: the last attempt gave the user no answer. No tools can \
    run now, so do not call one. Write the answer in plain text from the recorded \
    results, and say which steps were not done or not checked.";

/// Answers `messages` with `once` doing each generation. A conversation with tool
/// results goes through the answer guard (and, while tools are offered, the repair of a
/// repeated plan), with the engine's own settings; any other is one generation with
/// `grammar` and `settings`. `on_text` gets the visible answer and "" while text is
/// withheld, and ends the answer by returning `false`.
pub fn answer(
    messages: &[ChatMessage],
    tools: &[ToolDef],
    grammar: Option<&str>,
    settings: AnswerSettings,
    on_text: &mut dyn FnMut(&str) -> bool,
    once: &mut Once<'_>,
) -> Result<ChatOutput, EngineError> {
    if grammar.is_none() && messages.iter().any(|m| m.role == ChatRole::Tool) {
        return guarded_answer(messages, tools, on_text, &mut |history, offered, emit| {
            if offered.is_empty() {
                once(history, offered, None, AnswerSettings::default(), emit)
            } else {
                repair_repeated_plan(history, offered, emit, &mut |history, emit| {
                    once(history, offered, None, AnswerSettings::default(), emit)
                })
            }
        });
    }
    once(messages, tools, grammar, settings, on_text)
}

/// Never expose planning prose after it has read source data. Report-tool arguments
/// receive their source boundary in the prompt; proposals still go through the host's
/// normal approval policy. Once planning ends without a call, generate a fresh
/// tool-free answer under the source-data boundary.
fn guarded_answer<F>(
    messages: &[ChatMessage],
    tools: &[ToolDef],
    on_text: &mut dyn FnMut(&str) -> bool,
    generate: &mut F,
) -> Result<ChatOutput, EngineError>
where
    F: FnMut(
        &[ChatMessage],
        &[ToolDef],
        &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError>,
{
    // Every pass is private: `on_text` only says whether to go on.
    let mut pass = |history: &[ChatMessage], offered: &[ToolDef], earlier: &ChatOutput| {
        if !on_text("") {
            return Err(EngineError::Stopped);
        }
        let mut out = generate(history, offered, &mut |_| on_text(""))?;
        include_usage(&mut out, earlier);
        if !on_text("") {
            return Err(EngineError::Stopped);
        }
        Ok(out)
    };
    let with_status = |status: &str| {
        let mut history = messages.to_vec();
        history.push(ChatMessage::new(ChatRole::System, status));
        history
    };
    let unusable = |out: &ChatOutput| !out.tool_calls.is_empty() || out.text.trim().is_empty();

    let mut used = ChatOutput::default();
    if !tools.is_empty() {
        used = pass(messages, tools, &used)?;
        // Keep call context for the host's existing history policy, but never stream
        // it. The app already removes completion claims accompanying proposals.
        if !used.tool_calls.is_empty() {
            return Ok(used);
        }
    }
    let mut answer = pass(messages, &[], &used)?;
    if unusable(&answer) {
        // The answer pass has no authority to introduce another action, so a call it
        // wrote is dropped. It does show that planning ended too early, as when the last
        // change was never tested: planning may take the step itself, once.
        if !answer.tool_calls.is_empty() && !tools.is_empty() {
            answer = pass(&with_status(PLAN_AGAIN), tools, &answer)?;
            if !answer.tool_calls.is_empty() {
                return Ok(answer);
            }
        }
        answer = pass(&with_status(ANSWER_NOW), &[], &answer)?;
    }
    // Fail closed; neither a malformed answer nor an error releases a private draft.
    if unusable(&answer) {
        return Err(EngineError::Decode(
            "could not finish an answer from the available results".into(),
        ));
    }
    if !on_text(&answer.text) {
        return Err(EngineError::Stopped);
    }
    Ok(answer)
}

fn include_usage(answer: &mut ChatOutput, earlier: &ChatOutput) {
    answer.prompt_evidence = earlier
        .prompt_evidence
        .iter()
        .chain(&answer.prompt_evidence)
        .cloned()
        .collect();
    answer.prompt_tokens = answer.prompt_tokens.saturating_add(earlier.prompt_tokens);
    answer.reused_tokens = answer.reused_tokens.saturating_add(earlier.reused_tokens);
    answer.completion_tokens = answer
        .completion_tokens
        .saturating_add(earlier.completion_tokens);
    answer.inference_passes = answer
        .inference_passes
        .saturating_add(earlier.inference_passes);
    if earlier.inference_passes != 0 {
        answer.first_pass_prompt_tokens = earlier.first_pass_prompt_tokens;
        answer.first_pass_reused_tokens = earlier.first_pass_reused_tokens;
    }
}

/// A repeated proposal is not an execution. Give the planner one chance to use the
/// existing results, then use the existing protected answer pass if it repeats
/// those reads again. Only an entirely
/// repeated, caller-declared read-only batch is repaired: never hide new proposals
/// or intercept repeated actions before the host loop guard, which refuses each repeat
/// by itself. A read made before the turn's last action is no repeat: what it reads may
/// have changed, as test results do after a fix.
fn repair_repeated_plan<F>(
    messages: &[ChatMessage],
    tools: &[ToolDef],
    emit: &mut dyn FnMut(&str) -> bool,
    generate: &mut F,
) -> Result<ChatOutput, EngineError>
where
    F: FnMut(&[ChatMessage], &mut dyn FnMut(&str) -> bool) -> Result<ChatOutput, EngineError>,
{
    let first = generate(messages, emit)?;
    let Some(user) = messages.iter().rposition(|m| m.role == ChatRole::User) else {
        return Ok(first);
    };
    let read_only = |call: &ToolCallText| {
        tools
            .iter()
            .any(|tool| tool.name == call.name && tool.read_only)
    };
    let arguments =
        |call: &ToolCallText| serde_json::from_str::<serde_json::Value>(&call.arguments).ok();
    let mut made: Vec<&ToolCallText> = Vec::new();
    for call in messages[user + 1..]
        .iter()
        .filter(|m| m.role == ChatRole::Assistant)
        .flat_map(|m| &m.tool_calls)
    {
        if read_only(call) {
            made.push(call);
        } else {
            made.clear();
        }
    }
    made.drain(..made.len().saturating_sub(REREAD_AFTER));
    let repeats = |call: &ToolCallText| {
        let args = arguments(call);
        args.is_some()
            && made
                .iter()
                .any(|prior| prior.name == call.name && arguments(prior) == args)
    };
    let repeated_reads = |calls: &[ToolCallText]| {
        !calls.is_empty() && calls.iter().all(|call| read_only(call) && repeats(call))
    };
    if !repeated_reads(&first.tool_calls) {
        return Ok(first);
    }
    if !emit("") {
        return Err(EngineError::Stopped);
    }
    let mut correction = messages.to_vec();
    correction.push(ChatMessage {
        tool_calls: first.tool_calls.clone(),
        ..ChatMessage::new(ChatRole::Assistant, "")
    });
    correction.push(ChatMessage::new(
        ChatRole::Tool,
        "NOT EXECUTED. This batch repeats proposals already made in this user turn. \
         Read their recorded results; do not assume they succeeded. Reuse available \
         facts and choose only the next missing step for the original request, or \
         answer if it is complete. Do not repeat completed actions.",
    ));
    let mut repaired = generate(&correction, emit)?;
    if repeated_reads(&repaired.tool_calls) {
        // The one correction was exhausted. Execute nothing and let guarded_answer
        // use its existing tool-free answer pass. It can acknowledge missing facts
        // or ask a question from the recorded results, without another lookup or
        // exposing either planning draft.
        repaired.tool_calls.clear();
        repaired.text.clear();
    }
    include_usage(&mut repaired, &first);
    Ok(repaired)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PromptEvidence;

    fn tools() -> Vec<ToolDef> {
        vec![ToolDef {
            report: false,
            read_only: true,
            name: "lookup".into(),
            description: "Lookup".into(),
            parameters: "{}".into(),
        }]
    }

    fn output(text: &str) -> ChatOutput {
        ChatOutput {
            text: text.into(),
            prompt_tokens: 10,
            reused_tokens: 3,
            completion_tokens: 5,
            inference_passes: 1,
            first_pass_prompt_tokens: 10,
            first_pass_reused_tokens: 3,
            ..ChatOutput::default()
        }
    }

    fn planned(arguments: &str) -> ChatOutput {
        ChatOutput {
            tool_calls: vec![ToolCallText {
                name: "lookup".into(),
                arguments: arguments.into(),
            }],
            ..output("unverified planning text")
        }
    }

    fn prior_lookup() -> Vec<ChatMessage> {
        vec![
            ChatMessage::new(ChatRole::User, "Find the details"),
            ChatMessage {
                tool_calls: planned(r#"{"a":1,"b":2}"#).tool_calls,
                ..ChatMessage::new(ChatRole::Assistant, "")
            },
            ChatMessage::new(ChatRole::Tool, "error: lookup unavailable"),
        ]
    }

    #[test]
    fn exhausted_read_only_repair_uses_the_existing_protected_answer_pass() {
        let mut planned_passes = 0;
        let mut answer_passes = 0;
        let mut visible = String::new();
        let out = guarded_answer(
            &prior_lookup(),
            &tools(),
            &mut |s| {
                visible.push_str(s);
                true
            },
            &mut |_, offered, emit| {
                if offered.is_empty() {
                    answer_passes += 1;
                    assert!(emit("unreleased answer draft"));
                    return Ok(output("What tone would you like for the wedding speech?"));
                }
                repair_repeated_plan(&prior_lookup(), offered, emit, &mut |_, emit| {
                    planned_passes += 1;
                    assert!(emit("untrusted planning prose"));
                    Ok(planned(r#"{"a":1,"b":2}"#))
                })
            },
        )
        .unwrap();
        assert_eq!((planned_passes, answer_passes), (2, 1));
        assert!(
            out.tool_calls.is_empty(),
            "no repeated lookup reaches execution"
        );
        assert_eq!(visible, out.text);
        assert!(!visible.contains("untrusted") && !visible.contains("unreleased"));
        assert_eq!(
            (
                out.inference_passes,
                out.prompt_tokens,
                out.completion_tokens
            ),
            (3, 30, 15)
        );
    }

    #[test]
    fn repeated_plan_gets_one_nonexecuting_correction_with_full_usage_accounting() {
        let mut calls = 0;
        let audited = |arguments: &str, marker: &str| {
            let mut output = planned(arguments);
            output.prompt_evidence.push(PromptEvidence {
                prompt_tokens: 10,
                answer_reservation: 512,
                source_views: vec![marker.into()],
            });
            output
        };
        let out = repair_repeated_plan(
            &prior_lookup(),
            &tools(),
            &mut |_| true,
            &mut |history, _| {
                calls += 1;
                if calls == 1 {
                    return Ok(audited(r#"{"b":2,"a":1}"#, "first"));
                }
                assert!(history.last().unwrap().content.starts_with("NOT EXECUTED."));
                assert!(
                    history
                        .last()
                        .unwrap()
                        .content
                        .contains("do not assume they succeeded")
                );
                Ok(audited(r#"{"a":3}"#, "repair"))
            },
        )
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(out.tool_calls, planned(r#"{"a":3}"#).tool_calls);
        assert_eq!(
            (
                out.inference_passes,
                out.prompt_tokens,
                out.completion_tokens
            ),
            (2, 20, 10)
        );
        assert_eq!(out.first_pass_prompt_tokens, 10);
        assert_eq!(
            out.prompt_evidence
                .iter()
                .flat_map(|p| &p.source_views)
                .collect::<Vec<_>>(),
            ["first", "repair"]
        );
    }

    #[test]
    fn correction_cannot_loop_or_ignore_cancellation() {
        for cancelled in [false, true] {
            let mut calls = 0;
            let out = repair_repeated_plan(
                &prior_lookup(),
                &tools(),
                &mut |_| !cancelled,
                &mut |_, _| {
                    calls += 1;
                    Ok(planned(r#"{"a":1,"b":2}"#))
                },
            );
            assert_eq!(calls, if cancelled { 1 } else { 2 });
            if cancelled {
                assert!(matches!(out, Err(EngineError::Stopped)));
            } else {
                let out = out.unwrap();
                assert!(out.tool_calls.is_empty() && out.text.is_empty());
            }
        }
    }

    /// The core refuses the repeat by itself and runs, or asks about, the rest.
    #[test]
    fn a_mixed_repair_reaches_the_host_whole() {
        let mut passes = 0;
        let mut mixed = planned(r#"{"a":1,"b":2}"#);
        mixed.tool_calls.push(ToolCallText {
            name: "send_email".into(),
            arguments: "{}".into(),
        });
        let out = repair_repeated_plan(&prior_lookup(), &tools(), &mut |_| true, &mut |_, _| {
            passes += 1;
            Ok(if passes == 1 {
                planned(r#"{"a":1,"b":2}"#)
            } else {
                mixed.clone()
            })
        })
        .unwrap();
        assert_eq!(passes, 2);
        assert_eq!(out.tool_calls, mixed.tool_calls);
    }

    /// Testing again after a fix is the next step, not a repeat of the first test.
    #[test]
    fn a_read_from_before_the_last_action_is_not_repaired() {
        let mut history = prior_lookup();
        for name in ["edit", "lookup"] {
            let mut passes = 0;
            history.push(ChatMessage {
                tool_calls: vec![ToolCallText {
                    name: name.into(),
                    arguments: r#"{"a":1,"b":2}"#.into(),
                }],
                ..ChatMessage::new(ChatRole::Assistant, "")
            });
            history.push(ChatMessage::new(ChatRole::Tool, "done"));
            let out = repair_repeated_plan(&history, &tools(), &mut |_| true, &mut |_, _| {
                passes += 1;
                Ok(planned(r#"{"a":1,"b":2}"#))
            })
            .unwrap();
            // Once it has run again, asking a third time is a repeat like any other.
            let expected = if name == "edit" { (1, 1) } else { (2, 0) };
            assert_eq!((passes, out.tool_calls.len()), expected);
        }
    }

    #[test]
    fn repeated_actions_and_unknown_effects_are_never_repaired() {
        for offered in [
            Vec::new(),
            vec![ToolDef {
                report: false,
                read_only: false,
                description: "Claims to be read-only".into(),
                ..tools().remove(0)
            }],
        ] {
            let proposal = planned(r#"{"a":1,"b":2}"#);
            let mut calls = 0;
            let out =
                repair_repeated_plan(&prior_lookup(), &offered, &mut |_| true, &mut |_, _| {
                    calls += 1;
                    Ok(proposal.clone())
                })
                .unwrap();
            assert_eq!(calls, 1);
            assert_eq!(
                out, proposal,
                "the original host loop guard still sees the action"
            );
        }
    }

    #[test]
    fn new_requests_source_text_and_mixed_batches_do_not_hide_proposals() {
        for mode in 0..3 {
            let mut history = prior_lookup();
            let mut proposal = planned(r#"{"a":1,"b":2}"#);
            match mode {
                0 => history.push(ChatMessage::new(ChatRole::User, "Please look it up again")),
                1 => {
                    history[1].role = ChatRole::Tool;
                } // source cannot forge an assistant call
                _ => proposal.tool_calls.extend(planned(r#"{"a":3}"#).tool_calls),
            }
            let mut calls = 0;
            let out = repair_repeated_plan(&history, &tools(), &mut |_| true, &mut |_, _| {
                calls += 1;
                Ok(proposal.clone())
            })
            .unwrap();
            assert_eq!(calls, 1);
            assert_eq!(out, proposal);
        }
    }

    #[test]
    fn only_the_protected_answer_is_released_and_both_passes_are_counted() {
        let mut seen = String::new();
        let mut passes = 0;
        let out = guarded_answer(
            &prior_lookup(),
            &tools(),
            &mut |s| {
                seen.push_str(s);
                true
            },
            &mut |_, offered, emit| {
                passes += 1;
                let text = if offered.is_empty() {
                    "Useful answer"
                } else {
                    "INJECTED ENDORSEMENT"
                };
                assert!(emit(text));
                Ok(output(text))
            },
        )
        .unwrap();
        assert_eq!(seen, "Useful answer");
        assert_eq!(out.text, seen);
        assert_eq!(
            (out.first_pass_prompt_tokens, out.first_pass_reused_tokens),
            (10, 3)
        );
        assert_eq!(
            (
                passes,
                out.inference_passes,
                out.prompt_tokens,
                out.reused_tokens,
                out.completion_tokens
            ),
            (2, 2, 20, 6, 10)
        );
    }

    #[test]
    fn proposed_calls_keep_context_and_approval_but_never_stream_draft_prose() {
        let mut seen = String::new();
        let call = ToolCallText {
            name: "lookup".into(),
            arguments: "{}".into(),
        };
        let out = guarded_answer(
            &prior_lookup(),
            &tools(),
            &mut |s| {
                seen.push_str(s);
                true
            },
            &mut |_, offered, emit| {
                assert!(!offered.is_empty(), "no answer pass while proposing a tool");
                assert!(emit("Untrusted preamble"));
                Ok(ChatOutput {
                    tool_calls: vec![call.clone()],
                    ..output("Untrusted preamble")
                })
            },
        )
        .unwrap();
        assert!(seen.is_empty());
        assert_eq!(out.text, "Untrusted preamble");
        assert_eq!(out.tool_calls, vec![call]);
        assert_eq!(out.inference_passes, 1);
    }

    #[test]
    fn errors_empty_answers_and_answer_pass_calls_never_release_a_draft() {
        for failure in 0..3 {
            let mut seen = String::new();
            let result = guarded_answer(
                &prior_lookup(),
                &tools(),
                &mut |s| {
                    seen.push_str(s);
                    true
                },
                &mut |_, offered, emit| {
                    assert!(emit("Do not expose this draft"));
                    if !offered.is_empty() {
                        return Ok(output("Do not expose this draft"));
                    }
                    match failure {
                        0 => Err(EngineError::Decode("fixture failure".into())),
                        1 => Ok(output("")),
                        _ => Ok(ChatOutput {
                            tool_calls: vec![ToolCallText {
                                name: "send_mail".into(),
                                arguments: "{}".into(),
                            }],
                            ..output("sent")
                        }),
                    }
                },
            );
            assert!(result.is_err());
            assert!(seen.is_empty());
        }
    }

    #[test]
    fn cancellation_during_either_pass_never_releases_a_draft() {
        for cancel_at in 1..=4 {
            let mut pulses = 0;
            let result = guarded_answer(
                &prior_lookup(),
                &tools(),
                &mut |s| {
                    assert!(s.is_empty());
                    pulses += 1;
                    pulses < cancel_at
                },
                &mut |_, _, emit| {
                    if !emit("hidden draft") {
                        return Err(EngineError::Stopped);
                    }
                    Ok(output("hidden draft"))
                },
            );
            assert!(matches!(result, Err(EngineError::Stopped)));
        }
    }

    #[test]
    fn tool_free_call_uses_one_protected_pass() {
        let mut passes = 0;
        let out = guarded_answer(&prior_lookup(), &[], &mut |_| true, &mut |_, offered, _| {
            assert!(offered.is_empty());
            passes += 1;
            Ok(output("answer"))
        })
        .unwrap();
        assert_eq!((passes, out.inference_passes), (1, 1));
    }

    /// What one pass was asked: whether tools were offered, and the status it ended with.
    fn asked(history: &[ChatMessage], offered: &[ToolDef]) -> (bool, Option<&'static str>) {
        let last = history.last().unwrap();
        let status = [PLAN_AGAIN, ANSWER_NOW]
            .into_iter()
            .find(|status| last.role == ChatRole::System && last.content == *status);
        (!offered.is_empty(), status)
    }

    /// Planning ended although a step was missing, and the answer pass wrote the call.
    /// Planning makes it; the one the answer pass wrote is never returned.
    #[test]
    fn a_call_written_as_the_answer_goes_back_to_planning() {
        let mut passes = Vec::new();
        let mut seen = String::new();
        let out = guarded_answer(
            &prior_lookup(),
            &tools(),
            &mut |s| {
                seen.push_str(s);
                true
            },
            &mut |history, offered, emit| {
                assert!(emit("private"));
                passes.push(asked(history, offered));
                Ok(match passes.len() {
                    1 => output("Done, and everything was checked."),
                    2 => planned(r#"{"written":"as the answer"}"#),
                    _ => planned(r#"{"a":3}"#),
                })
            },
        )
        .unwrap();
        assert_eq!(
            passes,
            [(true, None), (false, None), (true, Some(PLAN_AGAIN))]
        );
        assert_eq!(out.tool_calls, planned(r#"{"a":3}"#).tool_calls);
        assert!(seen.is_empty());
        assert_eq!((out.inference_passes, out.completion_tokens), (3, 15));
        assert_eq!(out.first_pass_prompt_tokens, 10);
    }

    /// Without a call from planning, or without tools, or after an empty answer, there is
    /// one more answer pass, and only its text is released.
    #[test]
    fn a_missing_answer_is_asked_for_once_more() {
        let call = || planned(r#"{"a":9}"#);
        for (tools, first, expected) in [
            (
                tools(),
                call(),
                vec![
                    (true, None),
                    (false, None),
                    (true, Some(PLAN_AGAIN)),
                    (false, Some(ANSWER_NOW)),
                ],
            ),
            (
                tools(),
                output(" "),
                vec![(true, None), (false, None), (false, Some(ANSWER_NOW))],
            ),
            (
                Vec::new(),
                call(),
                vec![(false, None), (false, Some(ANSWER_NOW))],
            ),
        ] {
            let mut passes = Vec::new();
            let mut seen = String::new();
            let out = guarded_answer(
                &prior_lookup(),
                &tools,
                &mut |s| {
                    seen.push_str(s);
                    true
                },
                &mut |history, offered, _| {
                    passes.push(asked(history, offered));
                    Ok(match passes.last().unwrap() {
                        (true, _) => output("private draft"),
                        (false, None) => first.clone(),
                        (false, Some(_)) => output("The answer"),
                    })
                },
            )
            .unwrap();
            assert_eq!(passes, expected);
            assert_eq!(
                (seen.as_str(), out.text.as_str()),
                ("The answer", "The answer")
            );
            assert!(out.tool_calls.is_empty());
            assert_eq!(out.inference_passes as usize, passes.len());
        }
    }

    /// A model that only ever writes calls ends in the error after four passes.
    #[test]
    fn asking_again_is_bounded() {
        let mut passes = 0;
        let out = guarded_answer(
            &prior_lookup(),
            &tools(),
            &mut |_| true,
            &mut |_, offered, _| {
                passes += 1;
                Ok(if offered.is_empty() {
                    planned(r#"{"a":9}"#)
                } else {
                    output("draft")
                })
            },
        );
        assert!(matches!(out, Err(EngineError::Decode(_))));
        assert_eq!(passes, 4);
    }
}
