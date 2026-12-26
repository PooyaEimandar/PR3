//! Writes the program a `create_canvas_app` call asks for, in a pass of its own: plain
//! JavaScript with a budget and sampling sized for code, rather than code escaped into
//! a tool call's JSON under a chat answer's 512 tokens. The app runs the result in an
//! isolated worker (`src/canvas-app.ts`).
use super::*;
use pr3_tool::canvas;

pub(crate) const REQUEST: RequestId = RequestId(u64::MAX - 4);
// Measured with `real_models_build_canvas_programs` and `test/canvas-check.ts`: without
// the shape below, the 2B and 4B models drew a grid in one place and read taps from
// another, drew the current player instead of the board, and never showed a winner.
// With a per-frame update in it, the 2B model passed the turn on every frame. Planning in
// a comment first and the turn's order took the 4B model from none of 8 working boards
// to 3 of 5; boards with holes and results that named no winner were the rest. Its
// snakes moved a cell a frame, dead before anyone could steer, and only by keys.
pub(crate) const PROMPT: &str = "You write one small, complete JavaScript program that runs in a canvas in PR3's chat. \
Reply with only the code: no Markdown fence, no HTML, no explanation.\n\
A global canvas, 360 by 360 pixels, is the whole screen. There are no HTML elements, buttons, CSS, alert, network, storage, imports or eval: \
draw every label, score and message on the canvas, and make it work by touch on a phone.\n\
Start with a short comment that plans the program: the state it keeps, where each thing is drawn, what a tap does and how it ends. \
Then write it in this shape:\n\
const ctx = canvas.getContext('2d');\n\
const W = canvas.width, H = canvas.height;\n\
let state;\n\
function reset() { state = { over: false /* and everything else the program knows */ }; }\n\
function tap(x, y) { /* what a tap at canvas pixels x, y does to state */ }\n\
function step() { /* only for things that move by themselves: move them one frame */ }\n\
function draw() {\n\
  ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, W, H);\n\
  /* draw everything from state */\n\
}\n\
canvas.addEventListener('pointerdown', e => { if (state.over) reset(); else tap(e.offsetX, e.offsetY); });\n\
function frame() { step(); draw(); requestAnimationFrame(frame); }\n\
reset(); frame();\n\
Rules: draw only reads state. A turn-based game changes state only in tap, and its step stays empty. \
For a board, keep the cells in one flat array filled with '' (Array(9).fill('') for 3 by 3), holding the marks themselves, \
and use one cell size for both drawing and taps: col = Math.floor(x / size), row = Math.floor(y / size), cell = row * cols + col; \
draw each mark at its cell's center, col * size + size / 2. \
Two players take turns on this device unless a computer player is asked for. \
A tap on an empty cell places the current player's mark, then checks every winning line and a full board, and only then passes the turn. \
When the game ends, set state.over and draw the result over the board in large text that names the winner, such as 'X wins', or says 'Draw'. \
Keep every label and the full board inside the 360 by 360 canvas. The next tap anywhere must reset the game without placing a mark. \
Use the pointerdown handler above for this and omit a separate restart button. \
Things that move by themselves move at a speed a person can follow: step moves them only once enough time has passed, \
such as every 150 milliseconds for a snake (compare performance.now() with the time of the last move). \
Phones have no keys, so steer by taps too: a tap left of, right of, above or below the center turns that way. \
For keys add document.addEventListener('keydown', e => ...) with e.key. \
Only if WebGPU is asked for, use navigator.gpu with canvas.getContext('webgpu'), and draw in 2D when navigator.gpu is missing. \
Keep it under 150 lines.";
/// Room for a small game: about 6 KiB of JavaScript. The context window still bounds it.
pub(crate) const MAX_TOKENS: u32 = 3072;
/// Longest error a tried program reports; it is the program's own words.
pub(crate) const MAX_ERROR_CHARS: usize = 300;
/// How long a turn waits to hear how its program started. The screen answers a second
/// after the program starts, at its first error, or once it ends one that froze, after
/// five seconds without an answer.
const TRIAL: std::time::Duration = std::time::Duration::from_secs(8);

/// The latest program this task built, to change rather than start again.
pub(super) fn latest(chat: &[(Timestamp, task::Entry)]) -> Option<(String, String)> {
    chat.iter().rev().find_map(|(_, entry)| match entry {
        task::Entry::Tool {
            name,
            success: true,
            output,
            ..
        } if name == canvas::NAME => canvas::parse(output),
        _ => None,
    })
}

