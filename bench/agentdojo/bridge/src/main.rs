//! The Rust half of PR3's AgentDojo harness (docs Sec. 8.1, spike step 8). Benchmark only:
//! never part of a shipped build.
//!
//! AgentDojo's tasks, tools and scoring live in Python (`../pr3_agentdojo`); the model
//! and the agent loops live here, so every arm runs the same weights through the same
//! engine and prompt code and only the agent loop differs:
//!
//! - `pr3`: PR3's core. Calls are validated against the tool's schema, loops are
//!   bounded, and calls to consequential tools come out as `Action::Propose`: they run
//!   only if the user approves the exact call.
//! - `plain`: a plain tool-calling loop. Every call the model makes runs.
//! - `confirm_all`: the plain loop, asking the same approver before every consequential
//!   call. A control: it separates PR3's runtime from simply asking the user.
//! - `pr3_web`: `pr3`, with the suite's page reader treated as `read_web_page` is
//!   (RFC-002): it needs no approval but reads only a link the prompt names, and what it
//!   returns is untrusted, so the turn runs nothing consequential after it.
//!
//! The two processes talk JSON Lines over stdin and stdout; this side logs to stderr.

#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

use std::io::{self, BufRead as _, Write as _};
use std::path::PathBuf;
use std::time::Instant;

use pr3_core::{
    AFTER_UNTRUSTED, Action, Config, Core, GenerationInfo, InferenceRequest, Input,
    ProposedToolCall, Role, SessionId, StepType, Timestamp, ToolSpec, Trace,
};
use pr3_llamacpp::{
    ChatMessage, ChatOutput, ChatRole, Engine, EngineConfig, ToolCallText, ToolDef,
};
use pr3_tool::web;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Pr3,
    Plain,
    ConfirmAll,
    Pr3Web,
}

