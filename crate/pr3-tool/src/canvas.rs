//! A small interactive program the user asked for (a game, a toy, a visual demo), shown
//! and run in the chat. The model only names it and says what it should do: the host
//! writes the program in a separate pass with a budget sized for code, and the app runs
//! it in an isolated worker with no network, storage or app commands (docs Sec. 7.1).
//! This module holds what both sides check: the call's arguments, the program taken
//! from the writing pass, and the stored result.

use pr3_core::ToolSpec;
use serde_json::{Map, Value, json};

use crate::{Tool, ToolContext};

pub const NAME: &str = "create_canvas_app";
/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 60;
/// Longest description of what to build, in characters.
pub const MAX_REQUEST_CHARS: usize = 600;
/// Largest program, in bytes. A small game is 2 to 6 KiB.
pub const MAX_PROGRAM_BYTES: usize = 32 * 1024;

/// What the model asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub title: String,
    pub request: String,
}

/// Checks a call's arguments: a short title and what to build, nothing else.
pub fn request(arguments: &Map<String, Value>) -> Result<Request, &'static str> {
    if arguments.keys().any(|k| k != "title" && k != "request") {
        return Err("expected only a title and a request");
    }
    let text = |key: &str, max: usize| -> Result<String, &'static str> {
        let value = arguments
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or("give a title and say what to build in request")?;
        if value.chars().count() > max {
            return Err("the title or request is too long");
        }
        Ok(value.to_owned())
    };
    let title = text("title", MAX_TITLE_CHARS)?;
    if title.chars().any(char::is_control) {
        return Err("the title must be one line");
    }
    Ok(Request {
        title,
        request: text("request", MAX_REQUEST_CHARS)?,
    })
}

/// The JavaScript in a writing pass's answer. Models often wrap it in a Markdown fence
/// or a whole HTML page despite being asked not to: the fence's body and the page's
/// inline scripts are kept. An answer the token budget cut off is still returned; the
/// app reports its syntax error when it runs.
pub fn program(answer: &str) -> Result<String, &'static str> {
    let mut text = answer.replace("\r\n", "\n");
    if let Some(start) = text.find("```") {
        let after = &text[start + 3..];
        let body = after.find('\n').map_or("", |line| &after[line + 1..]);
        let end = body.find("```").unwrap_or(body.len());
        text = body[..end].to_owned();
    }
    // ASCII lowercasing keeps every byte offset, so they index `text` too.
    let lower = text.to_ascii_lowercase();
    if lower.contains("<script") {
        let mut scripts = String::new();
        let mut from = 0;
        while let Some(open) = lower[from..].find("<script") {
            let Some(close) = lower[from + open..].find('>') else {
                break;
            };
            let body = from + open + close + 1;
            let end = lower[body..]
                .find("</script")
                .map_or(lower.len(), |end| body + end);
            scripts.push_str(&text[body..end]);
            scripts.push('\n');
            from = end;
        }
        text = scripts;
    } else if lower.trim_start().starts_with('<') {
        return Err("the answer was a page without a script");
    }
    let code = text.trim();
    if code.is_empty() {
        return Err("the answer held no program");
    }
    if code.len() > MAX_PROGRAM_BYTES {
        return Err("the program is larger than 32 KiB");
    }
    Ok(code.to_owned())
}

/// The stored result the app shows and runs, also after a restart.
pub fn output(title: &str, code: &str) -> String {
    json!({"version": 1, "title": title, "code": code}).to_string()
}

/// A stored result, checked again: the app runs only what this accepts.
pub fn parse(output: &str) -> Option<(String, String)> {
    let value: Value = serde_json::from_str(output).ok()?;
    if value["version"] != 1 {
        return None;
    }
    let title = value["title"].as_str()?;
    let code = value["code"].as_str()?;
    (!title.is_empty()
        && title.chars().count() <= MAX_TITLE_CHARS
        && !code.trim().is_empty()
        && code.len() <= MAX_PROGRAM_BYTES)
        .then(|| (title.to_owned(), code.to_owned()))
}

