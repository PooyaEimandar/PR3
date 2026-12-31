//! Bundled GGUF backend for PR3.
//!
//! This crate is the only place that knows llama.cpp; the prompt format it writes and
//! reads comes from `pr3-prompt`, which a model server's node shares. Its public API —
//! [`Engine::load`], [`Engine::chat`], [`Engine::chat_with_tools`] and
//! [`Engine::read_ahead`] over PR3's own [`ChatMessage`] type — is deliberately small, so
//! llama.cpp and binding upgrades stay inside this crate (docs Sec. 4.3, ADR-003). It runs
//! Qwen3, Qwen3.5-family (3.5, 3.6, 3.8) and Qwen4 GGUFs, recognising which from the model's
//! own chat template. It wraps the `llama-cpp-2` bindings and needs no `unsafe` itself, except in
//! `voice`, behind its feature, which calls llama.cpp's speech generation for calls
//! directly because the bindings do not wrap it yet.
//!
//! Each engine keeps one llama.cpp context on its own thread, so a call only processes
//! the part of its prompt that earlier calls have not (see `cache`).

#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))] // tests may assert (clippy.toml)

mod cache;
mod session;
mod thoughts;
#[cfg(feature = "voice")]
pub mod voice;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

use llama_cpp_2::llama_backend::LlamaBackend;

pub use pr3_prompt::{
    AnswerSettings, CONCLUSION_REPORT_SCHEMA_KEY, COVERAGE_REPORT_SCHEMA_KEY, ChatMessage,
    ChatOutput, ChatRole, EngineError, PromptEvidence, PromptFormat, QUOTATION_REPORT_SCHEMA_KEY,
    REQUIRED_READ_SCHEMA_KEY, ToolCallText, ToolDef, saved_evidence_view,
};

use crate::session::{AnswerMode, Event, Job, Request};

/// llama.cpp's backend may be initialised once per process.
static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();

fn backend() -> Result<&'static LlamaBackend, EngineError> {
    BACKEND
        .get_or_init(|| {
            // llama.cpp logs heavily to stderr; keep it quiet unless asked.
            let verbose = std::env::var_os("PR3_LLAMA_LOGS").is_some();
            llama_cpp_2::send_logs_to_tracing(
                llama_cpp_2::LogOptions::default().with_logs_enabled(verbose),
            );
            LlamaBackend::init().map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| EngineError::Backend(e.clone()))
}

/// What [`Engine::read_ahead`] read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadAhead {
    /// The tokens the next call's prompt starts with: the conversation, and the
    /// question's opening.
    pub tokens: u32,
    /// Of those, the ones the context already held.
    pub reused_tokens: u32,
    /// Of those, the ones the context holds now: all, unless another call came first.
    pub read_tokens: u32,
}

/// A read-ahead the engine has queued; see [`Engine::read_ahead`].
pub struct ReadingAhead(mpsc::Receiver<Result<ReadAhead, EngineError>>);

impl ReadingAhead {
    /// Waits until the reading ends, done or given way to another call.
    pub fn wait(self) -> Result<ReadAhead, EngineError> {
        self.0
            .recv()
            .unwrap_or_else(|_| Err(EngineError::Decode("the model thread stopped".to_string())))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    /// Return fitted saved evidence to the caller for diagnostics. Off in normal
    /// app use; this never writes a log or changes the model's input.
    pub capture_prompt_evidence: bool,
    /// Context window in tokens: prompt plus answer.
    pub n_ctx: u32,
    /// Longest answer, in tokens.
    pub max_new_tokens: u32,
    /// Layers offloaded to the GPU (Metal/Vulkan). 0 means fully CPU: no layers, KV
    /// cache or individual operations go to the GPU.
    pub gpu_layers: u32,
    /// CPU threads for reading a prompt, which goes faster on more cores, unlike
    /// writing the answer a token at a time, which waits on memory; `None` for
    /// llama.cpp's own number, four, as for writing.
    pub prompt_threads: Option<u32>,
    /// Allow a reasoning block by default. The app leaves this off and uses
    /// [`Engine::answer_with_reasoning`] for individual complex questions.
    pub thinking: bool,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    /// Penalty for repeating a token already in the answer; 0 disables it.
    pub presence_penalty: f32,
    pub seed: u32,
}

impl Default for EngineConfig {
    /// The non-thinking sampling settings Qwen's model cards recommend.
    fn default() -> Self {
        Self {
            capture_prompt_evidence: false,
            n_ctx: 4096,
            max_new_tokens: 512,
            gpu_layers: 0,
            prompt_threads: None,
            thinking: false,
            temperature: 0.7,
            top_p: 0.8,
            top_k: 20,
            presence_penalty: 1.5,
            seed: 0,
        }
    }
}

/// How one step of deep work is answered: a turn the user agreed may take minutes (docs
/// RFC-004), on a computer. It gets a larger window, longer answers, and hidden reasoning
/// before every step, whose allowance ends in a decision instead of in nothing. The
/// default is what `bench/hard` measures with Qwen4-35B-A3B.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeepWork {
    /// Context window in tokens. Opened by the first step and kept until
    /// [`Engine::rest`].
    pub n_ctx: u32,
    /// Longest answer, or tool call, after the reasoning.
    pub max_new_tokens: u32,
    /// Longest reasoning on a new message, in tokens.
    pub max_thinking: u32,
    /// Longest reasoning after a tool result, and before an answer that was planned first.
    pub max_step_thinking: u32,
    pub temperature: f32,
    pub top_p: f32,
    pub presence_penalty: f32,
}

