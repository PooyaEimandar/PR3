//! The core's agent loop under arbitrary model replies, tool calls and tool results.
//! It never panics, runs only registered tools with arguments that fit their schema,
//! and never runs a consequential tool directly: those reach the host only as
//! proposals, for the trusted confirmation path, and never once the turn has read
//! untrusted text (docs RFC-002). No call runs twice in a turn, except a read after an
//! action that may have changed what it reads. All of it holds when the session's limits
//! change in the middle of the turn, as deep work changes them. A tool that waits for an
//! ability (docs RFC-004) runs only in a turn whose ability lists it, was agreed to all it
//! needs and is still allowed all of it, and that turn runs no tool the ability leaves out.
//! The host is asked for all that a turn waits for: once every action is answered, more
//! come or the turn is over, and only then is its trace there.

#![no_main]

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use pr3_core::{
    Ability, Action, Config, Core, GenerationInfo, Input, Permissions, ProposedToolCall, SessionId,
    Timestamp, ToolSpec,
};
use serde_json::{Map, Value};

#[derive(Arbitrary, Debug)]
struct Turn {
    ability: Option<Kit>,
    utterance: String,
    notes: Vec<String>,
    rounds: Vec<Round>,
}

/// An ability the turn may use: some of the tools, and any permissions.
#[derive(Arbitrary, Debug)]
struct Kit {
    lookup: bool,
    send: bool,
    build: bool,
    agreed: [bool; 3],
    allowed: [bool; 3],
}

impl Kit {
    fn tools(&self) -> Vec<&'static str> {
        [(self.lookup, LOOKUP), (self.send, SEND), (self.build, BUILD)]
            .into_iter()
            .filter_map(|(listed, name)| listed.then_some(name))
            .collect()
    }
}

fn permissions([read, write, run]: [bool; 3]) -> Permissions {
    Permissions {
        workspace_read: read,
        workspace_write: write,
        program_run: run,
    }
}

#[derive(Arbitrary, Debug)]
struct Round {
    content: String,
    calls: Vec<Call>,
    outcomes: Vec<(bool, String)>,
    model_fails: bool,
    limits: Option<Limits>,
}

/// Limits a round may give the session, none of them larger than a real one.
#[derive(Arbitrary, Debug)]
struct Limits {
    none: bool,
    input: u16,
    history: u8,
    rounds: u8,
    per_round: u8,
    arguments: u16,
    output: u16,
    tokens: u8,
}

impl Limits {
    fn config(&self) -> Option<Config> {
        (!self.none).then(|| Config {
            max_input_bytes: self.input.into(),
            max_history: self.history.into(),
            max_tool_rounds: self.rounds.into(),
            max_tool_calls_per_round: self.per_round.into(),
            max_tool_args_bytes: self.arguments.into(),
            max_tool_output_bytes: self.output.into(),
            max_turn_tokens: self.tokens.into(),
            ..Config::default()
        })
    }
}

#[derive(Arbitrary, Debug)]
struct Call {
    /// Which tool: one of the registered ones, or `name` itself.
    tool: u8,
    name: String,
    arguments: Arguments,
}

/// A call's arguments: any text, or a tool's own shape with any values, so that rounds
/// with valid calls to both tools, as a read beside a send, are common.
#[derive(Arbitrary, Debug)]
enum Arguments {
    Text(String),
    Lookup { query: String, limit: Option<i64> },
    Send { to: String, body: String },
}

impl Arguments {
    fn text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Lookup { query, limit } => {
                let mut arguments = Map::new();
                arguments.insert("query".to_string(), Value::from(query.as_str()));
                if let Some(limit) = limit {
                    arguments.insert("limit".to_string(), Value::from(*limit));
                }
                Value::Object(arguments).to_string()
            }
            Self::Send { to, body } => {
                let mut arguments = Map::new();
                arguments.insert("to".to_string(), Value::from(to.as_str()));
                arguments.insert("body".to_string(), Value::from(body.as_str()));
                Value::Object(arguments).to_string()
            }
        }
    }
}

const LOOKUP: &str = "lookup";
const SEND: &str = "send_mail";
/// Waits for an ability, and needs to write and to run programs.
const BUILD: &str = "build";

fn tools() -> [ToolSpec; 2] {
    // The plain tool's results are untrusted, like a web page's.
    let spec = |name: &str, parameters: &str, consequential: bool| ToolSpec {
        name: name.to_string(),
        description: String::new(),
        parameters: parameters.to_string(),
        requires_confirmation: consequential,
        read_only: !consequential,
        untrusted_output: !consequential,
        required_capabilities: Vec::new(),
    };
    [
        spec(
            LOOKUP,
            r#"{"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"required":["query"]}"#,
            false,
        ),
        spec(
            SEND,
            r#"{"type":"object","properties":{"to":{"type":"string"},"body":{"type":"string"}},"required":["to","body"]}"#,
            true,
        ),
    ]
}

