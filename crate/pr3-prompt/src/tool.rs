//! Tool calling in the prompt: how tools are described to the model and how its
//! `<tool_call>` blocks are read back. Each Qwen family has its own wording, which
//! follows that family's chat template so the model sees what it was trained on:
//! [`hermes`] for Qwen3, [`xml`] for Qwen3.5 and later.

pub(crate) mod hermes;
pub(crate) mod xml;

use serde_json::Value;

/// A tool the model may call, described for the prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDef {
    /// Trusted caller metadata; false for actions or unknown effects. Never inferred
    /// from a name, description, model output or source text.
    pub read_only: bool,
    /// Trusted caller metadata: this tool's arguments form a user-facing report.
    /// Apply the source-data answer boundary while planning its arguments too.
    /// This changes prompting only; it grants no permission or execution budget.
    pub report: bool,
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments object, as text.
    pub parameters: String,
}

/// A tool call as written by the model: untrusted text, validated by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallText {
    pub name: String,
    /// A JSON object as text, or the raw block when it could not be read.
    pub arguments: String,
}

pub const CALL_OPEN: &str = "<tool_call>";
pub const CALL_CLOSE: &str = "</tool_call>";

/// A stretch of an earlier answer as the prompt writes it again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    /// The template's own call syntax, whose tags are tokens.
    Template(String),
    /// A template delimiter that must be encoded as a control token.
    Control(&'static str),
    /// What the model wrote: its answer, a tool's name, an argument. It may quote a
    /// source, so the prompt never lets a tag in it become a token.
    Written(String),
}

/// An earlier answer and its calls, built in order.
#[derive(Debug, Default)]
pub(crate) struct Parts(Vec<Part>);

impl Parts {
    pub(crate) fn template(&mut self, text: &str) {
        match self.0.last_mut() {
            Some(Part::Template(last)) => last.push_str(text),
            _ => self.0.push(Part::Template(text.to_string())),
        }
    }

    pub(crate) fn delimiter(&mut self, tag: &'static str, control: bool) {
        if control {
            self.0.push(Part::Control(tag));
        } else {
            self.template(tag);
        }
    }

    pub(crate) fn written(&mut self, text: &str) {
        match self.0.last_mut() {
            Some(Part::Written(last)) => last.push_str(text),
            _ => self.0.push(Part::Written(text.to_string())),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0
            .iter()
            .all(|p| matches!(p, Part::Template(t) | Part::Written(t) if t.is_empty()))
    }

    pub(crate) fn into_vec(self) -> Vec<Part> {
        self.0
    }

    /// The whole answer as one string, as the chat template prints it.
    #[cfg(test)]
    pub(crate) fn text(parts: &[Part]) -> String {
        parts
            .iter()
            .map(|p| match p {
                Part::Template(t) | Part::Written(t) => t.as_str(),
                Part::Control(tag) => *tag,
            })
            .collect()
    }
}

/// A block that is not a tool call in any known form: an empty name and the raw text,
/// so the caller can refuse it and tell the model why.
pub(crate) fn malformed(raw: &str) -> ToolCallText {
    ToolCallText {
        name: String::new(),
        arguments: raw.to_string(),
    }
}

/// One tool as the templates' `tool | tojson` writes it.
pub(crate) fn tool_json(tool: &ToolDef) -> String {
    let parameters = if serde_json::from_str::<Value>(&tool.parameters).is_ok() {
        python_json(&tool.parameters)
    } else {
        r#"{"type": "object"}"#.to_string()
    };
    format!(
        r#"{{"type": "function", "function": {{"name": {}, "description": {}, "parameters": {parameters}}}}}"#,
        json_string(&tool.name),
        json_string(&tool.description),
    )
}

pub(crate) fn json_string(s: &str) -> String {
    Value::String(s.to_string()).to_string()
}

/// Re-spaces JSON text the way Python's `json.dumps` writes it (`", "` and `": "`), which
/// is how the chat templates render tools and arguments. Key order is kept.
pub(crate) fn python_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut in_string = false;
    let mut escaped = false;
    for c in text.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            ':' | ',' => {
                out.push(c);
                out.push(' ');
            }
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_json_spacing_keeps_strings_and_order() {
        assert_eq!(
            python_json(r#"{"b":1,"a":[1, 2],"s":"x: y, \"z\""}"#),
            r#"{"b": 1, "a": [1, 2], "s": "x: y, \"z\""}"#
        );
    }

    #[test]
    fn tool_json_matches_the_template_layout() {
        let tool = ToolDef {
            report: false,
            read_only: true,
            name: "get_time".to_string(),
            description: "Current time".to_string(),
            parameters: r#"{"type":"object","properties":{}}"#.to_string(),
        };
        assert_eq!(
            tool_json(&tool),
            r#"{"type": "function", "function": {"name": "get_time", "description": "Current time", "parameters": {"type": "object", "properties": {}}}}"#
        );
    }
}
