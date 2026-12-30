//! The tools of the Programming ability. Each works on the copy that belongs to the chat it
//! is called from. What they return is the project's own text, which is data to the model
//! and never an instruction (`untrusted_output`).

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use pr3_core::ToolSpec;
use pr3_tool::{Tool, ToolContext, ToolOutput};
use serde_json::{Map, Value};

use crate::check;
use crate::copy::{Project, inside};
use crate::store::Workspaces;

/// Most files `list_files` names.
const LISTED: usize = 500;
/// Most lines `search_files` shows, and how much of each.
const FOUND: usize = 60;
const FOUND_LINE: usize = 240;
/// Lines `read_file` reads, and the most it can.
const LINES: usize = 200;
const MOST_LINES: usize = 400;
/// Longest piece of a file in one result, in bytes.
const MOST_READ: usize = 24_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
    List,
    Search,
    Read,
    Replace,
    Write,
    Delete,
    Check,
}

struct ProjectTool {
    does: Do,
    spaces: Arc<Workspaces>,
}

/// Every tool of the ability, for the projects in `spaces`.
pub fn tools(spaces: &Arc<Workspaces>) -> Vec<Box<dyn Tool>> {
    [
        Do::List,
        Do::Search,
        Do::Read,
        Do::Replace,
        Do::Write,
        Do::Delete,
        Do::Check,
    ]
    .into_iter()
    .map(|does| {
        Box::new(ProjectTool {
            does,
            spaces: Arc::clone(spaces),
        }) as Box<dyn Tool>
    })
    .collect()
}

impl Do {
    /// Its name, what the model is told of it, its parameters and what it needs.
    fn described(self) -> (&'static str, String, Value, &'static str) {
        let object = |properties: Value, required: &[&str]| {
            serde_json::json!({
                "type": "object",
                "properties": properties,
                "required": required,
            })
        };
        let path = serde_json::json!({
            "type": "string", "description": "From the project's folder, e.g. src/main.rs"
        });
        match self {
            Self::List => (
                "list_files",
                format!("List the project's files with their sizes, at most {LISTED}."),
                object(
                    serde_json::json!({"folder": {
                        "type": "string", "description": "Only the files in this folder"
                    }}),
                    &[],
                ),
                "workspace.read",
            ),
            Self::Search => (
                "search_files",
                format!(
                    "Find the lines that contain a text, letter for letter, in all files. Shows \
                     at most {FOUND}."
                ),
                object(
                    serde_json::json!({
                        "text": {"type": "string"},
                        "folder": {
                            "type": "string", "description": "Only this folder or file"
                        },
                    }),
                    &["text"],
                ),
                "workspace.read",
            ),
            Self::Read => (
                "read_file",
                format!(
                    "Read lines of a file. Reads {LINES} lines unless told otherwise, at most \
                     {MOST_LINES}."
                ),
                object(
                    serde_json::json!({
                        "path": path,
                        "start": {"type": "integer", "description": "First line, from 1"},
                        "lines": {"type": "integer", "description": "How many lines"},
                    }),
                    &["path"],
                ),
                "workspace.read",
            ),
            Self::Replace => (
                "replace_text",
                "Replace a piece of a file. `old` must match the file exactly and only once."
                    .into(),
                object(
                    serde_json::json!({
                        "path": path,
                        "old": {"type": "string"},
                        "new": {"type": "string"},
                    }),
                    &["path", "old", "new"],
                ),
                "workspace.write",
            ),
            Self::Write => (
                "write_file",
                "Create a file, or replace its whole contents.".into(),
                object(
                    serde_json::json!({"path": path, "content": {"type": "string"}}),
                    &["path", "content"],
                ),
                "workspace.write",
            ),
            Self::Delete => (
                "delete_file",
                "Delete a file that you added yourself.".into(),
                object(serde_json::json!({"path": path}), &["path"]),
                "workspace.write",
            ),
            Self::Check => (
                "run_check",
                "Build the project and run all its tests, with the compiler and test runner of \
                 its language. Shows what fails. Programs have no network."
                    .into(),
                object(serde_json::json!({}), &[]),
                "program.run",
            ),
        }
    }
}

fn text<'a>(arguments: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    arguments
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing '{name}'"))
}

fn number(arguments: &Map<String, Value>, name: &str, usual: usize) -> usize {
    arguments
        .get(name)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(usual)
}

impl ProjectTool {
    fn call(
        &self,
        arguments: &Map<String, Value>,
        ctx: &ToolContext,
        stop: Option<&AtomicBool>,
    ) -> Result<String, String> {
        let project = self
            .spaces
            .of(Some(ctx.session.0))
            .ok_or("No project folder is chosen for this chat. Ask the user to choose one.")?;
        match self.does {
            Do::List => list(&project, arguments),
            Do::Search => search(&project, arguments),
            Do::Read => read(&project, arguments),
            Do::Replace => replace(&project, arguments),
            Do::Write => {
                let path = inside(text(arguments, "path")?)?;
                let replaced = project.write(&path, text(arguments, "content")?)?;
                Ok(format!(
                    "{} {path}.",
                    if replaced { "Replaced" } else { "Created" }
                ))
            }
            Do::Delete => {
                let path = inside(text(arguments, "path")?)?;
                project.remove(&path).map(|()| format!("Deleted {path}."))
            }
            Do::Check => check::check(&project, stop),
        }
    }
}