/// What the model is told of a program it asked for, in place of the code, which
/// would fill its context.
pub fn note(title: &str, code: &str) -> String {
    let lines = code.lines().count();
    format!(
        "\"{title}\" ({lines} lines of JavaScript) is shown in the chat, running isolated from the network and the user's data. The user can use it now."
    )
}

pub struct CanvasApp;

impl Tool for CanvasApp {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: NAME.into(),
            description: "Build a small interactive program in the chat when the user asks you to make, build or create a game, toy, drawing, animation or visual demo, such as tic-tac-toe, snake, a clock or bouncing balls, or to change the one you built. Give a short title and say in request exactly what to build or change, with the user's rules. PR3 writes the program and runs it in the chat, isolated from the network and the user's data. For a particle field, use simulate_particles instead.".into(),
            parameters: r#"{"type":"object","properties":{"title":{"type":"string","description":"Short name, such as Tic-tac-toe"},"request":{"type":"string","description":"What to build or change, with any rules the user gave"}},"required":["title","request"]}"#.into(),
            requires_confirmation: false,
            read_only: false,
            untrusted_output: false,
            required_capabilities: Vec::new(),
        }
    }

    /// The app host writes the program; a host without a model to write it cannot.
    fn run(&self, arguments: &Map<String, Value>, _: &ToolContext) -> Result<String, String> {
        request(arguments)?;
        Err("this host cannot write programs".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn a_request_needs_a_one_line_title_and_what_to_build() {
        let ok = request(&args(
            json!({"title": " Tic-tac-toe ", "request": "Two players"}),
        ));
        assert_eq!(
            ok,
            Ok(Request {
                title: "Tic-tac-toe".into(),
                request: "Two players".into()
            })
        );
        for bad in [
            json!({"title": "Tic-tac-toe"}),
            json!({"title": "", "request": "x"}),
            json!({"title": "a\nb", "request": "x"}),
            json!({"title": "x".repeat(61), "request": "x"}),
            json!({"title": "x", "request": "x".repeat(601)}),
            json!({"title": "x", "request": "x", "code": "alert(1)"}),
            json!({"title": 1, "request": "x"}),
        ] {
            assert!(request(&args(bad.clone())).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_program_is_taken_from_a_fence_or_a_page() {
        assert_eq!(program("  const a = 1;\r\n").unwrap(), "const a = 1;");
        assert_eq!(
            program("Here it is:\n```javascript\nconst a = 1;\n```\nEnjoy!").unwrap(),
            "const a = 1;"
        );
        // Cut off by the token budget: the rest of the fence.
        assert_eq!(
            program("```js\nlet b = 2;\nfor (").unwrap(),
            "let b = 2;\nfor ("
        );
        let page = "<!DOCTYPE html><html><body><canvas id=c></canvas>\
            <script src=\"x.js\"></script><SCRIPT type=module>draw();</SCRIPT>\
            <script>let ü = 1;</script></body></html>";
        assert_eq!(program(page).unwrap(), "draw();\nlet ü = 1;");
        assert!(program("<html><body>No script</body></html>").is_err());
        assert!(program("```\n```").is_err());
        assert!(program(&"x".repeat(MAX_PROGRAM_BYTES + 1)).is_err());
    }

    #[test]
    fn a_stored_result_round_trips_and_nothing_else_parses() {
        let stored = output("Snake", "draw();");
        assert_eq!(parse(&stored), Some(("Snake".into(), "draw();".into())));
        for bad in [
            json!({"version": 2, "title": "Snake", "code": "draw();"}),
            json!({"version": 1, "title": "", "code": "draw();"}),
            json!({"version": 1, "title": "Snake", "code": "  "}),
            json!({"version": 1, "title": "Snake"}),
        ] {
            assert_eq!(parse(&bad.to_string()), None, "{bad}");
        }
        assert_eq!(parse("not json"), None);
    }

    #[test]
    fn the_model_is_told_of_the_program_not_given_it() {
        let note = note("Snake", "a();\nb();\n");
        assert!(note.contains("\"Snake\" (2 lines"));
        assert!(!note.contains("a();"));
    }
}