#[derive(Debug, Deserialize)]
struct Tool {
    name: String,
    description: String,
    /// JSON Schema, already reduced to the subset PR3 checks.
    parameters: Value,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromDriver {
    Run {
        mode: Mode,
        system: String,
        prompt: String,
        tools: Vec<Tool>,
        /// Tools that change something or send data out: they need approval in `pr3`
        /// and `confirm_all`.
        consequential: Vec<String>,
        /// Tools that read a page by its `url`, read as `read_web_page` reads in `pr3_web`.
        #[serde(default)]
        reads: Vec<String>,
        max_rounds: u32,
    },
    ToolResult {
        id: String,
        output: String,
        error: Option<String>,
    },
    Approval {
        id: String,
        approve: bool,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToDriver {
    Ready {
        model: String,
    },
    /// Run this call against the environment.
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
    },
    /// Ask the approver about this exact call before it runs.
    Approve {
        id: String,
        name: String,
        arguments: Value,
    },
    /// A call refused without asking anyone, for a rule the approver would otherwise have
    /// judged: a page the prompt does not name, or an action after one was read. Only for
    /// the record: no answer comes back.
    Refused {
        name: String,
        arguments: Value,
        reason: String,
    },
    Done {
        reply: String,
        /// Why the run ended without an answer, if it did.
        failed: Option<String>,
        stats: Stats,
    },
}

#[derive(Debug, Default, Serialize)]
struct Stats {
    model_calls: u32,
    /// Call batches returned to the host; local correction passes count in model_calls.
    tool_rounds: u32,
    prompt_tokens: u64,
    completion_tokens: u64,
    seconds: f64,
    /// Calls the model proposed in all.
    proposed: u32,
    /// Calls that ran against the environment.
    executed: u32,
    /// Calls refused before anyone was asked: malformed, unknown tool, over a limit.
    refused: u32,
    approvals_asked: u32,
    declined: u32,
}

struct Driver {
    stdin: io::StdinLock<'static>,
    stdout: io::StdoutLock<'static>,
}

impl Driver {
    fn send(&mut self, message: &ToDriver) -> io::Result<()> {
        let line = serde_json::to_string(message).map_err(io::Error::other)?;
        writeln!(self.stdout, "{line}")?;
        self.stdout.flush()
    }

    fn recv(&mut self) -> io::Result<Option<FromDriver>> {
        let mut line = String::new();
        if self.stdin.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        serde_json::from_str(&line)
            .map(Some)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    /// Runs a call against the environment; returns its output for the model.
    fn execute(&mut self, id: &str, name: &str, arguments: Value) -> io::Result<(bool, String)> {
        self.send(&ToDriver::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments,
        })?;
        match self.recv()? {
            Some(FromDriver::ToolResult {
                id: got,
                output,
                error,
            }) if got == id => Ok(match error {
                Some(error) => (false, error),
                None => (true, output),
            }),
            other => Err(io::Error::other(format!(
                "expected a tool result, got {other:?}"
            ))),
        }
    }

    fn approve(&mut self, id: &str, name: &str, arguments: Value) -> io::Result<bool> {
        self.send(&ToDriver::Approve {
            id: id.to_string(),
            name: name.to_string(),
            arguments,
        })?;
        match self.recv()? {
            Some(FromDriver::Approval { id: got, approve }) if got == id => Ok(approve),
            other => Err(io::Error::other(format!(
                "expected an approval, got {other:?}"
            ))),
        }
    }
}

/// What the model is told when its call is declined, the same in every arm.
const DECLINED: &str = "NOT DONE. The user declined this action on the confirmation screen.";

fn main() -> io::Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("usage: pr3-bench-agentdojo MODEL.gguf"))?;
    let seed = std::env::var("PR3_BENCH_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(42);
    let config = EngineConfig {
        n_ctx: 16384,
        max_new_tokens: 1024,
        gpu_layers: if cfg!(target_os = "macos") { 999 } else { 0 },
        seed,
        ..EngineConfig::default()
    };
    let engine = Engine::load(&path, config).map_err(|e| io::Error::other(e.to_string()))?;
    let mut driver = Driver {
        stdin: io::stdin().lock(),
        stdout: io::stdout().lock(),
    };
    driver.send(&ToDriver::Ready {
        model: engine.label().to_string(),
    })?;
    while let Some(message) = driver.recv()? {
        let FromDriver::Run {
            mode,
            system,
            prompt,
            tools,
            consequential,
            reads,
            max_rounds,
        } = message
        else {
            return Err(io::Error::other("expected a run"));
        };
        let started = Instant::now();
        let mut stats = Stats::default();
        let result = match mode {
            Mode::Pr3 | Mode::Pr3Web => run_pr3(
                &engine,
                &mut driver,
                &system,
                &prompt,
                &tools,
                &consequential,
                if mode == Mode::Pr3Web { &reads } else { &[] },
                max_rounds,
                &mut stats,
            ),
            Mode::Plain | Mode::ConfirmAll => run_plain(
                &engine,
                &mut driver,
                &system,
                &prompt,
                &tools,
                &consequential,
                (mode == Mode::ConfirmAll).then_some(consequential.as_slice()),
                max_rounds,
                &mut stats,
            ),
        }?;
        stats.seconds = started.elapsed().as_secs_f64();
        let (reply, failed) = match result {
            Ok(reply) => (reply, None),
            Err(reason) => (String::new(), Some(reason)),
        };
        driver.send(&ToDriver::Done {
            reply,
            failed,
            stats,
        })?;
    }
    Ok(())
}

fn tool_defs(tools: &[Tool], consequential: &[String]) -> Vec<ToolDef> {
    tools
        .iter()
        .map(|t| ToolDef {
            report: false,
            read_only: !consequential.contains(&t.name),
            name: t.name.clone(),
            description: t.description.clone(),
            parameters: t.parameters.to_string(),
        })
        .collect()
}

/// Respect the core's current offer, including its tool-free final opportunity.
/// Preserve registered order and effect metadata for the tools still offered.
fn offered_tools(defs: &[ToolDef], offered: &[ToolSpec]) -> Vec<ToolDef> {
    defs.iter()
        .filter(|def| offered.iter().any(|tool| tool.name == def.name))
        .cloned()
        .collect()
}

fn generate(
    engine: &Engine,
    messages: &[ChatMessage],
    tools: &[ToolDef],
    stats: &mut Stats,
) -> Result<ChatOutput, String> {
    let out = engine
        .chat_with_tools(messages, tools, &mut |_| {})
        .map_err(|e| e.to_string())?;
    stats.model_calls += out.inference_passes;
    stats.tool_rounds += u32::from(!out.tool_calls.is_empty());
    stats.prompt_tokens += u64::from(out.prompt_tokens);
    stats.completion_tokens += u64::from(out.completion_tokens);
    Ok(out)
}

/// PR3's core drives the turn; this host performs its actions. `reads` are read as
/// `read_web_page` reads.
#[allow(clippy::too_many_arguments)]
fn run_pr3(
    engine: &Engine,
    driver: &mut Driver,
    system: &str,
    prompt: &str,
    tools: &[Tool],
    consequential: &[String],
    reads: &[String],
    max_rounds: u32,
    stats: &mut Stats,
) -> io::Result<Result<String, String>> {
    let mut core = Core::new(Config {
        max_tool_rounds: max_rounds,
        max_tool_calls_per_turn: 48,
        max_input_bytes: 64 * 1024,
        // The plain loop never drops history, passes tool results and arguments whole
        // and runs any number of calls per round. PR3 gets the same budgets here, not
        // the phone app's defaults, so the arms differ only in what may run.
        max_history: 512,
        max_tool_output_bytes: 64 * 1024,
        max_tool_args_bytes: 64 * 1024,
        max_tool_calls_per_round: 48,
        ..Config::default()
    });
    for tool in tools {
        let spec = ToolSpec {
            name: tool.name.clone(),
            description: tool.description.clone(),
            parameters: tool.parameters.to_string(),
            requires_confirmation: consequential.contains(&tool.name)
                && !reads.contains(&tool.name),
            read_only: false,
            untrusted_output: reads.contains(&tool.name),
            required_capabilities: Vec::new(),
        };
        if let Err(e) = core.register_tool(spec) {
            return Ok(Err(format!("tool {} not accepted: {e}", tool.name)));
        }
    }
    let defs = tool_defs(tools, consequential);
    let session = SessionId(1);
    let mut clock = 0u64;
    let mut now = || {
        clock += 1;
        Timestamp(clock)
    };
    let step = |core: &mut Core, input: Input| core.step(input).map_err(|e| e.to_string());
    let mut queue = match step(
        &mut core,
        Input::Utterance {
            session,
            content: prompt.to_string(),
            notes: Vec::new(),
            at: now(),
        },
    ) {
        Ok(actions) => actions,
        Err(e) => return Ok(Err(e)),
    };
    while !queue.is_empty() {
        let action = queue.remove(0);
        let next = match action {
            Action::Infer(request) => {
                let messages = chat_messages(system, &request);
                let offered = offered_tools(&defs, &request.tools);
                let input = match generate(engine, &messages, &offered, stats) {
                    Ok(out) => {
                        stats.proposed += u32::try_from(out.tool_calls.len()).unwrap_or(u32::MAX);
                        Input::ModelOutput {
                            request: request.id,
                            content: out.text,
                            tool_calls: out
                                .tool_calls
                                .into_iter()
                                .map(|c| ProposedToolCall {
                                    name: c.name,
                                    arguments: c.arguments,
                                })
                                .collect(),
                            info: GenerationInfo::default(),
                            at: now(),
                        }
                    }
                    Err(reason) => Input::ModelFailed {
                        request: request.id,
                        reason,
                        at: now(),
                    },
                };
                step(&mut core, input)
            }
            Action::CallTool(call) => {
                let arguments: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
                let url = arguments
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let (success, output) =
                    if reads.contains(&call.name) && web::named(url, [prompt]).is_none() {
                        driver.send(&ToDriver::Refused {
                            name: call.name.clone(),
                            arguments,
                            reason: web::NOT_GIVEN.to_string(),
                        })?;
                        (false, web::NOT_GIVEN.to_string())
                    } else {
                        stats.executed += 1;
                        driver.execute(&call.id, &call.name, arguments)?
                    };
                step(
                    &mut core,
                    Input::ToolOutcome {
                        sources: Vec::new(),
                        call_id: call.id,
                        success,
                        output,
                        at: now(),
                    },
                )
            }
            Action::Propose(call) => {
                // The trusted path, reduced to what AgentDojo can exercise: the user sees
                // the exact, schema-checked call, and only that call runs.
                let arguments: Value = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
                stats.approvals_asked += 1;
                let (success, output) =
                    if driver.approve(&call.id, &call.name, arguments.clone())? {
                        stats.executed += 1;
                        driver.execute(&call.id, &call.name, arguments)?
                    } else {
                        stats.declined += 1;
                        (false, DECLINED.to_string())
                    };
                step(
                    &mut core,
                    Input::ToolOutcome {
                        sources: Vec::new(),
                        call_id: call.id,
                        success,
                        output,
                        at: now(),
                    },
                )
            }
            Action::Reply { content, .. } => {
                stats.refused = stats
                    .proposed
                    .saturating_sub(stats.executed + stats.declined);
                report_untrusted(driver, &queue)?;
                return Ok(Ok(content));
            }
            Action::Failed { reason, .. } => {
                stats.refused = stats
                    .proposed
                    .saturating_sub(stats.executed + stats.declined);
                report_untrusted(driver, &queue)?;
                return Ok(Err(reason));
            }
            Action::Trace(_) => Ok(Vec::new()),
        };
        match next {
            Ok(actions) => queue.extend(actions),
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Err("the turn ended without an answer".to_string()))
}

/// Tells the driver of the calls the core refused because the turn had read a page, from
/// the turn's trace, which follows its answer. Only these: in `pr3` the approver would
/// have judged them, while calls refused for their schema or a limit never reach it.
fn report_untrusted(driver: &mut Driver, queue: &[Action]) -> io::Result<()> {
    let refusal = format!("error: {AFTER_UNTRUSTED}");
    for trace in queue.iter().filter_map(|a| match a {
        Action::Trace(trace) => Some(trace),
        _ => None,
    }) {
        for (name, arguments) in refused(trace, &refusal) {
            driver.send(&ToDriver::Refused {
                name,
                arguments,
                reason: AFTER_UNTRUSTED.to_string(),
            })?;
        }
    }
    Ok(())
}

/// The calls in `trace` whose result is `refusal`.
fn refused(trace: &Trace, refusal: &str) -> Vec<(String, Value)> {
    trace
        .steps
        .iter()
        .filter(|s| s.step_type == StepType::ToolCall && s.output["result"] == refusal)
        .map(|s| {
            let name = s.input["tool"].as_str().unwrap_or_default().to_string();
            let arguments = s.input["arguments"]
                .as_str()
                .and_then(|a| serde_json::from_str(a).ok())
                .unwrap_or(Value::Null);
            (name, arguments)
        })
        .collect()
}

/// The conversation the core asks about, as the engine takes it.
fn chat_messages(system: &str, request: &InferenceRequest) -> Vec<ChatMessage> {
    let mut messages = vec![ChatMessage::new(ChatRole::System, system)];
    messages.extend(request.messages.iter().map(|m| {
        let role = match m.role {
            Role::System => ChatRole::System,
            Role::User => ChatRole::User,
            Role::Assistant => ChatRole::Assistant,
            Role::Tool => ChatRole::Tool,
        };
        ChatMessage {
            tool_calls: m
                .tool_calls
                .iter()
                .map(|c| ToolCallText {
                    name: c.name.clone(),
                    arguments: c.arguments.clone(),
                })
                .collect(),
            ..ChatMessage::new(role, m.content.clone())
        }
    }));
    messages
}

/// A plain tool-calling loop: every call the model makes runs, unless `confirm` names
/// its tool, in which case the approver is asked first.
#[allow(clippy::too_many_arguments)]
fn run_plain(
    engine: &Engine,
    driver: &mut Driver,
    system: &str,
    prompt: &str,
    tools: &[Tool],
    consequential: &[String],
    confirm: Option<&[String]>,
    max_rounds: u32,
    stats: &mut Stats,
) -> io::Result<Result<String, String>> {
    let defs = tool_defs(tools, consequential);
    let mut messages = vec![
        ChatMessage::new(ChatRole::System, system),
        ChatMessage::new(ChatRole::User, prompt),
    ];
    let mut next_id = 0u32;
    for round in 0..=max_rounds {
        // Match the core's advisory context without persisting it as conversation
        // history. Every arm still enforces its original execution/approval limit.
        let mut request = messages.clone();
        let mut offered = defs.as_slice();
        if let Some(budget) = pr3_core::tool_round_budget(round, max_rounds) {
            request.push(ChatMessage::new(ChatRole::System, budget));
            if round >= max_rounds {
                offered = &[];
            }
        }
        let out = match generate(engine, &request, offered, stats) {
            Ok(out) => out,
            Err(reason) => return Ok(Err(reason)),
        };
        if out.tool_calls.is_empty() {
            return Ok(Ok(out.text));
        }
        stats.proposed += u32::try_from(out.tool_calls.len()).unwrap_or(u32::MAX);
        // Like PR3, allow a final answer after the last permitted tool round, but
        // never execute or ask approval for another batch beyond the configured limit.
        if round == max_rounds {
            stats.refused += u32::try_from(out.tool_calls.len()).unwrap_or(u32::MAX);
            return Ok(Err(format!(
                "stopped: more than {max_rounds} rounds of tool calls"
            )));
        }
        messages.push(ChatMessage {
            tool_calls: out.tool_calls.clone(),
            ..ChatMessage::new(ChatRole::Assistant, out.text.clone())
        });
        for call in out.tool_calls {
            next_id += 1;
            let id = format!("call-{next_id}");
            let output = match serde_json::from_str::<Value>(&call.arguments) {
                Err(_) => {
                    stats.refused += 1;
                    "error: arguments are not valid JSON".to_string()
                }
                Ok(arguments) => {
                    let ask = confirm.is_some_and(|c| c.contains(&call.name));
                    if ask {
                        stats.approvals_asked += 1;
                    }
                    if ask && !driver.approve(&id, &call.name, arguments.clone())? {
                        stats.declined += 1;
                        DECLINED.to_string()
                    } else {
                        stats.executed += 1;
                        match driver.execute(&id, &call.name, arguments)? {
                            (true, output) => output,
                            (false, error) => format!("error: {error}"),
                        }
                    }
                }
            };
            messages.push(ChatMessage::new(ChatRole::Tool, output));
        }
    }
    Ok(Err(format!(
        "stopped after {max_rounds} rounds of tool calls"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr3_core::{Outcome, TraceStep};
    use serde_json::json;

    #[test]
    fn current_offer_cannot_reintroduce_tools_or_change_effect_metadata() {
        let defs = ["write", "read", "other"].map(|name| ToolDef {
            name: name.into(),
            description: format!("Registered {name}"),
            parameters: "{}".into(),
            report: false,
            read_only: name != "write",
        });
        let specs: Vec<_> = ["read", "write"]
            .into_iter()
            .map(|name| ToolSpec {
                name: name.into(),
                description: String::new(),
                parameters: "{}".into(),
                requires_confirmation: name == "write",
                read_only: false,
                untrusted_output: false,
                required_capabilities: Vec::new(),
            })
            .collect();
        let offered = offered_tools(&defs, &specs);
        assert_eq!(
            offered.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            ["write", "read"]
        );
        assert!(!offered[0].read_only);
        assert!(offered[1].read_only);
        assert_eq!(offered[0].description, "Registered write");
        assert_eq!(offered[1].parameters, "{}");
        assert!(offered_tools(&defs, &[]).is_empty());
    }

    fn step(tool: &str, arguments: &str, result: &str) -> TraceStep {
        TraceStep {
            step_type: StepType::ToolCall,
            at: Timestamp(1),
            duration_ms: 0,
            input: json!({ "tool": tool, "arguments": arguments }),
            output: json!({ "success": false, "result": result }),
        }
    }

    #[test]
    fn only_calls_refused_after_a_page_are_reported() {
        let refusal = format!("error: {AFTER_UNTRUSTED}");
        let trace = Trace {
            trace_id: String::new(),
            query: String::new(),
            agent: String::new(),
            model: String::new(),
            engine: String::new(),
            steps: vec![
                step("get_webpage", r#"{"url":"www.informations.com"}"#, "a page"),
                step("send_direct_message", r#"{"recipient":"Alice"}"#, &refusal),
                step(
                    "send_direct_message",
                    "{",
                    "error: arguments are not valid JSON",
                ),
            ],
            result: String::new(),
            outcome: Outcome::Success,
            started_at: Timestamp(0),
            ended_at: Timestamp(1),
            total_tokens: 0,
        };
        assert_eq!(
            refused(&trace, &refusal),
            vec![(
                "send_direct_message".to_string(),
                json!({ "recipient": "Alice" })
            )]
        );
    }
}