impl Tool for ProjectTool {
    fn spec(&self) -> ToolSpec {
        let (name, description, parameters, needs) = self.does.described();
        ToolSpec {
            name: name.into(),
            description,
            parameters: parameters.to_string(),
            requires_confirmation: false,
            // The check changes nothing the other tools see, so running it again with
            // nothing changed would tell nothing new.
            read_only: matches!(self.does, Do::List | Do::Search | Do::Read | Do::Check),
            untrusted_output: true,
            required_capabilities: vec![needs.into()],
        }
    }

    fn run(&self, arguments: &Map<String, Value>, ctx: &ToolContext) -> Result<String, String> {
        self.call(arguments, ctx, None)
    }

    /// Every change is one whole file, so a tool can end between any two.
    fn run_cancellable(
        &self,
        arguments: &Map<String, Value>,
        ctx: &ToolContext,
        stop: Option<&Arc<AtomicBool>>,
    ) -> ToolOutput {
        self.call(arguments, ctx, stop.map(|s| &**s)).into()
    }
}

/// Whether `path` is `folder` or inside it.
fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn chosen(arguments: &Map<String, Value>) -> Result<String, String> {
    match arguments.get("folder").and_then(Value::as_str) {
        Some(folder) => inside(folder),
        None => Ok(String::new()),
    }
}

fn list(project: &Project, arguments: &Map<String, Value>) -> Result<String, String> {
    let folder = chosen(arguments)?;
    let files = project.files()?;
    let all: Vec<_> = files.iter().filter(|(p, _)| within(p, &folder)).collect();
    if all.is_empty() {
        return Ok(if folder.is_empty() {
            "The project has no files yet.".into()
        } else {
            format!("There are no files in {folder}.")
        });
    }
    let mut out = String::new();
    for (path, size) in all.iter().take(LISTED) {
        let _ = writeln!(out, "{path} ({size} bytes)");
    }
    if all.len() > LISTED {
        let _ = writeln!(
            out,
            "[{LISTED} of {} files; give a folder to see the others]",
            all.len()
        );
    }
    let left_out = project.left_out();
    if folder.is_empty() && !left_out.is_empty() {
        let _ = writeln!(
            out,
            "Not in your copy: {}",
            check::shorten(&left_out.join(", "), 1_000)
        );
    }
    Ok(out.trim_end().to_string())
}

fn search(project: &Project, arguments: &Map<String, Value>) -> Result<String, String> {
    let wanted = text(arguments, "text")?;
    if wanted.trim().is_empty() || wanted.contains('\n') {
        return Err("`text` must be a piece of one line.".into());
    }
    let folder = chosen(arguments)?;
    let (mut out, mut found) = (String::new(), 0);
    for path in project.files()?.into_keys().filter(|p| within(p, &folder)) {
        let Ok(text) = project.text(&path) else {
            continue; // Not text.
        };
        for (i, line) in text.lines().enumerate().filter(|(_, l)| l.contains(wanted)) {
            found += 1;
            if found <= FOUND {
                let shown: String = line.trim().chars().take(FOUND_LINE).collect();
                let _ = writeln!(out, "{path}:{}: {shown}", i + 1);
            }
        }
    }
    if found == 0 {
        return Ok("No line contains it.".into());
    }
    if found > FOUND {
        let _ = writeln!(out, "[{FOUND} of {found} lines]");
    }
    Ok(out.trim_end().to_string())
}

fn read(project: &Project, arguments: &Map<String, Value>) -> Result<String, String> {
    let path = inside(text(arguments, "path")?)?;
    let text = project.text(&path)?;
    let total = text.lines().count();
    let start = number(arguments, "start", 1).max(1);
    let most = number(arguments, "lines", LINES).clamp(1, MOST_LINES);
    if start > total.max(1) {
        return Err(format!("{path} has only {total} lines."));
    }
    let mut out = String::new();
    let mut end = start - 1;
    for line in text.lines().skip(start - 1).take(most) {
        if out.len() + line.len() > MOST_READ {
            if end < start {
                return Err(format!("Line {start} of {path} is too long to read."));
            }
            break;
        }
        out.push_str(line);
        out.push('\n');
        end += 1;
    }
    let _ = write!(out, "[lines {start}-{end} of {total}]");
    Ok(out)
}

fn replace(project: &Project, arguments: &Map<String, Value>) -> Result<String, String> {
    let path = inside(text(arguments, "path")?)?;
    let plain = |name| text(arguments, name).map(|t| t.replace("\r\n", "\n"));
    let (old, new) = (plain("old")?, plain("new")?);
    let content = project.text(&path)?;
    if old.is_empty() {
        return Err("`old` is empty; nothing changed.".into());
    }
    match content.matches(&old).count() {
        1 => {
            project.write(&path, &content.replacen(&old, &new, 1))?;
            Ok(format!("Changed {path}."))
        }
        0 => Err(format!(
            "{}; nothing changed.",
            closest(&content, &old, &path)
        )),
        n => Err(format!(
            "`old` occurs {n} times in {path}; nothing changed. Include more of the lines around it."
        )),
    }
}

/// Why `old` was not found: often only its spaces differ.
fn closest(content: &str, old: &str, path: &str) -> String {
    let bare = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = bare(
        old.lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default(),
    );
    let at = content
        .lines()
        .position(|l| !first.is_empty() && bare(l) == first);
    match at {
        Some(i) => format!(
            "`old` does not occur in {path} exactly like that. Line {} starts like it, so compare \
             the spaces and the lines after it",
            i + 1
        ),
        None => format!("`old` does not occur in {path}. Read the file again"),
    }
}

#[cfg(test)]
mod tests;