fuzz_target!(|turn: Turn| {
    let mut core = Core::new(Config {
        max_input_bytes: 4096,
        max_tool_args_bytes: 512,
        max_tool_output_bytes: 512,
        ..Config::default()
    });
    for spec in tools() {
        core.register_tool(spec).unwrap();
    }
    core.register_ability_tool(ToolSpec {
        name: BUILD.to_string(),
        description: String::new(),
        parameters: r#"{"type":"object","properties":{"query":{"type":"string"},"limit":{"type":"integer"}},"required":["query"]}"#.to_string(),
        requires_confirmation: false,
        read_only: false,
        untrusted_output: false,
        required_capabilities: vec!["workspace.write".to_string(), "program.run".to_string()],
    })
    .unwrap();
    let session = SessionId(1);
    // The tools this turn may run at all.
    let mut may_run = vec![LOOKUP, SEND];
    if let Some(kit) = &turn.ability {
        let tools = kit.tools();
        let used = core.use_ability(
            session,
            Some(&Ability {
                tools: &tools,
                agreed: permissions(kit.agreed),
                allowed: permissions(kit.allowed),
            }),
        );
        let [_, write, run] = [0, 1, 2].map(|i| kit.agreed[i] && kit.allowed[i]);
        // The lookup brings in outside text, which an ability may not list.
        let fine = !tools.is_empty() && !kit.lookup && (!kit.build || (write && run));
        assert_eq!(used.is_ok(), fine, "{kit:?}: {used:?}");
        if used.is_ok() {
            may_run = tools;
        }
    }
    let mut clock = 1u64;
    let utterance = Input::Utterance {
        session,
        content: turn.utterance,
        notes: turn.notes,
        at: Timestamp(clock),
    };
    let Ok(mut pending) = core.step(utterance) else {
        return;
    };
    // Whether the turn has had any lookup result, including an untrusted error.
    let mut read = false;
    // The turn's actions, and its lookups since the last of them.
    let (mut sent, mut looked_up) = (Vec::new(), Vec::new());
    for round in turn.rounds {
        if let Some(limits) = &round.limits {
            core.set_limits(session, limits.config());
        }
        let mut next = Vec::new();
        let mut outcomes = round.outcomes.iter();
        for action in pending {
            check(&action, &may_run);
            match &action {
                Action::Propose(call) => {
                    assert!(!sent.contains(&call.arguments), "an action ran twice");
                    sent.push(call.arguments.clone());
                    looked_up.clear();
                }
                Action::CallTool(call) => {
                    assert!(
                        !looked_up.contains(&call.arguments),
                        "a lookup ran again with nothing changed"
                    );
                    looked_up.push(call.arguments.clone());
                }
                _ => {}
            }
            clock += 1;
            let at = Timestamp(clock);
            let mut reads = false;
            let input = match action {
                Action::Infer(request) if round.model_fails => Input::ModelFailed {
                    request: request.id,
                    reason: "the model went away".to_string(),
                    at,
                },
                Action::Infer(request) => Input::ModelOutput {
                    request: request.id,
                    content: round.content.clone(),
                    tool_calls: round
                        .calls
                        .iter()
                        .map(|c| ProposedToolCall {
                            name: match c.tool % 4 {
                                0 => LOOKUP.to_string(),
                                1 => SEND.to_string(),
                                2 => BUILD.to_string(),
                                _ => c.name.clone(),
                            },
                            arguments: c.arguments.text(),
                        })
                        .collect(),
                    info: GenerationInfo {
                        completion_tokens: 50,
                        ..GenerationInfo::default()
                    },
                    at,
                },
                Action::CallTool(call) | Action::Propose(call) => {
                    let (success, output) =
                        outcomes.next().cloned().unwrap_or((true, String::new()));
                    reads = call.name == LOOKUP;
                    Input::ToolOutcome {
                        sources: Vec::new(),
                        call_id: call.id,
                        success,
                        output,
                        at,
                    }
                }
                _ => continue,
            };
            if let Ok(actions) = core.step(input) {
                let proposes = actions.iter().any(|a| matches!(a, Action::Propose(_)));
                let reading = actions
                    .iter()
                    .any(|a| matches!(a, Action::CallTool(c) if c.name == LOOKUP));
                assert!(
                    !read || !proposes,
                    "a consequential call was proposed after an untrusted read"
                );
                assert!(
                    !(reading && proposes),
                    "a consequential call was proposed beside an untrusted read"
                );
                next.extend(actions);
            }
            read |= reads;
            let ended = !core.in_turn(session);
            assert_eq!(core.finished_trace(session).is_some(), ended);
        }
        if next.is_empty() {
            assert!(!core.in_turn(session), "the turn waits for what no action asked for");
            return;
        }
        pending = next;
    }
    for action in &pending {
        check(action, &may_run);
    }
});

/// What the core lets through: the right path for each tool, and arguments that fit
/// the tool's schema exactly.
fn check(action: &Action, may_run: &[&str]) {
    if let Action::Infer(request) = action {
        for tool in &request.tools {
            assert!(may_run.contains(&tool.name.as_str()), "{} is offered", tool.name);
        }
    }
    let (call, allowed): (_, &[(&str, bool)]) = match action {
        Action::CallTool(call) => {
            assert_ne!(call.name, SEND, "the consequential tool runs directly");
            (call, &[("query", true), ("limit", false)])
        }
        Action::Propose(call) => {
            assert_eq!(call.name, SEND, "only the consequential tool is proposed");
            (call, &[("to", true), ("body", true)])
        }
        _ => return,
    };
    assert!(may_run.contains(&call.name.as_str()), "{} runs", call.name);
    let arguments: Map<String, Value> =
        serde_json::from_str(&call.arguments).expect("validated arguments are a JSON object");
    for key in arguments.keys() {
        assert!(
            allowed.iter().any(|(k, _)| k == key),
            "unexpected argument {key}"
        );
    }
    for (key, required) in allowed {
        match arguments.get(*key) {
            Some(Value::String(_)) => {}
            Some(Value::Number(n)) if *key == "limit" => assert!(n.is_i64() || n.is_u64()),
            None => assert!(!required, "missing required argument {key}"),
            Some(other) => panic!("argument {key} has the wrong type: {other}"),
        }
    }
}