impl Default for DeepWork {
    /// With the sampling Qwen's model cards recommend for thinking.
    fn default() -> Self {
        Self {
            n_ctx: 65_536,
            max_new_tokens: 8_192,
            max_thinking: 16_384,
            max_step_thinking: 8_192,
            temperature: 1.0,
            top_p: 0.95,
            presence_penalty: 0.0,
        }
    }
}

impl DeepWork {
    fn settings(&self) -> AnswerSettings {
        AnswerSettings {
            max_new_tokens: Some(self.max_new_tokens),
            temperature: Some(self.temperature),
            presence_penalty: Some(self.presence_penalty),
        }
    }
}

/// How far a step of deep work is, in tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Reading what is new in the conversation, such as a tool's result.
    Reading { tokens: u32, of: u32 },
    /// Reasoning, which the user is not shown, within its allowance.
    Thinking { tokens: u32, of: u32 },
    /// Writing the answer or a tool call, reasoning included.
    Writing { tokens: u32 },
}

/// A loaded GGUF model. Calls are answered one at a time, in order.
pub struct Engine {
    label: String,
    format: PromptFormat,
    requests: Option<mpsc::Sender<Request>>,
    thread: Option<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Engine {
    /// Loads the model on the engine's own thread and waits until it is ready.
    pub fn load(path: &Path, config: EngineConfig) -> Result<Self, EngineError> {
        if !path.is_file() {
            return Err(EngineError::Load(format!("{} not found", path.display())));
        }
        let label = path.file_stem().map_or_else(
            || "local model".to_string(),
            |s| s.to_string_lossy().into_owned(),
        );
        let (ready, loaded) = mpsc::channel();
        let (requests, inbox) = mpsc::channel();
        let path = path.to_path_buf();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("pr3-llamacpp".to_string())
            .spawn(move || session::run(&path, config, &ready, &inbox, &stop_flag))
            .map_err(|e| EngineError::Backend(e.to_string()))?;
        match loaded.recv() {
            Ok(Ok(format)) => Ok(Self {
                label,
                format,
                requests: Some(requests),
                thread: Some(thread),
                stop,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(EngineError::Load("the model thread stopped".to_string()))
            }
        }
    }

    /// Model name for display, from the file name (e.g. "Qwen3.5-4B-Q4_K_M").
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The prompt format read from the model's chat template.
    pub fn format(&self) -> PromptFormat {
        self.format
    }

    /// Ends the answer in progress at its next token, or at the next part of its prompt
    /// while it still reads that, and makes every later call return
    /// [`EngineError::Stopped`]: for shutting down without waiting out a long generation.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Answers the conversation. `on_text` receives visible text as it is generated;
    /// the returned string is the complete visible answer.
    pub fn chat(
        &self,
        messages: &[ChatMessage],
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, EngineError> {
        self.chat_with_tools(messages, &[], on_text)
            .map(|out| out.text)
    }

    /// Like [`Engine::chat`], offering `tools`. Tool-call blocks are hidden from
    /// `on_text` and returned, unvalidated, in [`ChatOutput::tool_calls`].
    pub fn chat_with_tools(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        on_text: &mut dyn FnMut(&str),
    ) -> Result<ChatOutput, EngineError> {
        self.chat_with_tools_until(messages, tools, &mut |text| {
            on_text(text);
            true
        })
    }

    /// Like [`Engine::chat_with_tools`], but `on_text` decides whether to go on:
    /// returning `false` ends this answer at once with [`EngineError::Stopped`] and
    /// leaves the engine ready for the next call. For cancelling one request — a
    /// paired phone's, say — without stopping the engine.
    /// After tool use, drafts are withheld and the final answer is released as one
    /// chunk. `on_text` gets "" for every token it is not shown, such as reasoning, a
    /// tool call's body or a withheld draft, and for every part of the prompt read before
    /// the first token, so cancellation stays responsive; a caller that passes text on
    /// skips those.
    pub fn chat_with_tools_until(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        self.answer(messages, tools, None, AnswerSettings::default(), on_text)
    }

    /// Generate a tool-free response using a host-supplied GBNF grammar. The grammar
    /// applies to this request only. Callers must still validate the completed output:
    /// cancellation or the token budget can leave it incomplete, and syntax is not truth.
    pub fn chat_with_grammar_until(
        &self,
        messages: &[ChatMessage],
        grammar: &str,
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        self.answer(
            messages,
            &[],
            Some(grammar),
            AnswerSettings::default(),
            on_text,
        )
    }

    /// The general form of the calls above: `messages` with `tools` offered, under
    /// `grammar` if any (tool-free) and with `settings`, through the answer guard once
    /// tool results are in the conversation (see [`pr3_prompt::answer`]).
    pub fn answer(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        grammar: Option<&str>,
        settings: AnswerSettings,
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        pr3_prompt::answer(
            messages,
            tools,
            grammar,
            settings,
            on_text,
            &mut |messages, tools, grammar, settings, emit| {
                self.answer_once(
                    messages,
                    tools,
                    grammar,
                    AnswerMode::Standard(settings),
                    emit,
                    &mut |_| {},
                )
            },
        )
    }

    /// Answers a short step beside the conversation, such as what kind of question was
    /// just asked: `messages` are instructions that come back and the words they are
    /// about, without tools. The engine keeps where the instructions end, so the next such
    /// step reads only its words, and goes on with the conversation after it without
    /// reading that again. [`Engine::forget_steps`] frees what this takes.
    pub fn step(
        &self,
        messages: &[ChatMessage],
        grammar: Option<&str>,
        settings: AnswerSettings,
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        self.answer_once(
            messages,
            &[],
            grammar,
            AnswerMode::Step(settings),
            on_text,
            &mut |_| {},
        )
    }

    /// Frees what [`Engine::step`] keeps, once the engine has answered what was asked
    /// before. Returns at once.
    pub fn forget_steps(&self) {
        self.tell(Job::ForgetSteps);
    }

    /// Allow a bounded reasoning block for this conversational generation only.
    /// Tool results always take the normal guarded path. A model without a
    /// template-controlled reasoning block uses its ordinary chat settings.
    pub fn answer_with_reasoning(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        max_reasoning_tokens: u32,
        on_text: &mut dyn FnMut(&str) -> bool,
    ) -> Result<ChatOutput, EngineError> {
        if max_reasoning_tokens == 0
            || !self.format.opens_think(true)
            || !messages
                .iter()
                .rev()
                .find(|m| m.role != ChatRole::System)
                .is_some_and(|m| m.role == ChatRole::User && m.tool_calls.is_empty())
            || tools.iter().any(|t| t.report)
        {
            return self.chat_with_tools_until(messages, tools, on_text);
        }
        // A new question may follow an earlier tool exchange. Preserve the
        // guard and its private planning pass. Only the answer gets extra time.
        let guarded = messages.iter().any(|m| m.role == ChatRole::Tool);
        pr3_prompt::answer(
            messages,
            tools,
            None,
            AnswerSettings::default(),
            on_text,
            &mut |history, offered, grammar, settings, emit| {
                let mode = if guarded && !offered.is_empty() {
                    AnswerMode::Standard(settings)
                } else {
                    AnswerMode::Reason(max_reasoning_tokens)
                };
                self.answer_once(history, offered, grammar, mode, emit, &mut |_| {})
            },
        )
    }

    /// Answers one step of deep work through the same answer guard as
    /// [`answer`](Self::answer), thinking before each generation. `on_progress` hears how
    /// far it is, a few times a second. A report from saved sources is checked, not
    /// reasoned, so `tools` with one take the ordinary path.
    pub fn answer_deep(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        deep: &DeepWork,
        on_text: &mut dyn FnMut(&str) -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<ChatOutput, EngineError> {
        if tools.iter().any(|t| t.report) {
            return self.chat_with_tools_until(messages, tools, on_text);
        }
        let new_message = messages
            .iter()
            .rev()
            .find(|m| m.role != ChatRole::System)
            .is_some_and(|m| m.role == ChatRole::User);
        pr3_prompt::answer(
            messages,
            tools,
            None,
            AnswerSettings::default(),
            on_text,
            &mut |history, offered, grammar, _, emit| {
                // An answer pass without the tools it was planned with has its plan.
                let planned = offered.is_empty() && !tools.is_empty();
                let max_thinking = if !self.format.opens_think(true) {
                    0
                } else if new_message && !planned {
                    deep.max_thinking
                } else {
                    deep.max_step_thinking
                };
                let mode = AnswerMode::Deep(DeepWork {
                    max_thinking,
                    ..*deep
                });
                self.answer_once(history, offered, grammar, mode, emit, on_progress)
            },
        )
    }

    /// Ends deep work: the engine goes back to its own window and frees the memory of the
    /// larger one, once it has answered what was asked before. Returns at once.
    pub fn rest(&self) {
        self.tell(Job::Rest);
    }

    /// Ends a reading ahead ([`Engine::read_ahead`]) after the few dozen tokens it is at,
    /// keeping what it read, for something else that needs the processor. Returns at once.
    pub fn end_reading(&self) {
        self.tell(Job::EndReading);
    }

    /// Queues a job without a conversation or an answer.
    fn tell(&self, job: Job) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(Request {
                messages: Vec::new(),
                tools: Vec::new(),
                job,
            });
        }
    }

    fn answer_once(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        grammar: Option<&str>,
        mode: AnswerMode,
        on_text: &mut dyn FnMut(&str) -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<ChatOutput, EngineError> {
        let stopped = || EngineError::Decode("the model thread stopped".to_string());
        let (events, received) = mpsc::channel();
        let request = Request {
            messages: messages.to_vec(),
            tools: tools.to_vec(),
            job: Job::Answer {
                events,
                grammar: grammar.map(str::to_string),
                mode,
            },
        };
        self.requests
            .as_ref()
            .ok_or_else(stopped)?
            .send(request)
            .map_err(|_| stopped())?;
        for event in received {
            match event {
                // Dropping `received` makes the engine's next send fail, which ends the
                // answer at that token; the context stays consistent.
                Event::Text(text) if !on_text(&text) => return Err(EngineError::Stopped),
                Event::Text(_) => {}
                Event::Progress(progress) => on_progress(progress),
                Event::Done(result) => return result,
            }
        }
        Err(stopped())
    }

    /// Reads `messages` the way the next call, which adds a question after them and
    /// offers `tools`, will show them, so that call reads little more than its question:
    /// for the time the user spends writing it. With Qwen3.5 the last answer comes back
    /// without the reasoning block it was written after, so the next call would otherwise
    /// read it again. If the question's start is known already, `opening` holds it, such
    /// as a summary of what came before, and is read too, up to where the rest of the
    /// question could change how it is read; otherwise it is empty. Returns at once: the
    /// engine reads in the background, a few dozen tokens at a time, and gives way to any
    /// call that comes in, which then goes on from what was read. Dropping the handle
    /// does not end the reading.
    pub fn read_ahead(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        opening: &str,
    ) -> ReadingAhead {
        let (done, result) = mpsc::channel();
        let request = Request {
            messages: messages.to_vec(),
            tools: tools.to_vec(),
            job: Job::ReadAhead {
                opening: opening.to_string(),
                done,
            },
        };
        // If the thread has stopped, the request and its sender are dropped, and waiting
        // reports it.
        if let Some(requests) = &self.requests {
            let _ = requests.send(request);
        }
        ReadingAhead(result)
    }
}

impl Drop for Engine {
    /// Closing the queue ends the thread, which frees the context and then the model
    /// before this returns: llama.cpp's Metal backend aborts at process exit if model
    /// buffers are still alive.
    fn drop(&mut self) {
        self.stop();
        drop(self.requests.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
