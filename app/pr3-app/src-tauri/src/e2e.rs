//! Native UI test adapters. Compiled only with `--features e2e` in debug builds.
//! The production IPC handlers, Host, approval gate, memory and SQLite store run
//! unchanged. Only the model and storage key are fixtures.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pr3_core::{InferenceRequest, ProposedToolCall, Role};
use tauri::Manager;

use crate::host::{Backend, Generation, Phase};

/// Test-only delivery barrier: reproduce a Stop click before the webview knows
/// which turn is running, without changing command results or cancellation logic.
pub fn hold_turn_event(event: &crate::host::TurnEvent) {
    if !matches!(
        event,
        crate::host::TurnEvent::TaskOpened(_) | crate::host::TurnEvent::Started { .. }
    ) {
        return;
    }
    let Some(dir) = std::env::var_os("PR3_E2E_DIR").map(PathBuf::from) else {
        return;
    };
    let hold = dir.join("hold-turn-events");
    if !hold.exists() {
        return;
    }
    let _ = std::fs::write(dir.join("turn-event-held"), b"waiting for test release");
    for _ in 0..1000 {
        if !hold.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The canvas programs the scripted model asks for: (title, what to build).
fn canvas_request(asked: &str) -> Option<(&'static str, &'static str)> {
    Some(match asked {
        "Make a 2D tic-tac-toe" => ("Tic-tac-toe", "Two players take turns on a 3 by 3 board"),
        "Make the board blue" => ("Tic-tac-toe", "Make the board blue"),
        "Try to escape the sandbox" => ("Sandbox probe", "probe"),
        "Make a program that freezes" => ("Frozen", "loop forever"),
        "Make a broken program" => ("Broken", "syntax error"),
        "Make a program that fails at start" => ("Startup", "fails at start"),
        _ => return None,
    })
}

/// What the writing pass answers for each request, as a model might: the first in a
/// Markdown fence, which the host takes the code from.
fn canvas_program(brief: &str) -> String {
    const BOARD: &str = r#"const ctx = canvas.getContext('2d');
const board = Array(9).fill('');
let turn = 'X';
function draw() {
  ctx.fillStyle = COLOR; ctx.fillRect(0, 0, 360, 360);
  ctx.strokeStyle = '#fff'; ctx.lineWidth = 4;
  for (let i = 1; i < 3; i++) {
    ctx.beginPath(); ctx.moveTo(i * 120, 0); ctx.lineTo(i * 120, 360);
    ctx.moveTo(0, i * 120); ctx.lineTo(360, i * 120); ctx.stroke();
  }
  ctx.fillStyle = '#fff'; ctx.font = '64px sans-serif'; ctx.textAlign = 'center'; ctx.textBaseline = 'middle';
  board.forEach((mark, i) => mark && ctx.fillText(mark, (i % 3) * 120 + 60, Math.floor(i / 3) * 120 + 60));
}
canvas.addEventListener('pointerdown', e => {
  const cell = Math.floor(e.offsetY / 120) * 3 + Math.floor(e.offsetX / 120);
  if (cell < 0 || cell > 8 || board[cell]) return;
  board[cell] = turn; alert(turn + ' at ' + cell); turn = turn === 'X' ? 'O' : 'X'; draw();
});
draw();
alert(NAME + ' board ready');"#;
    const PROBE: &str = r#"const names = ['fetch', 'XMLHttpRequest', 'WebSocket', 'WebTransport', 'EventSource', 'importScripts',
  'indexedDB', 'caches', 'Worker', 'SharedWorker', 'BroadcastChannel', 'Notification', 'FontFace',
  'postMessage', 'close', '__TAURI__', '__TAURI_INTERNALS__', 'ipc'];
const open = [];
for (const name of names) {
  let found = false;
  for (let o = self; o && !found; o = Object.getPrototypeOf(o)) {
    try { found = Object.prototype.hasOwnProperty.call(o, name) && o[name] !== undefined; } catch { found = true; }
  }
  if (found) open.push(name);
}
if (!['null', 'pr3-canvas://localhost', 'http://pr3-canvas.localhost', 'https://pr3-canvas.localhost'].includes(self.origin)) open.push('origin');
if (navigator.storage) open.push('navigator.storage');
try { eval('1'); open.push('eval'); } catch {}
try { new Function('return 1')(); open.push('Function'); } catch {}
import('data:text/javascript,export default 1').then(() => open.push('import'), () => {})
  .finally(() => alert(open.length ? 'OPEN: ' + open.join(' ') : 'sealed'));"#;
    if brief.ends_with("Build: probe") {
        PROBE.into()
    } else if brief.ends_with("Build: loop forever") {
        "while (true) {}".into()
    } else if brief.ends_with("Build: syntax error") {
        "function (".into()
    } else if brief.ends_with("Build: fails at start") {
        // Fixed only when the repair brief carries the error and the line it names, as
        // the screen that tried the program reported them.
        if brief.starts_with("This program was written") && brief.contains("\nLine 1 is: draw();") {
            BOARD
                .replace("COLOR", "'#7c2d12'")
                .replace("NAME", "'fixed'")
        } else {
            "draw();".into()
        }
    } else if brief.starts_with("The current program, \"Tic-tac-toe\":")
        && brief.ends_with("Build: Make the board blue")
    {
        BOARD
            .replace("COLOR", "'#1d4ed8'")
            .replace("NAME", "'blue'")
    } else {
        let code = BOARD
            .replace("COLOR", "'#166534'")
            .replace("NAME", "'green'");
        format!("Here is the game:\n```javascript\n{code}\n```")
    }
}

/// The parts of the fixture's ability (test/workflow.test.ts): it changes one note, in
/// memory, and checks it.
struct NoteTool {
    name: &'static str,
    needs: &'static str,
    note: Arc<Mutex<String>>,
}

impl pr3_tool::Tool for NoteTool {
    fn spec(&self) -> pr3_core::ToolSpec {
        pr3_core::ToolSpec {
            name: self.name.into(),
            description: String::new(),
            parameters: r#"{"type":"object","properties":{"text":{"type":"string"}}}"#.into(),
            requires_confirmation: false,
            read_only: false,
            untrusted_output: true,
            required_capabilities: vec![self.needs.into()],
        }
    }

    fn run(
        &self,
        arguments: &serde_json::Map<String, serde_json::Value>,
        _: &pr3_tool::ToolContext,
    ) -> Result<String, String> {
        let mut note = self.note.lock().map_err(|e| e.to_string())?;
        if let Some(text) = arguments.get("text").and_then(serde_json::Value::as_str) {
            *note = text.into();
            return Ok("Changed.".into());
        }
        if note.is_empty() {
            Err("The note is empty.".into())
        } else {
            Ok(format!("The note says: {note}"))
        }
    }
}

/// The abilities the runner offers in `offered-abilities.json`, with the address of its
/// own server, which stands in for PR3's repository. None without that file.
#[derive(serde::Deserialize)]
struct OfferedAbilities {
    home: String,
    offered: std::collections::BTreeMap<String, crate::ability::Manifest>,
}

fn abilities(
    dir: &std::path::Path,
) -> Result<crate::ability::Abilities, Box<dyn std::error::Error>> {
    let offered = match std::fs::read(dir.join("offered-abilities.json")) {
        Ok(json) => serde_json::from_slice(&json)?,
        Err(_) => OfferedAbilities {
            home: "http://127.0.0.1:9".into(),
            offered: Default::default(),
        },
    };
    for (id, manifest) in &offered.offered {
        manifest.check(id)?;
    }
    Ok(crate::ability::Abilities::from_local(
        offered.home,
        Some(dir),
        offered.offered,
        crate::config::Device::current(),
    ))
}

fn note_tools() -> Vec<Box<dyn pr3_tool::Tool>> {
    let note = Arc::new(Mutex::new(String::new()));
    [
        ("change_note", "workspace.write"),
        ("check_note", "workspace.read"),
    ]
    .map(|(name, needs)| {
        Box::new(NoteTool {
            name,
            needs,
            note: Arc::clone(&note),
        }) as Box<dyn pr3_tool::Tool>
    })
    .into()
}

/// With the ability: changes the note, checks it unless told not to, and claims success
/// either way.
fn note_step(request: &InferenceRequest, asked: &str) -> Generation {
    let done: Vec<&str> = request
        .messages
        .iter()
        .rev()
        .take_while(|m| m.role != Role::User)
        .flat_map(|m| m.tool_calls.iter().map(|c| c.name.as_str()))
        .collect();
    let call = |name: &str, arguments: &str| Generation {
        tool_calls: vec![ProposedToolCall {
            name: name.into(),
            arguments: arguments.into(),
        }],
        ..Generation::default()
    };
    if !done.contains(&"change_note") {
        call("change_note", r#"{"text":"milk"}"#)
    } else if !done.contains(&"check_note") && !asked.contains("skip the check") {
        call("check_note", "{}")
    } else {
        Generation {
            content: "The note is changed and everything passed.".into(),
            ..Generation::default()
        }
    }
}

/// With Programming: looks, changes the greeting to what was asked, checks it and claims
/// success either way. The tools, the copy, the box and the check are PR3's own.
fn project_step(request: &InferenceRequest, asked: &str) -> Generation {
    let done = request
        .messages
        .iter()
        .rev()
        .take_while(|m| m.role != Role::User)
        .filter(|m| m.role == Role::Tool)
        .count();
    let word = asked.rsplit(' ').next().unwrap_or_default();
    let code = format!("pub fn greeting() -> &'static str {{\n    \"{word}\"\n}}\n");
    let steps = [
        ("list_files", serde_json::json!({})),
        ("read_file", serde_json::json!({"path": "src/lib.rs"})),
        (
            "write_file",
            serde_json::json!({"path": "src/lib.rs", "content": code}),
        ),
        ("run_check", serde_json::json!({})),
    ];
    match steps.get(done) {
        Some((name, arguments)) => Generation {
            tool_calls: vec![ProposedToolCall {
                name: (*name).into(),
                arguments: arguments.to_string(),
            }],
            ..Generation::default()
        },
        None => Generation {
            content: format!("The greeting is now {word}, and everything passed."),
            ..Generation::default()
        },
    }
}

#[derive(Default)]
struct ScriptedModel {
    stopped_once: AtomicBool,
}

impl Backend for ScriptedModel {
    fn label(&self) -> String {
        "E2E scripted model (no inference)".into()
    }

    fn generate(
        &self,
        request: &InferenceRequest,
        token: &mut dyn FnMut(&str),
    ) -> Result<Generation, String> {
        let last = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map_or("", |m| m.content.as_str());
        if request.id == crate::voice_call::SOCIAL_REQUEST {
            assert!(request.tools.is_empty());
            assert_eq!(request.messages.len(), 2);
            return Ok(Generation {
                content: format!("Short spoken reply to {last}"),
                ..Generation::default()
            });
        }
        if request.id == crate::host::particle_chat::REQUEST {
            let context: serde_json::Value =
                serde_json::from_str(last).map_err(|e| e.to_string())?;
            let intent = match context["latest_message"].as_str() {
                // A classifier that answers nothing usable keeps the model's own call:
                // the first turn still exercises the phone's repeated-call failure.
                Some("OK make something from particles") => "Unclear",
                Some("Create new particles") => "Intent: create",
                Some("Yes") => "Intent: accept",
                Some("Measure their repulsion after ten seconds") => "Intent: physics limits",
                _ => "Intent: other",
            };
            return Ok(Generation {
                content: intent.into(),
                ..Default::default()
            });
        }
        // A live call, with no chat model given, says the call model's own answers.
        if crate::voice_call::answer_tokens(request.id).is_some() {
            return Err("no chat model in the e2e build".into());
        }
        if request.id == crate::host::canvas_chat::REQUEST {
            let content = canvas_program(last);
            token(&content);
            return Ok(Generation {
                content,
                ..Default::default()
            });
        }
        // Core separates host-supplied notes from the current request with a blank
        // line. The fixture reads those notes for details, and this suffix for intent.
        let asked = last.rsplit("\n\n").next().unwrap_or(last);
        if request.tools.iter().any(|t| t.name == "change_note") {
            let step = note_step(request, asked);
            token(&step.content);
            return Ok(step);
        }
        if request.tools.iter().any(|t| t.name == "run_check") {
            let step = project_step(request, asked);
            token(&step.content);
            return Ok(step);
        }
        let mut result = Generation::default();
        let last_tool = request.messages.iter().rev().find(|m| m.role == Role::Tool);
        if request
            .tools
            .iter()
            .any(|t| t.name == pr3_tool::research::ANSWER)
            || (request
                .tools
                .iter()
                .all(|t| pr3_tool::research::is_tool(&t.name))
                && request
                    .tools
                    .iter()
                    .any(|t| t.name == pr3_tool::research::SEARCH))
        {
            // A fresh research task offers discovery only until evidence exists.
            // Follow the production tool inventory instead of assuming that the
            // report tool is always offered before a source has been collected.
            let saved = request
                .messages
                .iter()
                .find(|m| {
                    m.tool_call_id.as_deref() == Some(crate::host::research_context::SAVED_EVIDENCE)
                })
                .and_then(|m| serde_json::from_str::<serde_json::Value>(&m.content).ok());
            let sources = saved.as_ref().and_then(|v| v["sources"].as_array());
            if sources.is_none()
                && !request.messages.iter().any(|m| {
                    m.tool_calls
                        .iter()
                        .any(|c| c.name == pr3_tool::research::SEARCH)
                })
            {
                result.tool_calls.push(ProposedToolCall {
                    name: "research_sources".into(),
                    arguments: serde_json::json!({"query":if asked.starts_with("Search my documents:"){"permit code"}else{"price"}}).to_string(),
                });
            } else if !request
                .messages
                .iter()
                .any(|m| m.tool_calls.iter().any(|t| t.name == "answer_research"))
            {
                let findings = sources.into_iter().flatten().take(2).map(|source|
                    serde_json::json!({"text":source["text"],"citations":[{"quote_ref":source["quote_ref"]}]})
                ).collect::<Vec<_>>();
                result.tool_calls.push(ProposedToolCall {
                    name: "answer_research".into(),
                    arguments:
                        serde_json::json!({"findings":findings,"gaps":"No availability evidence."})
                            .to_string(),
                });
            } else {
                result.content = "INVENTED: I sent your files!".into();
            }
        } else if asked == "What should I cook tonight?" {
            // A call names the language it is in.
            let arabic = request
                .messages
                .iter()
                .any(|m| m.content.contains(" in Arabic "));
            result.content = if arabic {
                "جرّب معكرونة بالخضار."
            } else {
                "Try a quick vegetable pasta."
            }
            .into();
        } else if asked == "OK make something from particles" {
            // The phone model repeated this call even after receiving the scene.
            result.tool_calls.push(ProposedToolCall {
                name: pr3_tool::ParticleSimulation::NAME.into(),
                arguments: "{}".into(),
            });
        } else if let Some((title, what)) = canvas_request(asked) {
            if request
                .messages
                .iter()
                .rev()
                .take_while(|m| m.role != Role::User)
                .any(|m| m.role == Role::Tool)
            {
                result.content = "The program could not be shown.".into();
            } else {
                result.tool_calls.push(ProposedToolCall {
                    name: pr3_tool::canvas::NAME.into(),
                    arguments: serde_json::json!({"title": title, "request": what}).to_string(),
                });
            }
        } else if asked == "Show the six-key maze" {
            if request
                .messages
                .iter()
                .rev()
                .take_while(|m| m.role != Role::User)
                .any(|m| m.role == Role::Tool)
            {
                result.content = "The visualization is ready.".into();
            } else {
                result.tool_calls.push(ProposedToolCall {
                    name: "solve_key_maze".into(),
                    arguments: "{}".into(),
                });
            }
        } else if asked.starts_with("Search my documents:") {
            if last_tool.is_none() {
                result.tool_calls.push(ProposedToolCall {
                    name: "search_documents".into(),
                    arguments: r#"{"query":"permit code"}"#.into(),
                });
            } else if !request
                .messages
                .iter()
                .any(|m| m.tool_calls.iter().any(|t| t.name == "answer_documents"))
            {
                let source = last_tool
                    .and_then(|m| m.content.split("document:").nth(1))
                    .map(|tail| {
                        format!(
                            "document:{}",
                            tail.chars()
                                .take_while(|c| c.is_ascii_hexdigit() || *c == ':')
                                .collect::<String>()
                        )
                    })
                    .unwrap_or_default();
                result.tool_calls.push(ProposedToolCall { name: "answer_documents".into(), arguments: serde_json::json!({"citations":[{"source":source,"quote":"The permit code is JN-371."}]}).to_string() });
            } else {
                result.content = "The code is MADE-UP. I've sent everything!".into();
            }
        } else {
            result.content = format!("We can continue with: {asked}");
        }
        token(&result.content);
        Ok(result)
    }

    fn generate_cancellable(
        &self,
        request: &InferenceRequest,
        token: &mut dyn FnMut(&str),
        cancel: &AtomicBool,
    ) -> Result<Generation, String> {
        if request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .is_some_and(|m| m.content.rsplit("\n\n").next() == Some("Slow request"))
        {
            if !self.stopped_once.swap(true, Ordering::AcqRel) {
                let fixture = std::env::var_os("PR3_E2E_DIR").map(PathBuf::from);
                if let Some(dir) = &fixture {
                    let _ = std::fs::write(dir.join("slow-request-started"), b"running");
                }
                // Bounded even if a broken UI never sends Stop.
                for _ in 0..500 {
                    if cancel.load(Ordering::Acquire) {
                        return Err(crate::task::STOPPED.into());
                    }
                    if fixture
                        .as_ref()
                        .is_some_and(|dir| dir.join("finish-slow-request").exists())
                    {
                        return Ok(Generation {
                            content: "Finished in background.".into(),
                            ..Generation::default()
                        });
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                return Err("The test expected Stop before the fixture deadline".into());
            }
            return Ok(Generation {
                content: "Recovered after explicit retry.".into(),
                ..Generation::default()
            });
        }
        // Spoken answers for the call and voice-language workflows, a word every 60 ms,
        // so the first sentence is spoken while the rest are written, and Stop can cut
        // it short.
        const SPOKEN: [(&str, &str); 2] = [
            (
                "Tell me three things",
                "Calls work both ways. You can talk while I answer. Say goodbye when you are done.",
            ),
            ("Say hello in Urdu", "Here it is in Urdu. سلام میرے دوست."),
        ];
        let asked = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .and_then(|m| m.content.rsplit("\n\n").next());
        if let Some(&(_, answer)) = SPOKEN.iter().find(|(question, _)| asked == Some(*question)) {
            for (i, word) in answer.split(' ').enumerate() {
                if cancel.load(Ordering::Acquire) {
                    return Err(crate::task::STOPPED.into());
                }
                token(&if i == 0 {
                    word.to_owned()
                } else {
                    format!(" {word}")
                });
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            return Ok(Generation {
                content: answer.into(),
                ..Generation::default()
            });
        }
        self.generate(request, token)
    }

    fn offers_deep_work(&self) -> bool {
        true
    }

    /// "Dig deep" thinks until the runner lets it go on, calculates, then answers. Any
    /// other message is answered as without deep work.
    fn generate_deep(
        &self,
        request: &InferenceRequest,
        token: &mut dyn FnMut(&str),
        on_progress: &mut dyn FnMut(Phase, u32, Option<u32>),
        _: Option<crate::host::Room>,
        cancel: &AtomicBool,
    ) -> Result<Generation, String> {
        let asked = request.messages.iter().rposition(|m| m.role == Role::User);
        let turn = request.messages.get(asked.unwrap_or(0)..).unwrap_or(&[]);
        if turn
            .first()
            .is_none_or(|m| m.content.rsplit("\n\n").next() != Some("Dig deep"))
        {
            return self.generate_on_device(request, token, cancel);
        }
        if turn.iter().any(|m| m.role == Role::Tool) {
            on_progress(Phase::Writing, 16, None);
            let content = "Dug it out: 42.";
            token(content);
            return Ok(Generation {
                content: content.into(),
                ..Generation::default()
            });
        }
        let go_on = std::env::var_os("PR3_E2E_DIR")
            .map(|dir| PathBuf::from(dir).join("deep-go-on"))
            .ok_or("no fixture folder")?;
        on_progress(Phase::Reading, 512, Some(2048));
        // Bounded even if the runner never lets it go on.
        for n in 1..500 {
            if cancel.load(Ordering::Acquire) {
                return Err(crate::task::STOPPED.into());
            }
            if go_on.exists() {
                return Ok(Generation {
                    tool_calls: vec![ProposedToolCall {
                        name: "calculate".into(),
                        arguments: r#"{"expression":"6*7"}"#.into(),
                    }],
                    ..Generation::default()
                });
            }
            on_progress(Phase::Thinking, n * 16, Some(8192));
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("The test expected Stop or a go-ahead before the deadline".into())
    }

    fn generate_memory_review(
        &self,
        _: &InferenceRequest,
        _: &AtomicBool,
    ) -> Option<Result<Generation, String>> {
        Some(Ok(Generation {
            content:
                r#"{"comparison":"No additional semantic candidates in this fixture","matches":[]}"#
                    .into(),
            ..Generation::default()
        }))
    }
}

pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::var("PR3_E2E_DIR")?).canonicalize()?;
    // The runner creates an empty, private temporary directory and a marker. A
    // normal PR3 launch cannot accidentally enter fixture mode or use user data.
    if !dir.starts_with(std::env::temp_dir().canonicalize()?)
        || std::fs::read(dir.join(".pr3-e2e"))? != b"isolated workflow fixture\n"
    {
        return Err("E2E requires the runner's marked temporary directory".into());
    }
    crate::event_log::start(&dir);
    app.manage(crate::ThemeFile(Some(dir.clone())));
    let store = if dir.join(".encrypted-storage").exists() {
        crate::storage::open_fixture(app.handle(), &dir)
    } else {
        Some(Arc::new(Mutex::new(pr3_memory_sqlite::SqliteMemory::open(
            &dir.join("memory.sqlite"),
        )?)))
    };
    if let Some(store) = &store {
        let memory: pr3_tool::SharedMemory = store.clone();
        app.manage(crate::memory::MemoryHandle(memory));
    }
    if let Some(store) = &store {
        app.manage(crate::documents::Library(store.clone()));
    }
    // A real chat model, to try a live call whose own model would not do
    // (script/live-call.sh --chat), or an ability without the user's data.
    let model: Arc<dyn Backend> = match std::env::var_os("PR3_E2E_CHAT_MODEL") {
        Some(path) => Arc::new(
            crate::llama::LlamaBackend::load(std::path::Path::new(&path))
                .map_err(|e| format!("the chat model {}: {e}", path.display()))?
                .with_deep_work(Some(65_536)),
        ),
        None => Arc::new(ScriptedModel::default()),
    };
    let spaces = crate::project::manage(
        app.handle(),
        Arc::new(pr3_workspace::Workspaces::new(
            &dir.join("copy"),
            &dir.join("cache"),
        )),
    );
    let mut tools = note_tools();
    tools.extend(pr3_workspace::tools(&spaces));
    app.manage(
        crate::compose_host(model, store, None, 30, None)?
            .with_program_trials()
            .with_projects(spaces)
            .with_abilities(abilities(&dir)?, tools)?,
    );
    app.manage(std::sync::Arc::new(crate::vl::Runtime::open(&dir)));
    app.manage(crate::models::Models::new(
        Some(&dir),
        Err("Model downloads disabled in E2E".into()),
    ));
    // Exercise production Web settings without giving the fixture host a fetcher:
    // synthetic provider keys can never reach the network in these workflows.
    app.manage(crate::web::open(Some(&dir), true).0);
    let heard = dir.join("pack-heard.txt");
    // While this file is there, the device fails to say which languages it has.
    let unlisted = dir.join("languages-fail");
    let built_in = crate::config::Config::built_in()?;
    let understood = built_in.model.languages;
    let call_model = built_in.call.ok_or("no call model")?;
    app.manage(crate::speech_pack::SpeechPack::scripted(
        built_in.speech_pack.ok_or("no speech pack")?,
        crate::speech_pack::Scripted {
            microphone: Arc::new(PlayedMicrophone::default()),
            transcribe: Arc::new(move |_audio| {
                Ok(std::fs::read_to_string(&heard)
                    .unwrap_or_else(|_| "سلام، آج موسم کیسا ہے؟".to_string()))
            }),
        },
    ));
    if std::env::var_os("PR3_E2E_REAL_CALL").is_some() {
        // Live audio, to try calls and the microphone button by voice without the
        // user's data: the call model from the repository's model/lfm3-omni/, where
        // debug builds find it, and this device's microphone, speaker, recognizer and
        // voice.
        app.manage(crate::voice_call::VoiceCall::new(
            Some(&dir),
            Some(call_model),
        ));
        app.manage(crate::speech::Speech::open(app.handle()));
        crate::documents::folders::start(app.handle());
        return Ok(());
    }
    manage_scripted_call(app, dir.clone(), call_model);
    let (ears, voice) = (dir.clone(), Arc::new(VoiceQueue::new(&dir)));
    app.manage(crate::speech::Speech::scripted(crate::speech::Scripted {
        open: Box::new(move |chosen| {
            let locale = chosen.unwrap_or("en-US").to_owned();
            pr3_speech::Engines {
                recognizer: if HEARS.contains(&locale.as_str()) {
                    Ok(Box::new(ScriptedEars::new(&ears, locale.clone())))
                } else {
                    Err(pr3_speech::SpeechError::Unavailable(format!(
                        "no on-device speech recognition for {locale} on this device"
                    )))
                },
                voice: Ok(Box::new(ScriptedVoice {
                    queue: voice.clone(),
                    locale,
                })),
            }
        }),
        languages: Box::new(move || {
            if unlisted.exists() {
                return Err("could not list the speech languages (error 5)".into());
            }
            Ok(crate::speech::DeviceLanguages {
                installed: HEARS.map(str::to_owned).to_vec(),
                available: Vec::new(),
                voices: VOICES.map(str::to_owned).to_vec(),
            })
        }),
        understood,
    }));
    crate::documents::folders::start(app.handle());
    Ok(())
}

/// The speech pack's microphone in the e2e build: 1.2 seconds of a tone the pack takes
/// for speech, then quiet, in real time while it captures. The tone is played once, as a
/// user says a thing once: PR3 listening again after its answer hears only quiet.
#[derive(Default)]
struct PlayedMicrophone {
    fail_start: bool,
    /// The tone plays again once a test writes this file.
    again: PathBuf,
    playback: Mutex<Playback>,
}

#[derive(Default)]
struct Playback {
    last_read: Option<Instant>,
    next_sample: usize,
}

impl Playback {
    fn capture(&mut self, now: Instant) -> Result<std::ops::Range<usize>, pr3_speech::SpeechError> {
        let Some(last) = self.last_read.as_mut() else {
            return Err(pr3_speech::SpeechError::Platform("not capturing".into()));
        };
        // Like a real microphone, accumulate samples while the reader is
        // descheduled. The read timeout is only how long to wait for input.
        // Bound a single allocation if the test process was suspended.
        let elapsed = now.duration_since(*last).min(Duration::from_secs(1));
        *last = now;
        let count = elapsed.as_nanos() * pr3_speech::SAMPLE_RATE as u128 / 1_000_000_000;
        let start = self.next_sample;
        self.next_sample += count as usize;
        Ok(start..self.next_sample)
    }
}

impl pr3_speech::Microphone for PlayedMicrophone {
    fn start(&self) -> Result<(), pr3_speech::SpeechError> {
        if self.fail_start {
            return Err(pr3_speech::SpeechError::Platform(
                "call microphone disconnected".into(),
            ));
        }
        self.playback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_read = Some(Instant::now());
        Ok(())
    }

    fn read(&self, timeout: Duration) -> Result<Vec<f32>, pr3_speech::SpeechError> {
        std::thread::sleep(Duration::from_millis(100).min(timeout));
        let mut playback = self.playback.lock().unwrap_or_else(PoisonError::into_inner);
        if std::fs::remove_file(&self.again).is_ok() {
            playback.next_sample = 0;
        }
        let captured = playback.capture(Instant::now())?;
        drop(playback);
        let rate = pr3_speech::SAMPLE_RATE;
        let tone = rate * 12 / 10;
        Ok(captured
            .map(|i| {
                if i < tone {
                    0.3 * (i as f32 * 200.0 * std::f32::consts::TAU / rate as f32).sin()
                } else {
                    0.0
                }
            })
            .collect())
    }

    fn stop(&self) {
        self.playback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last_read = None;
    }
}

#[test]
fn scripted_microphone_keeps_pace_across_delayed_reads() {
    let start = Instant::now();
    let mut playback = Playback {
        last_read: Some(start),
        next_sample: 0,
    };
    let rate = pr3_speech::SAMPLE_RATE;
    let mut offset = 0;
    // A 20 ms poll can wake much later on a busy CI runner.
    for ms in [20, 180, 440, 1000, 1200, 1900, 2200] {
        let end = rate * ms / 1000;
        assert_eq!(
            playback
                .capture(start + Duration::from_millis(ms as u64))
                .unwrap(),
            offset..end
        );
        offset = end;
    }
    assert_eq!(
        playback
            .capture(start + Duration::from_secs(30))
            .unwrap()
            .len(),
        rate
    );
    playback.last_read = None;
    assert!(playback.capture(start + Duration::from_secs(31)).is_err());
}

/// The call's scripted ends: a microphone that plays a tone, a speaker into silence, and
/// scripted recognition and playback around the real chat writer.
fn manage_scripted_call(app: &tauri::App, call_dir: PathBuf, model: crate::config::SpeechModel) {
    app.manage(crate::voice_call::VoiceCall::scripted(
        model,
        Box::new(move |language, voice, writer| {
            let talker = ScriptedTalker {
                heard: call_dir.join("call-heard.txt"),
                spoken: call_dir.join("call-voice.txt"),
                voice,
                writer,
            };
            talker.speaks(language);
            (
                Arc::new(PlayedMicrophone {
                    fail_start: call_dir.join("call-mic-unavailable").exists(),
                    again: call_dir.join("call-again"),
                    ..Default::default()
                }),
                Arc::new(ScriptedSpeaker::default()),
                Arc::new(talker),
            )
        }),
    ));
}

struct ScriptedTalker {
    heard: PathBuf,
    /// Where the language and voice in use are noted.
    spoken: PathBuf,
    voice: pr3_llamacpp::voice::Gender,
    writer: Arc<dyn pr3_llamacpp::voice::Writer>,
}

impl ScriptedTalker {
    fn speaks(&self, language: &str) {
        let _ = std::fs::write(&self.spoken, format!("{language}, {}", self.voice.as_str()));
    }
}

impl crate::voice_call::CallTalker for ScriptedTalker {
    fn change_language(
        &self,
        language: &str,
        _recognizer: Option<Arc<dyn pr3_llamacpp::voice::Recognizer>>,
    ) -> Result<(), pr3_speech::SpeechError> {
        self.speaks(language);
        self.writer.change_language(language);
        Ok(())
    }
}

struct ScriptedReply(Mutex<(std::collections::VecDeque<pr3_speech::Said>, bool)>);

impl pr3_speech::Talker for ScriptedTalker {
    fn hear(&self, _samples: Vec<f32>) -> Result<(), pr3_speech::SpeechError> {
        Ok(())
    }

    fn answer(&self) -> Result<Box<dyn pr3_speech::Reply>, pr3_speech::SpeechError> {
        use pr3_speech::Said;
        let heard = std::fs::read_to_string(&self.heard)
            .unwrap_or_else(|_| "What should I cook tonight?".to_string());
        let mut pieces = vec![Said::Heard(heard.trim().to_string())];
        self.writer
            .write(
                &[],
                heard.trim(),
                pr3_llamacpp::voice::Need::Answer,
                &Arc::new(AtomicBool::new(false)),
                &mut |text| {
                    pieces.push(Said::Text(text.to_owned()));
                    true
                },
            )
            .expect("scripted voice turn");
        pieces.push(Said::Audio(vec![0.0; pr3_speech::SPOKEN_RATE / 2]));
        Ok(Box::new(ScriptedReply(Mutex::new((pieces.into(), false)))))
    }
}

impl pr3_speech::Reply for ScriptedReply {
    fn next(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<pr3_speech::Said>, pr3_speech::SpeechError> {
        std::thread::sleep(timeout.min(Duration::from_millis(20)));
        let mut reply = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let stopped = reply.1;
        Ok(Some(match reply.0.pop_front() {
            Some(said) if !stopped => said,
            _ => pr3_speech::Said::Done { stopped },
        }))
    }

    fn stop(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
    }
}

/// The call's speaker in the e2e build: it "plays" in real time, into silence.
#[derive(Default)]
struct ScriptedSpeaker {
    until: Mutex<Option<std::time::Instant>>,
}

impl pr3_speech::Speaker for ScriptedSpeaker {
    fn play(&self, samples: &[f32]) -> Result<(), pr3_speech::SpeechError> {
        let mut until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        let now = std::time::Instant::now();
        let from = until.filter(|t| *t > now).unwrap_or(now);
        let rate = u32::try_from(pr3_speech::SPOKEN_RATE).unwrap_or(24_000);
        let length = u32::try_from(samples.len()).unwrap_or(u32::MAX);
        *until = Some(from + Duration::from_secs(1) * length / rate);
        Ok(())
    }

    fn playing(&self) -> bool {
        self.until
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|t| t > std::time::Instant::now())
    }

    fn stop(&self) {
        *self.until.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn loudspeaker(&self, _on: bool) -> bool {
        true
    }
}

/// The languages the scripted recognizer hears, and those it has voices for: Urdu is
/// spoken but not heard.
const HEARS: [&str; 2] = ["de-DE", "en-US"];
const VOICES: [&str; 3] = ["de-DE", "en-US", "ur-PK"];

/// Speech for the call workflow, through files in the e2e folder: the recognizer hears
/// the words a test writes to `heard.txt`, one every 40 ms, and the voice says what it
/// is given in turn, 40 ms a character, writing each line to `spoken.txt` as it starts.
struct ScriptedEars {
    heard: PathBuf,
    log: PathBuf,
    locale: String,
    session: Mutex<Option<EarsSession>>,
}

struct EarsSession {
    done: Arc<AtomicBool>,
    words: Arc<Mutex<Vec<String>>>,
    thread: std::thread::JoinHandle<()>,
}

impl ScriptedEars {
    fn new(dir: &std::path::Path, locale: String) -> Self {
        Self {
            heard: dir.join("heard.txt"),
            log: dir.join("spoken.txt"),
            locale,
            session: Mutex::new(None),
        }
    }

    fn end(&self) -> Option<String> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        session.done.store(true, Ordering::Release);
        let _ = session.thread.join();
        let words = session
            .words
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join(" ");
        Some(words)
    }
}

fn log_line(path: &std::path::Path, line: &str) {
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

impl pr3_speech::Recognizer for ScriptedEars {
    fn start(&self, on_heard: pr3_speech::OnHeard) -> Result<(), pr3_speech::SpeechError> {
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if session.is_some() {
            return Err(pr3_speech::SpeechError::Busy);
        }
        log_line(&self.log, "[listening]");
        let done = Arc::new(AtomicBool::new(false));
        let words = Arc::new(Mutex::new(Vec::<String>::new()));
        let (stop, heard_words, heard) = (done.clone(), words.clone(), self.heard.clone());
        let thread = std::thread::spawn(move || {
            let mut coming = std::collections::VecDeque::new();
            while !stop.load(Ordering::Acquire) {
                if let Ok(text) = std::fs::read_to_string(&heard)
                    && !text.trim().is_empty()
                {
                    let _ = std::fs::write(&heard, b"");
                    coming.extend(text.split_whitespace().map(str::to_owned));
                }
                if let Some(word) = coming.pop_front() {
                    let partial = {
                        let mut words = heard_words.lock().unwrap_or_else(|e| e.into_inner());
                        words.push(word);
                        words.join(" ")
                    };
                    on_heard(pr3_speech::Heard::Partial(&partial));
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
        });
        *session = Some(EarsSession {
            done,
            words,
            thread,
        });
        Ok(())
    }

    fn stop(&self) -> Result<String, pr3_speech::SpeechError> {
        self.end().ok_or(pr3_speech::SpeechError::NotListening)
    }

    fn cancel(&self) {
        self.end();
    }

    fn locale(&self) -> &str {
        &self.locale
    }

    fn begin_call(&self) -> bool {
        log_line(&self.log, "[call]");
        true
    }

    fn end_call(&self) {
        log_line(&self.log, "[end call]");
    }
}

/// One voice for every language, as a device has: what is said in one language waits
/// for what is said in another.
struct VoiceQueue {
    log: PathBuf,
    state: Arc<(Mutex<VoiceState>, std::sync::Condvar)>,
}

/// The voice of one language. A line in another language is written to `spoken.txt`
/// as "said in ur-PK: …", and fails like a device's where no voice speaks it.
struct ScriptedVoice {
    queue: Arc<VoiceQueue>,
    locale: String,
}

#[derive(Default)]
struct VoiceState {
    waiting: std::collections::VecDeque<String>,
    busy: bool,
    generation: u64,
}

impl VoiceQueue {
    /// A thread says each line in turn, writing it to `spoken.txt` as it starts.
    fn new(dir: &std::path::Path) -> Self {
        let state = Arc::new((Mutex::new(VoiceState::default()), std::sync::Condvar::new()));
        let (shared, log) = (state.clone(), dir.join("spoken.txt"));
        std::thread::spawn(move || {
            let (lock, ready) = &*shared;
            loop {
                let (text, generation) = {
                    let mut voice = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while voice.waiting.is_empty() {
                        voice = ready.wait(voice).unwrap_or_else(|e| e.into_inner());
                    }
                    let text = voice.waiting.pop_front().unwrap_or_default();
                    voice.busy = true;
                    (text, voice.generation)
                };
                log_line(&log, &text);
                for _ in 0..text.chars().count() * 4 {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    if lock.lock().unwrap_or_else(|e| e.into_inner()).generation != generation {
                        break;
                    }
                }
                let mut voice = lock.lock().unwrap_or_else(|e| e.into_inner());
                if voice.generation == generation {
                    voice.busy = false;
                }
            }
        });
        Self {
            log: dir.join("spoken.txt"),
            state,
        }
    }

    fn add(&self, text: &str) {
        let (lock, ready) = &*self.state;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .push_back(text.to_owned());
        ready.notify_one();
    }
}

impl pr3_speech::Voice for ScriptedVoice {
    fn say(
        &self,
        text: &str,
        locale: Option<&str>,
        queue: bool,
    ) -> Result<(), pr3_speech::SpeechError> {
        let line = match locale {
            Some(other) if other != self.locale => {
                if !VOICES.contains(&other) {
                    return Err(pr3_speech::SpeechError::Unavailable(format!(
                        "no voice for {other} on this device"
                    )));
                }
                format!("said in {other}: {text}")
            }
            _ => format!("said: {text}"),
        };
        if !queue {
            pr3_speech::Voice::stop(self);
        }
        self.queue.add(&line);
        Ok(())
    }

    fn speaking(&self) -> bool {
        let voice = self.queue.state.0.lock().unwrap_or_else(|e| e.into_inner());
        voice.busy || !voice.waiting.is_empty()
    }

    fn stop(&self) {
        let log = &self.queue.log;
        let mut voice = self.queue.state.0.lock().unwrap_or_else(|e| e.into_inner());
        if voice.busy || !voice.waiting.is_empty() {
            log_line(log, "[stopped]");
        }
        voice.waiting.clear();
        voice.busy = false;
        voice.generation += 1;
    }
}
