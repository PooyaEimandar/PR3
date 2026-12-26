//! Built-in tools PR3 offers the model. None does network I/O of its own. The
//! calculator and clock only read; the memory tools write proposals the user can
//! review, never confirmed facts or deletions, so none needs the trusted confirmation
//! path (docs Sec. 4.4, Sec. 4.6). Tools run on the host; the core only sees their specs and
//! results. The exceptions are [`mail`], a sandbox connector for the trusted path, and
//! [`web`], which reads pages the user links through a fetcher the host supplies and
//! whose results are untrusted (docs RFC-002).

#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

pub mod calculator;
pub mod canvas;
pub mod clock;
pub mod documents;
#[cfg(all(feature = "wasm-maze-test", debug_assertions))]
#[path = "../test/key-maze/tool.rs"]
mod maze_test;
pub mod memory;
pub mod research;
pub mod research_scope;
mod wasm;
pub mod web;

use pr3_core::{SessionId, Timestamp, ToolSpec};
use serde_json::{Map, Value};

pub use crate::memory::{SharedMemory, memory_tools, notes_for};

/// What a tool may know about the moment it runs, supplied by the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolContext {
    pub now: Timestamp,
    /// The device's offset from UTC, in minutes (e.g. 210 for UTC+03:30).
    pub utc_offset_minutes: i32,
    pub session: SessionId,
    /// What the user said this turn: the source of anything a tool records.
    pub utterance: String,
    /// What the user wrote earlier in this task, oldest first, in their own words: never
    /// notes, replies or tool output.
    pub earlier: Vec<String>,
    /// Whether what the model reads holds text from outside the user's control, such as
    /// a web page (the core's `untrusted_calls`). A tool that records something on the
    /// user's behalf must not then take the model's words for the user's.
    pub read_untrusted: bool,
}

/// A tool's text and the origins supplied by its host, separately from that text.
/// Sources belong to this particular result, including errors and cache hits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub result: Result<String, String>,
    pub sources: Vec<String>,
}

impl From<Result<String, String>> for ToolOutput {
    fn from(result: Result<String, String>) -> Self {
        Self {
            result,
            sources: Vec::new(),
        }
    }
}

pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    /// Runs with already-validated arguments; `Err` is shown to the model as a failed
    /// call it can recover from.
    fn run(&self, arguments: &Map<String, Value>, ctx: &ToolContext) -> Result<String, String>;

    /// Runs with structured provenance, never inferred from model arguments or page text.
    fn run_with_sources(&self, arguments: &Map<String, Value>, ctx: &ToolContext) -> ToolOutput {
        self.run(arguments, ctx).into()
    }

    /// Only a tool with a safe cancellation point may abandon work. By
    /// default the host still receives the actual outcome of every action.
    fn run_cancellable(
        &self,
        arguments: &Map<String, Value>,
        ctx: &ToolContext,
        _stop: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) -> ToolOutput {
        self.run_with_sources(arguments, ctx)
    }
}

/// The tools every PR3 host offers.
pub fn builtin() -> Vec<Box<dyn Tool>> {
    vec![
        Box::new(Calculator),
        Box::new(Clock),
        Box::new(ParticleSimulation),
        Box::new(canvas::CanvasApp),
        #[cfg(all(feature = "wasm-maze-test", debug_assertions))]
        Box::new(maze_test::Maze),
    ]
}

pub struct Calculator;

impl Tool for Calculator {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "calculate".to_string(),
            description: "Evaluate an arithmetic expression exactly. Use it for any \
                          calculation instead of doing the math yourself."
                .to_string(),
            parameters: r#"{"type":"object","properties":{"expression":{"type":"string","description":"Arithmetic using + - * / % ^ and parentheses, e.g. 12*(3+4)"}},"required":["expression"]}"#.to_string(),
            requires_confirmation: false,
            read_only: true,
            untrusted_output: false,
            required_capabilities: Vec::new(),
        }
    }

    fn run(&self, arguments: &Map<String, Value>, _: &ToolContext) -> Result<String, String> {
        let expression = arguments
            .get("expression")
            .and_then(Value::as_str)
            .ok_or("missing 'expression'")?;
        wasm::calculate(expression)
    }
}

pub struct ParticleSimulation;

impl ParticleSimulation {
    pub const NAME: &str = "simulate_particles";

    /// Two requests with the same effective seed describe the same scene.
    pub fn seed(arguments: &Map<String, Value>) -> Result<u16, &'static str> {
        if arguments.keys().any(|k| k != "seed" && k != "play")
            || arguments.get("play").is_some_and(|v| !v.is_boolean())
        {
            return Err("expected an optional integer seed and boolean play");
        }
        match arguments.get("seed") {
            None => Ok(42),
            Some(value) => value
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or("seed must be an integer from 0 to 65535"),
        }
    }
}

impl Tool for ParticleSimulation {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: Self::NAME.into(),
            description: "Show an interactive particle simulation in chat. On success PR3 displays the returned scene with Play and Full screen controls. The seed selects three fixed orbital vortices. Set play to true only when asked to animate. The guest supplies starting conditions only. It does not compute forces, collisions or elapsed outcomes.".into(),
            parameters: r#"{"type":"object","properties":{"seed":{"type":"integer","description":"Scene seed from 0 to 65535 (default 42)"},"play":{"type":"boolean","description":"Start playback in the live chat card when requested"}}}"#.into(),
            requires_confirmation: false,
            read_only: false,
            untrusted_output: false,
            required_capabilities: Vec::new(),
        }
    }

    fn run(&self, arguments: &Map<String, Value>, _: &ToolContext) -> Result<String, String> {
        wasm::particle_scene(Self::seed(arguments)?)
    }
}

pub struct Clock;

impl Tool for Clock {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "get_time".to_string(),
            description: "Get the current local date, time and weekday. You do not know \
                          them otherwise: call this for any question about today, the date, \
                          the time or the day of the week."
                .to_string(),
            parameters: r#"{"type":"object","properties":{}}"#.to_string(),
            requires_confirmation: false,
            read_only: true,
            untrusted_output: false,
            required_capabilities: Vec::new(),
        }
    }

    fn run(&self, _: &Map<String, Value>, ctx: &ToolContext) -> Result<String, String> {
        Ok(clock::describe(ctx.now, ctx.utc_offset_minutes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_specs_are_accepted_by_the_core() {
        let mut core = pr3_core::Core::new(pr3_core::Config::default());
        for tool in builtin() {
            core.register_tool(tool.spec()).expect("valid spec");
        }
    }

    #[test]
    fn calculator_runs_with_validated_arguments() {
        let args: Map<String, Value> =
            serde_json::from_str(r#"{"expression":"1234*5678"}"#).expect("json");
        let ctx = ToolContext {
            now: Timestamp(0),
            utc_offset_minutes: 0,
            session: SessionId(1),
            utterance: String::new(),
            earlier: Vec::new(),
            read_untrusted: false,
        };
        assert_eq!(Calculator.run(&args, &ctx), Ok("7006652".to_string()));
    }
}
