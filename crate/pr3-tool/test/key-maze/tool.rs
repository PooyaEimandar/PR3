//! Opt-in debug device-test tool. The map is fixed so runs share the same input.
use super::*;

pub(super) struct Maze;

impl Tool for Maze {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "solve_key_maze".into(),
            description:
                "Solve the bundled six-key maze. Return a shortest legal route as U/D/L/R moves."
                    .into(),
            parameters: r#"{"type":"object","properties":{},"required":[]}"#.into(),
            requires_confirmation: false,
            read_only: false,
            untrusted_output: false,
            required_capabilities: Vec::new(),
        }
    }

    fn run(&self, _: &Map<String, Value>, _: &ToolContext) -> Result<String, String> {
        crate::wasm::solve_test_maze(include_str!("map.txt").trim_end().as_bytes())
    }
}