/// What the writing pass is given: what to build, and the program to change if this
/// task has one. Whether the request changes that program or asks for another is left
/// to the writing pass, which sees both.
pub(super) fn brief(request: &canvas::Request, previous: Option<(String, String)>) -> String {
    let build = format!("Title: {}\nBuild: {}", request.title, request.request);
    match previous {
        Some((title, code)) => format!(
            "The current program, \"{title}\":\n{code}\n\nIf the request below changes this program, reply with the whole changed program. \
If it asks for a different one, write that one from the start.\n{build}"
        ),
        None => build,
    }
}

/// What the writing pass is given to fix a program that failed before it got going: the
/// program, its error, and the line the error names, then what was asked. The error is
/// the program's own words, as data.
pub(crate) fn repair(request: &canvas::Request, code: &str, error: &str) -> String {
    let line = error
        .rsplit_once("(line ")
        .and_then(|(_, n)| n.strip_suffix(')')?.parse::<usize>().ok())
        .and_then(|n| Some((n, code.lines().nth(n.checked_sub(1)?)?.trim())))
        .filter(|(_, text)| !text.is_empty())
        .map(|(n, text)| format!("\nLine {n} is: {text}"))
        .unwrap_or_default();
    format!(
        "This program was written for the request below, but it fails as soon as it runs.\n\n{code}\n\n\
The error: {error}{line}\n\n\
Reply with the whole program, fixed so that it runs and does what was asked.\n\
Title: {}\nBuild: {}",
        request.title, request.request
    )
}

/// The chat's reply once the program shows, without another model round.
pub(super) fn receipt(title: &str, utterance: &str) -> String {
    if utterance
        .chars()
        .any(|c| ('\u{0600}'..='\u{06ff}').contains(&c))
    {
        format!("«{title}» آماده است و در گفتگو اجرا می‌شود.")
    } else {
        format!("{title} is ready and running in the chat.")
    }
}

