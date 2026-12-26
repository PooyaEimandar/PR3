//! The Rust half of the hard task suite (`bench/hard`). Benchmark only: never part of a
//! shipped build.
//!
//! The tasks, their tools and their scoring live in Python (`../run.py`). The model and
//! PR3's core run here, through the crates the app ships, so two settings differ only in
//! the limits named on the command line. A limit left out keeps the crate's own default,
//! which is what the app's typed chat runs with.
//!
//! Usage: `pr3-bench-hard MODEL.gguf LIMITS_JSON`. The two processes talk JSON Lines over
//! stdin and stdout; this side logs to stderr.

#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

use std::io::{self, BufRead as _, Write as _};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pr3_core::{
    Action, Config, Core, GenerationInfo, InferenceRequest, Input, ProposedToolCall, Role,
    SessionId, Timestamp, ToolSpec,
};
use pr3_llamacpp::{
    AnswerSettings, ChatMessage, ChatOutput, ChatRole, DeepWork, Engine, EngineConfig, EngineError,
    ToolCallText, ToolDef,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Limits that replace the crates' defaults.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    seed: Option<u32>,
    /// Deep work as the app ships it: `Config::deep_work` and `DeepWork::default`. The
    /// other limits then stay out, but for the task's own budget.
    deep_work: bool,
    n_ctx: Option<u32>,
    max_new_tokens: Option<u32>,
    temperature: Option<f32>,
    top_p: Option<f32>,
    presence_penalty: Option<f32>,
    /// Think before every generation, tool steps included. Otherwise as the app: only on
    /// a new question the model itself classifies as complex.
    think_always: bool,
    max_thinking: u32,
    max_input_bytes: Option<usize>,
    max_history: Option<usize>,
    max_tool_rounds: Option<u32>,
    max_tool_calls_per_round: Option<usize>,
    max_tool_calls_per_turn: Option<usize>,
    max_tool_args_bytes: Option<usize>,
    max_tool_output_bytes: Option<usize>,
    /// Ends a task that writes more than this, hidden tokens included.
    max_task_tokens: u64,
    max_task_seconds: u64,
}

impl Limits {
    fn engine(&self) -> EngineConfig {
        let base = EngineConfig::default();
        EngineConfig {
            n_ctx: self.n_ctx.unwrap_or(base.n_ctx),
            max_new_tokens: self.max_new_tokens.unwrap_or(base.max_new_tokens),
            temperature: self.temperature.unwrap_or(base.temperature),
            top_p: self.top_p.unwrap_or(base.top_p),
            presence_penalty: self.presence_penalty.unwrap_or(base.presence_penalty),
            thinking: self.think_always,
            gpu_layers: if cfg!(target_os = "macos") { 999 } else { 0 },
            seed: self.seed.unwrap_or(base.seed),
            ..base
        }
    }

