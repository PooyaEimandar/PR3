//! The Programming ability's own tools for the hard suite: `pr3-bench-project FOLDER`.
//! It works on FOLDER/mine as the app works on a folder the user chose, with the same copy,
//! the same tools and the same box. JSON Lines over stdin and stdout: the tools first, then
//! one answer for each call. `{"apply":true}` writes the changes to FOLDER/mine.

#![cfg_attr(test, allow(clippy::disallowed_macros))]

use std::io::{self, BufRead as _, Write as _};
use std::path::PathBuf;
use std::sync::Arc;

use pr3_core::{SessionId, Timestamp};
use pr3_tool::ToolContext;
use pr3_workspace::Workspaces;
use serde::Deserialize;
use serde_json::{Map, Value, json};

#[derive(Deserialize)]
#[serde(untagged)]
enum Request {
    Call {
        name: String,
        arguments: Map<String, Value>,
    },
    Apply {
        apply: bool,
    },
}

fn main() -> io::Result<()> {
    let folder = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("usage: pr3-bench-project FOLDER"))?;
    let spaces = Arc::new(Workspaces::new(
        &folder.join("copies"),
        &folder.join("caches"),
    ));
    let project = spaces
        .choose(Some(1), &folder.join("mine"))
        .map_err(io::Error::other)?;
    let tools = pr3_workspace::tools(&spaces);
    let mut out = io::stdout().lock();
    let mut say = |value: Value| writeln!(out, "{value}").and_then(|()| out.flush());
    let listed: Vec<Value> = tools
        .iter()
        .map(|t| t.spec())
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "parameters": serde_json::from_str::<Value>(&s.parameters).unwrap_or_default(),
                "changes": !s.read_only,
            })
        })
        .collect();
    say(json!({ "tools": listed }))?;
    let context = ToolContext {
        now: Timestamp(0),
        utc_offset_minutes: 0,
        session: SessionId(1),
        utterance: String::new(),
        earlier: Vec::new(),
        read_untrusted: false,
    };
    for line in io::stdin().lock().lines() {
        let result = match serde_json::from_str(&line?).map_err(io::Error::other)? {
            Request::Apply { apply: false } => Ok(String::new()),
            Request::Apply { apply: true } => project.apply().map(|n| format!("{n} files")),
            Request::Call { name, arguments } => tools
                .iter()
                .find(|t| t.spec().name == name)
                .ok_or_else(|| format!("there is no tool {name}"))
                .and_then(|t| t.run(&arguments, &context)),
        };
        let (success, output) = match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        say(json!({ "success": success, "output": output }))?;
    }
    Ok(())
}