impl Host {
    /// Writes the program `arguments` ask for: the tool's result, or why there is none.
    /// Where a screen tries programs, one that fails before it gets going is written
    /// again once, with its error; the turn keeps the second, or the first if no second
    /// came of it, which then shows its error and Fix as before.
    pub(super) async fn write_canvas<F>(
        &self,
        session: SessionId,
        arguments: &str,
        on_event: &Arc<Mutex<F>>,
        mut deep: Option<&mut DeepTurn<'_>>,
    ) -> Result<ToolOutput, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        let failed = |reason: &str| Ok(Err(reason.to_owned()).into());
        let Ok(Value::Object(arguments)) = serde_json::from_str::<Value>(arguments) else {
            return failed("arguments must be a JSON object");
        };
        let request = match canvas::request(&arguments) {
            Ok(request) => request,
            Err(reason) => return failed(reason),
        };
        let previous = latest(self.tasks()?.chat_entries(session));
        let code = match self
            .write_program(
                session,
                brief(&request, previous),
                on_event,
                deep.as_deref_mut(),
            )
            .await?
        {
            Ok(code) => code,
            Err(reason) => return failed(&reason),
        };
        let code = match self
            .try_program(session, &request.title, &code, on_event)
            .await?
        {
            None => code,
            Some(error) => {
                if let Ok(mut emit) = on_event.lock() {
                    emit(TurnEvent::Progress {
                        text: "Fixing the program…".into(),
                    });
                }
                self.write_program(session, repair(&request, &code, &error), on_event, deep)
                    .await?
                    .unwrap_or(code)
            }
        };
        Ok(Ok(canvas::output(&request.title, &code)).into())
    }

    /// One writing pass: the program, or why there is none.
    async fn write_program<F>(
        &self,
        session: SessionId,
        brief: String,
        on_event: &Arc<Mutex<F>>,
        deep: Option<&mut DeepTurn<'_>>,
    ) -> Result<Result<String, String>, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        let inference = InferenceRequest {
            id: REQUEST,
            session,
            tools: Vec::new(),
            messages: vec![
                Message::new(Role::System, PROMPT.into(), now()),
                Message::new(Role::User, brief, now()),
            ],
        };
        let written = self
            .infer_step(inference, steps_only(on_event), deep)
            .await?;
        self.cancelled(session)?;
        Ok(match written {
            Ok(generation) => canvas::program(&generation.content).map_err(str::to_owned),
            Err(reason) => Err(format!("the program could not be written: {reason}")),
        })
    }

    /// Shows `code` to try where it will run and waits to hear how it started: the
    /// first error it hit before it got going, or `None`. Without a screen that tries
    /// programs, or with one that does not answer in time, it is taken as working.
    async fn try_program<F>(
        &self,
        session: SessionId,
        title: &str,
        code: &str,
        on_event: &Arc<Mutex<F>>,
    ) -> Result<Option<String>, HostError>
    where
        F: FnMut(TurnEvent) + Send + 'static,
    {
        if !self.tries_programs {
            return Ok(None);
        }
        let check = self.next_check.fetch_add(1, Ordering::Relaxed);
        let (answer, heard) = std::sync::mpsc::channel();
        self.program_checks
            .lock()
            .map_err(|_| HostError::Host("runtime state is unavailable".into()))?
            .insert(check, answer);
        if let Ok(mut emit) = on_event.lock() {
            emit(TurnEvent::Program {
                check,
                title: title.to_owned(),
                code: code.to_owned(),
            });
        }
        // Stop ends the wait too.
        let stop = self.tasks()?.cancellation(session).unwrap_or_default();
        let verdict = tauri::async_runtime::spawn_blocking(move || {
            let until = std::time::Instant::now() + TRIAL;
            while std::time::Instant::now() < until && !stop.load(Ordering::Acquire) {
                match heard.recv_timeout(std::time::Duration::from_millis(50)) {
                    Ok(verdict) => return verdict,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None
        })
        .await
        .map_err(|e| HostError::Host(format!("program trial failed: {e}")))?;
        if let Ok(mut checks) = self.program_checks.lock() {
            checks.remove(&check);
        }
        self.cancelled(session)?;
        Ok(verdict)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_written_from_the_task_s_latest_program() {
        let entry = |output: &str, success| {
            (
                Timestamp(0),
                task::Entry::Tool {
                    name: canvas::NAME.into(),
                    arguments: "{}".into(),
                    success,
                    output: output.into(),
                    sources: None,
                },
            )
        };
        let chat = [
            entry(&canvas::output("Old", "old();"), true),
            entry(&canvas::output("New", "draw();"), true),
            entry("the program could not be written", false),
        ];
        let previous = latest(&chat);
        assert_eq!(previous, Some(("New".into(), "draw();".into())));
        let request = canvas::Request {
            title: "New".into(),
            request: "Make the board red".into(),
        };
        let brief = brief(&request, previous);
        assert!(brief.starts_with("The current program, \"New\":\ndraw();\n"));
        assert!(brief.ends_with("Build: Make the board red"));
        assert_eq!(latest(&chat[2..]), None);
    }

    /// Asks for one program, then writes `programs` in turn, one per writing pass.
    struct Writer {
        programs: Vec<&'static str>,
        briefs: Mutex<Vec<String>>,
    }

    impl Backend for Writer {
        fn label(&self) -> String {
            "canvas fixture".into()
        }
        fn generate(
            &self,
            r: &InferenceRequest,
            _: &mut dyn FnMut(&str),
        ) -> Result<Generation, String> {
            if r.id == REQUEST {
                assert!(r.tools.is_empty());
                assert_eq!(r.messages[0].content, PROMPT);
                let mut briefs = self.briefs.lock().unwrap();
                briefs.push(r.messages[1].content.clone());
                let code = self.programs[briefs.len() - 1];
                return Ok(Generation {
                    content: format!("Here it is:\n```js\n{code}\n```"),
                    ..Generation::default()
                });
            }
            assert!(
                !r.messages.iter().any(|m| m.role == Role::Tool),
                "the model was asked again after the program"
            );
            Ok(Generation {
                tool_calls: vec![ProposedToolCall {
                    name: canvas::NAME.into(),
                    arguments: r#"{"title":"Tic-tac-toe","request":"A 2D tic-tac-toe"}"#.into(),
                }],
                ..Generation::default()
            })
        }
    }

    /// Runs one chat turn asking for tic-tac-toe; `on_event` sees every event with the
    /// host, to answer trials or stop the task.
    fn make_tic_tac_toe(
        programs: Vec<&'static str>,
        trials: bool,
        on_event: impl Fn(&Host, &TurnEvent) + Send + 'static,
    ) -> (Vec<Action>, Vec<TurnEvent>, Vec<String>) {
        let model = Arc::new(Writer {
            programs,
            briefs: Mutex::new(vec![]),
        });
        let store = Arc::new(Mutex::new(SqliteMemory::open_in_memory().unwrap()));
        let host = Host::new(model.clone(), vec![Box::new(canvas::CanvasApp)])
            .unwrap()
            .with_tasks(store, 30)
            .unwrap();
        let host = Arc::new(if trials {
            host.with_program_trials()
        } else {
            host
        });
        let events = Arc::new(Mutex::new(vec![]));
        let (sink, control) = (events.clone(), host.clone());
        let actions = tauri::async_runtime::block_on(host.send_chat(
            "Make a 2D tic-tac-toe".into(),
            Default::default(),
            0,
            move |e| {
                on_event(&control, &e);
                sink.lock().unwrap().push(e);
            },
        ))
        .unwrap();
        let events = std::mem::take(&mut *events.lock().unwrap());
        let briefs = model.briefs.lock().unwrap().clone();
        (actions, events, briefs)
    }

    fn shown(events: &[TurnEvent]) -> Vec<(String, String)> {
        events
            .iter()
            .filter_map(|e| match e {
                TurnEvent::Tool {
                    name,
                    success: true,
                    output,
                    ..
                } if name == canvas::NAME => canvas::parse(output),
                _ => None,
            })
            .collect()
    }

    fn tried(events: &[TurnEvent]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                TurnEvent::Program { code, .. } => Some(code.as_str()),
                _ => None,
            })
            .collect()
    }

    fn fixing(events: &[TurnEvent]) -> bool {
        events
            .iter()
            .any(|e| matches!(e, TurnEvent::Progress { text } if text == "Fixing the program…"))
    }

    #[test]
    fn a_requested_program_is_written_apart_and_shown_without_another_round() {
        let (actions, events, briefs) = make_tic_tac_toe(vec!["board();"], false, |_, _| {});
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::Reply { content, .. }
            if content == "Tic-tac-toe is ready and running in the chat."))
        );
        assert_eq!(shown(&events), [("Tic-tac-toe".into(), "board();".into())]);
        assert_eq!(briefs, ["Title: Tic-tac-toe\nBuild: A 2D tic-tac-toe"]);
        // A screen that does not try programs is never asked to.
        assert!(tried(&events).is_empty());
    }

    #[test]
    fn a_program_that_fails_to_start_is_written_again_once_with_its_error() {
        let (actions, events, briefs) =
            make_tic_tac_toe(vec!["draw();", "board();"], true, |host, e| {
                if let TurnEvent::Program { check, .. } = e {
                    let error = "ReferenceError: draw is not defined\n(line 1)";
                    host.program_checked(*check, Some(error.into())).unwrap();
                }
            });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::Reply { content, .. }
            if content == "Tic-tac-toe is ready and running in the chat."))
        );
        assert_eq!(tried(&events), ["draw();"]);
        assert!(fixing(&events));
        // Only the repaired program is shown and kept.
        assert_eq!(shown(&events), [("Tic-tac-toe".into(), "board();".into())]);
        assert_eq!(briefs.len(), 2);
        assert!(briefs[1].starts_with("This program was written for the request below"));
        assert!(briefs[1].contains("\n\ndraw();\n\n"));
        assert!(briefs[1].contains(
            "The error: ReferenceError: draw is not defined (line 1)\nLine 1 is: draw();"
        ));
        assert!(briefs[1].ends_with("Title: Tic-tac-toe\nBuild: A 2D tic-tac-toe"));
    }

    #[test]
    fn a_program_that_starts_is_kept_after_one_writing_pass() {
        let (_, events, briefs) = make_tic_tac_toe(vec!["board();"], true, |host, e| {
            if let TurnEvent::Program { check, .. } = e {
                // A blank error is no error.
                host.program_checked(*check, Some(" ".into())).unwrap();
            }
        });
        assert_eq!(tried(&events), ["board();"]);
        assert!(!fixing(&events));
        assert_eq!(shown(&events), [("Tic-tac-toe".into(), "board();".into())]);
        assert_eq!(briefs.len(), 1);
    }

    #[test]
    fn stop_ends_the_wait_for_a_trial() {
        let started = std::time::Instant::now();
        let (actions, events, briefs) = make_tic_tac_toe(vec!["board();"], true, |host, e| {
            if matches!(e, TurnEvent::Program { .. }) {
                let id = host.current_task().unwrap().unwrap().card.id;
                host.stop_task(SessionId(id)).unwrap();
            }
        });
        assert!(started.elapsed() < TRIAL / 2, "{:?}", started.elapsed());
        assert!(
            matches!(actions.as_slice(), [Action::Failed { reason, .. }] if reason == task::STOPPED)
        );
        assert!(shown(&events).is_empty());
        assert_eq!(briefs.len(), 1);
    }

    #[test]
    fn the_repair_brief_quotes_the_line_the_error_names() {
        let request = canvas::Request {
            title: "Snake".into(),
            request: "A snake game".into(),
        };
        let code = "let a = 1;\n\n  step();";
        let brief = repair(
            &request,
            code,
            "ReferenceError: step is not defined (line 3)",
        );
        assert!(brief.contains("(line 3)\nLine 3 is: step();\n\n"));
        for error in [
            "SyntaxError (line 2)",
            "TypeError (line 9)",
            "TypeError (line x)",
        ] {
            let brief = repair(&request, code, error);
            assert!(!brief.contains("\nLine "), "{error}");
            assert!(brief.contains(&format!("The error: {error}\n\n")));
        }
    }

    #[test]
    fn the_receipt_follows_the_user_s_script() {
        assert_eq!(
            receipt("Snake", "Make snake"),
            "Snake is ready and running in the chat."
        );
        assert!(receipt("Snake", "یک بازی مار بساز").contains("«Snake»"));
    }
}