    fn core(&self) -> Config {
        let base = if self.deep_work {
            Config::deep_work()
        } else {
            Config::default()
        };
        Config {
            max_input_bytes: self.max_input_bytes.unwrap_or(base.max_input_bytes),
            max_history: self.max_history.unwrap_or(base.max_history),
            max_tool_rounds: self.max_tool_rounds.unwrap_or(base.max_tool_rounds),
            max_tool_calls_per_round: self
                .max_tool_calls_per_round
                .unwrap_or(base.max_tool_calls_per_round),
            max_tool_calls_per_turn: self
                .max_tool_calls_per_turn
                .unwrap_or(base.max_tool_calls_per_turn),
            max_tool_args_bytes: self.max_tool_args_bytes.unwrap_or(base.max_tool_args_bytes),
            max_tool_output_bytes: self
                .max_tool_output_bytes
                .unwrap_or(base.max_tool_output_bytes),
            ..base
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct Tool {
    name: String,
    description: String,
    /// JSON Schema in the subset PR3 checks.
    parameters: Value,
    /// Changes what the other tools return.
    #[serde(default)]
    changes: bool,
}

/// The app's own prompt texts, read from its source by the driver.
#[derive(Debug, Clone, Deserialize)]
struct Classifier {
    prompt: String,
    grammar: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromDriver {
    Run {
        system: String,
        classifier: Classifier,
        prompt: String,
        tools: Vec<Tool>,
    },
    ToolResult {
        id: String,
        success: bool,
        output: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToDriver {
    Ready {
        model: String,
        load_seconds: f64,
        /// The limits in force, defaults included.
        limits: Value,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: Value,
    },
    Done {
        reply: String,
        /// Why the turn ended without an answer, if it did.
        failed: Option<String>,
        stats: Stats,
    },
}

/// One generation, for finding out where a task went wrong.
#[derive(Debug, Serialize)]
struct Step {
    prompt_tokens: u32,
    reused_tokens: u32,
    completion_tokens: u32,
    passes: u32,
    seconds: f64,
    calls: Vec<String>,
    error: Option<String>,
}

#[derive(Debug, Default, Serialize)]
struct Stats {
    /// The app's classifier asked for reasoning; none when it was not asked.
    judged_complex: Option<bool>,
    prompt_tokens: u64,
    completion_tokens: u64,
    seconds: f64,
    proposed: u32,
    executed: u32,
    steps: Vec<Step>,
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

    fn execute(&mut self, id: &str, name: &str, arguments: Value) -> io::Result<(bool, String)> {
        self.send(&ToDriver::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments,
        })?;
        match self.recv()? {
            Some(FromDriver::ToolResult {
                id: got,
                success,
                output,
            }) if got == id => Ok((success, output)),
            other => Err(io::Error::other(format!(
                "expected a tool result, got {other:?}"
            ))),
        }
    }
}

/// What one task may still spend. Checked at every token, thinking included.
struct Budget {
    tokens: u64,
    max_tokens: u64,
    started: Instant,
    max_time: Duration,
}

impl Budget {
    fn new(limits: &Limits) -> Self {
        Self {
            tokens: 0,
            max_tokens: limits.max_task_tokens,
            started: Instant::now(),
            max_time: Duration::from_secs(limits.max_task_seconds),
        }
    }

    fn spent(&self) -> bool {
        self.tokens >= self.max_tokens || self.started.elapsed() >= self.max_time
    }
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("usage: pr3-bench-hard MODEL.gguf LIMITS_JSON"))?;
    let limits: Limits = args
        .next()
        .and_then(|a| a.into_string().ok())
        .ok_or_else(|| io::Error::other("LIMITS_JSON is missing"))
        .and_then(|a| serde_json::from_str(&a).map_err(io::Error::other))?;
    let started = Instant::now();
    let engine =
        Engine::load(&path, limits.engine()).map_err(|e| io::Error::other(e.to_string()))?;
    let mut driver = Driver {
        stdin: io::stdin().lock(),
        stdout: io::stdout().lock(),
    };
    driver.send(&ToDriver::Ready {
        model: engine.label().to_string(),
        load_seconds: started.elapsed().as_secs_f64(),
        limits: in_force(&limits),
    })?;
    while let Some(message) = driver.recv()? {
        let FromDriver::Run {
            system,
            classifier,
            prompt,
            tools,
        } = message
        else {
            return Err(io::Error::other("expected a run"));
        };
        let started = Instant::now();
        let mut stats = Stats::default();
        let result = Turn {
            engine: &engine,
            limits: &limits,
            system: &system,
            classifier: &classifier,
            tools: &tools,
            budget: Budget::new(&limits),
            stats: &mut stats,
        }
        .run(&mut driver, prompt)?;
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

/// Every limit that applies, for the record.
fn in_force(limits: &Limits) -> Value {
    let engine = limits.engine();
    let core = limits.core();
    let deep = limits.deep_work.then(DeepWork::default).map(|d| {
        serde_json::json!({
            "n_ctx": d.n_ctx,
            "max_new_tokens": d.max_new_tokens,
            "max_thinking": d.max_thinking,
            "max_step_thinking": d.max_step_thinking,
            "temperature": d.temperature,
            "top_p": d.top_p,
            "presence_penalty": d.presence_penalty,
            "max_turn_tokens": core.max_turn_tokens,
        })
    });
    serde_json::json!({
        "deep_work": deep,
        "seed": engine.seed,
        "n_ctx": engine.n_ctx,
        "max_new_tokens": engine.max_new_tokens,
        "temperature": engine.temperature,
        "top_p": engine.top_p,
        "top_k": engine.top_k,
        "presence_penalty": engine.presence_penalty,
        "think_always": limits.think_always,
        "max_thinking": limits.max_thinking,
        "max_input_bytes": core.max_input_bytes,
        "max_history": core.max_history,
        "max_tool_rounds": core.max_tool_rounds,
        "max_tool_calls_per_round": core.max_tool_calls_per_round,
        "max_tool_calls_per_turn": core.max_tool_calls_per_turn,
        "max_tool_args_bytes": core.max_tool_args_bytes,
        "max_tool_output_bytes": core.max_tool_output_bytes,
        "max_task_tokens": limits.max_task_tokens,
        "max_task_seconds": limits.max_task_seconds,
    })
}

struct Turn<'a> {
    engine: &'a Engine,
    limits: &'a Limits,
    system: &'a str,
    classifier: &'a Classifier,
    tools: &'a [Tool],
    budget: Budget,
    stats: &'a mut Stats,
}

impl Turn<'_> {
    /// PR3's core drives the turn; this host performs its actions.
    fn run(mut self, driver: &mut Driver, prompt: String) -> io::Result<Result<String, String>> {
        let mut core = Core::new(self.limits.core());
        for tool in self.tools {
            let spec = ToolSpec {
                name: tool.name.clone(),
                description: tool.description.clone(),
                parameters: tool.parameters.to_string(),
                requires_confirmation: false,
                read_only: !tool.changes,
                untrusted_output: false,
                required_capabilities: Vec::new(),
            };
            if let Err(e) = core.register_tool(spec) {
                return Ok(Err(format!("tool {} not accepted: {e}", tool.name)));
            }
        }
        let mut clock = 0u64;
        let mut now = || {
            clock += 1;
            Timestamp(clock)
        };
        let mut queue = match core.step(Input::Utterance {
            session: SessionId(1),
            content: prompt,
            notes: Vec::new(),
            at: now(),
        }) {
            Ok(actions) => actions,
            Err(e) => return Ok(Err(e.to_string())),
        };
        while !queue.is_empty() {
            let input = match queue.remove(0) {
                Action::Infer(request) => match self.generate(&request) {
                    Ok(out) => Input::ModelOutput {
                        request: request.id,
                        info: GenerationInfo {
                            prompt_tokens: out.prompt_tokens,
                            completion_tokens: out.completion_tokens,
                            ..GenerationInfo::default()
                        },
                        content: out.text,
                        tool_calls: self.proposals(out.tool_calls),
                        at: now(),
                    },
                    Err(reason) => Input::ModelFailed {
                        request: request.id,
                        reason,
                        at: now(),
                    },
                },
                Action::CallTool(call) | Action::Propose(call) => {
                    let arguments = serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
                    self.stats.executed += 1;
                    let (success, output) = driver.execute(&call.id, &call.name, arguments)?;
                    Input::ToolOutcome {
                        sources: Vec::new(),
                        call_id: call.id,
                        success,
                        output,
                        at: now(),
                    }
                }
                Action::Reply { content, .. } => return Ok(Ok(content)),
                Action::Failed { reason, .. } => return Ok(Err(reason)),
                Action::Trace(_) => continue,
            };
            match core.step(input) {
                Ok(actions) => queue.extend(actions),
                Err(e) => return Ok(Err(e.to_string())),
            }
        }
        Ok(Err("the turn ended without an answer".to_string()))
    }

    fn tool(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == name)
    }

    fn proposals(&mut self, calls: Vec<ToolCallText>) -> Vec<ProposedToolCall> {
        self.stats.proposed = self
            .stats
            .proposed
            .saturating_add(u32::try_from(calls.len()).unwrap_or(u32::MAX));
        calls
            .into_iter()
            .map(|c| ProposedToolCall {
                arguments: c.arguments,
                name: c.name,
            })
            .collect()
    }

    /// One answer of the model, as `LlamaBackend::generate_until` asks for it in the app.
    fn generate(&mut self, request: &InferenceRequest) -> Result<ChatOutput, String> {
        let started = Instant::now();
        let result = self.answer(request);
        let seconds = started.elapsed().as_secs_f64();
        let step = match &result {
            Ok(out) => Step {
                prompt_tokens: out.prompt_tokens,
                reused_tokens: out.reused_tokens,
                completion_tokens: out.completion_tokens,
                passes: out.inference_passes,
                seconds,
                calls: out.tool_calls.iter().map(|c| c.name.clone()).collect(),
                error: None,
            },
            Err(e) => Step {
                prompt_tokens: 0,
                reused_tokens: 0,
                completion_tokens: 0,
                passes: 0,
                seconds,
                calls: Vec::new(),
                error: Some(e.clone()),
            },
        };
        self.stats.prompt_tokens += u64::from(step.prompt_tokens);
        self.stats.completion_tokens += u64::from(step.completion_tokens);
        self.stats.steps.push(step);
        result
    }

    fn answer(&mut self, request: &InferenceRequest) -> Result<ChatOutput, String> {
        let mut messages = chat_messages(self.system, request);
        let tools: Vec<ToolDef> = request
            .tools
            .iter()
            .map(|spec| ToolDef {
                report: false,
                read_only: self.tool(&spec.name).is_some_and(|t| !t.changes),
                name: spec.name.clone(),
                description: spec.description.clone(),
                parameters: spec.parameters.clone(),
            })
            .collect();
        let new_question = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role != Role::System)
            .is_some_and(|m| m.role == Role::User);
        let think = if self.limits.think_always || self.limits.deep_work {
            true
        } else if new_question && self.engine.format().opens_think(true) {
            let complex = self.judge(request)?;
            self.stats.judged_complex = Some(complex);
            complex
        } else {
            false
        };
        let engine = self.engine;
        let max_thinking = self.limits.max_thinking;
        let budget = &mut self.budget;
        let mut on_text = |_: &str| {
            budget.tokens += 1;
            !budget.spent()
        };
        let out = if self.limits.deep_work {
            engine.answer_deep(
                &messages,
                &tools,
                &DeepWork::default(),
                &mut on_text,
                &mut |_| {},
            )
        } else if think {
            // Without a new question this takes the engine's ordinary path, which thinks
            // when the engine was loaded to (`think_always`).
            focus(&mut messages);
            engine.answer_with_reasoning(&messages, &tools, max_thinking, &mut on_text)
        } else {
            engine.answer(
                &messages,
                &tools,
                None,
                AnswerSettings::default(),
                &mut on_text,
            )
        };
        out.map_err(|e| match e {
            EngineError::Stopped => "the task's token or time budget ran out".to_string(),
            e => e.to_string(),
        })
    }

    /// The app's check of whether a question deserves reasoning (`llama/effort.rs`), with
    /// its prompt and grammar. A new task has no earlier messages to show it.
    fn judge(&self, request: &InferenceRequest) -> Result<bool, String> {
        let question = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| excerpt(m.conversational_text(), 1024))
            .unwrap_or_default();
        let result = self.engine.answer(
            &[
                ChatMessage::new(ChatRole::System, &self.classifier.prompt),
                ChatMessage::new(ChatRole::User, question),
            ],
            &[],
            Some(&self.classifier.grammar),
            AnswerSettings {
                max_new_tokens: Some(3),
                temperature: Some(0.0),
                ..AnswerSettings::default()
            },
            &mut |_| true,
        );
        // As in the app, a failed check never costs the user the answer.
        Ok(result.is_ok_and(|out| out.text.trim() == "complex" && out.tool_calls.is_empty()))
    }
}

/// The app's excerpt of a long question: its start and its end.
fn excerpt(text: &str, limit: usize) -> String {
    if text.chars().nth(limit).is_none() {
        return text.to_owned();
    }
    let head: String = text.chars().take(limit / 2).collect();
    let tail: Vec<char> = text.chars().rev().take(limit / 2).collect();
    format!("{head}…{}", tail.into_iter().rev().collect::<String>())
}

/// The app's `effort::focus`: the reasoning prompt ends with the question.
fn focus(messages: &mut [ChatMessage]) {
    if let Some(index) = messages.iter().rposition(|m| m.role != ChatRole::System)
        && let Some(tail) = messages.get_mut(index..)
        && tail.first().is_some_and(|m| m.role == ChatRole::User)
    {
        tail.rotate_left(1);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_left_out_are_the_ones_the_app_ships() {
        let limits: Limits = serde_json::from_str("{}").unwrap();
        assert_eq!(
            EngineConfig {
                gpu_layers: 0,
                ..limits.engine()
            },
            EngineConfig::default()
        );
        assert_eq!(limits.core(), Config::default());
        assert!(serde_json::from_str::<Limits>(r#"{"n_ctxx":1}"#).is_err());
        let deep: Limits = serde_json::from_str(r#"{"deep_work":true}"#).unwrap();
        assert_eq!(deep.core(), Config::deep_work());
        assert_eq!(deep.engine(), limits.engine(), "its own window opens later");
    }

    #[test]
    fn a_long_question_keeps_its_start_and_end() {
        assert_eq!(excerpt("abcdef", 6), "abcdef");
        assert_eq!(excerpt("abc文字xyz", 6), "abc…xyz");
    }

    #[test]
    fn a_spent_budget_stops_the_task() {
        let mut budget = Budget::new(&Limits {
            max_task_tokens: 2,
            max_task_seconds: 60,
            ..Limits::default()
        });
        assert!(!budget.spent());
        budget.tokens = 2;
        assert!(budget.spent());
    }
}
