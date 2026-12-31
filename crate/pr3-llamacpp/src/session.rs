//! The engine's own thread. It owns the model and one llama.cpp context for the engine's
//! whole life, so each call only processes the part of its prompt the context has not
//! already seen (see [`crate::cache`]). The context borrows the model, which is why both
//! live on this thread rather than in [`crate::Engine`]; when the engine is dropped the
//! thread ends and frees the context, then the model.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::context::session::{LlamaStateSeqFlags, SeqState};
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;

use crate::cache::{Cache, RECENT, RECENT_DEEP, Rewind};
use crate::thoughts::Thoughts;
use crate::{
    ChatMessage, ChatOutput, ChatRole, DeepWork, EngineConfig, EngineError, Progress, PromptFormat,
    ReadAhead, ToolDef, backend,
};

/// One call, sent from [`crate::Engine::chat_with_tools`] or [`crate::Engine::read_ahead`].
pub(crate) struct Request {
    pub messages: Vec<ChatMessage>,
    pub tools: Vec<ToolDef>,
    pub job: Job,
}

/// Kept on the queued request, never on the model or its shared context.
pub(crate) enum AnswerMode {
    Standard(crate::AnswerSettings),
    /// A short step beside the conversation (see [`crate::Engine::step`]).
    Step(crate::AnswerSettings),
    Reason(u32),
    /// One step of deep work, thinking first for at most [`DeepWork::max_thinking`].
    Deep(DeepWork),
}

pub(crate) enum Job {
    /// Answer, streaming the visible text.
    Answer {
        events: Sender<Event>,
        grammar: Option<String>,
        mode: AnswerMode,
    },
    /// Give back the memory of deep work's larger context.
    Rest,
    /// Give back what the steps beside the conversation keep.
    ForgetSteps,
    /// Nothing: as any job that comes in, it ends a reading ahead.
    EndReading,
    /// Only read the conversation, as the prompt of the next answer, whose question
    /// begins with `opening`, will show it.
    ReadAhead {
        opening: String,
        done: Sender<Result<ReadAhead, EngineError>>,
    },
}

/// How many tokens reading ahead processes at once. Before each batch it gives way to any
/// call that has come in, so a call waits for at most one batch, which it needs anyway
/// when it continues the conversation.
const READ_AHEAD_BATCH: usize = 32;

/// How many tokens of an answer's prompt are read at once. Before each batch the caller
/// may stop the answer, so Stop waits for at most one batch, not for a whole page of web
/// results. On a GPU this is llama.cpp's own step (`n_ubatch`), so nothing changes there.
const PROMPT_BATCH: usize = 512;
/// The same on a CPU, as on Android, which reads several times slower. Reading 931 tokens
/// took about 2% longer this way (Qwen3.5-2B, six threads of a Mac).
const CPU_PROMPT_BATCH: usize = 128;

/// How much memory the instructions of steps beside the conversation may take together, in
/// bytes; the latest are always kept. One takes about 52 MB with Qwen3.5-4B, nearly all of
/// it the recurrent state, and a call uses up to four.
const STEP_BYTES: usize = 256 * 1024 * 1024;
/// The largest conversation set aside for a step, in bytes. A larger one, as deep work
/// makes, would take longer to copy than its beginning takes to read again.
const ASIDE_BYTES: usize = 512 * 1024 * 1024;

/// Ends a step's thinking once its allowance is used up, so the step still ends in a
/// decision. In the model's own voice, as Qwen's guide to thinking budgets suggests.
const DECIDE: &str = "\n\nI have used my thinking time for this step. I decide now, from what \
    I have worked out: I either call the tool that takes the next step, or give the answer.\n";
/// How many written tokens apart deep work reports how far it is.
const PROGRESS_EVERY: u32 = 16;

pub(crate) enum Event {
    Text(String),
    Progress(Progress),
    Done(Result<ChatOutput, EngineError>),
}

/// The thread's body: loads the model, reports the prompt format (or the error) on
/// `ready`, then answers requests until the engine closes the queue. Once `stop` is set
/// every answer ends at the next token.
pub(crate) fn run(
    path: &Path,
    config: EngineConfig,
    ready: &Sender<Result<PromptFormat, EngineError>>,
    requests: &Receiver<Request>,
    stop: &AtomicBool,
) {
    let model = match load(path, &config) {
        Ok(model) => model,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let mut session = match Session::new(&model, config) {
        Ok(session) => session,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if ready.send(Ok(session.format)).is_err() {
        return;
    }
    let mut waiting = None;
    while let Some(request) = waiting.take().or_else(|| requests.recv().ok()) {
        let Request {
            messages,
            tools,
            job,
        } = request;
        match job {
            Job::Answer {
                events,
                grammar,
                mode,
            } => {
                // A caller that stopped listening ends its answer early.
                let mut on_text = |text: &str| events.send(Event::Text(text.to_string())).is_ok();
                let mut on_progress = |progress| {
                    let _ = events.send(Event::Progress(progress));
                };
                let result = session.answer(
                    &messages,
                    &tools,
                    grammar.as_deref(),
                    mode,
                    &mut on_text,
                    &mut on_progress,
                    stop,
                );
                // The context may be part-way through a batch; start clean next time. An
                // answer is stopped only between batches, so what it read is kept.
                if matches!(result, Err(EngineError::Decode(_))) {
                    session.reset();
                }
                let _ = events.send(Event::Done(result));
            }
            Job::ForgetSteps => session.forget_steps(),
            Job::EndReading => {}
            Job::Rest => {
                session.thoughts.clear();
                let n_ctx = session.config.n_ctx;
                if session.n_ctx > n_ctx {
                    // Failing leaves the larger one, which answers as well.
                    let _ = session.open(n_ctx);
                }
            }
            Job::ReadAhead { opening, done } => {
                // Any other call ends the reading, keeping what was read, and goes next.
                let mut go_on = || {
                    if stop.load(Ordering::Relaxed) {
                        return false;
                    }
                    match requests.try_recv() {
                        Ok(next) => {
                            waiting = Some(next);
                            false
                        }
                        Err(TryRecvError::Empty) => true,
                        Err(TryRecvError::Disconnected) => false,
                    }
                };
                let result = session.read_ahead(&messages, &tools, &opening, &mut go_on);
                // It stops only between batches, so the context is otherwise consistent.
                if matches!(result, Err(EngineError::Decode(_))) {
                    session.reset();
                }
                let _ = done.send(result);
            }
        }
    }
}

fn load(path: &Path, config: &EngineConfig) -> Result<LlamaModel, EngineError> {
    let params = LlamaModelParams::default().with_n_gpu_layers(config.gpu_layers);
    LlamaModel::load_from_file(backend()?, path, &params)
        .map_err(|e| EngineError::Load(e.to_string()))
}

/// A context of `n_ctx` tokens on `model`.
fn context<'m>(
    model: &'m LlamaModel,
    config: &EngineConfig,
    n_ctx: u32,
) -> Result<LlamaContext<'m>, EngineError> {
    let mut params = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(n_ctx))
        .with_n_batch(config.n_ctx);
    if let Some(threads) = config.prompt_threads {
        params = params.with_n_threads_batch(i32::try_from(threads.max(1)).unwrap_or(4));
    }
    if config.gpu_layers == 0 {
        // Otherwise llama.cpp still offloads the KV cache and large operations to
        // the GPU, which is wrong where the GPU is unusable (iOS simulator).
        params = params.with_offload_kqv(false).with_op_offload(false);
    }
    model
        .new_context(backend()?, params)
        .map_err(|e| EngineError::Load(e.to_string()))
}

struct Session<'m> {
    model: &'m LlamaModel,
    ctx: LlamaContext<'m>,
    /// The window `ctx` was opened with: the config's, or more during deep work.
    n_ctx: u32,
    format: PromptFormat,
    config: EngineConfig,
    cache: Cache<LlamaToken, SeqState>,
    /// Hybrid and recurrent models cannot cut their state back to an arbitrary
    /// position, so they rewind to checkpoints instead.
    needs_checkpoints: bool,
    /// The context right after the system turn of the last call that offered tools, kept
    /// whole, so a prompt that starts with it reads only what follows, even after a call
    /// that started otherwise, such as a task's summary, which offers none.
    prefix: Option<Prefix>,
    /// The same for the steps beside the conversation, whose instructions come back with
    /// other words after them; the latest last.
    steps: Vec<Prefix>,
    /// The conversation, while the context holds such a step.
    aside: Option<Aside>,
    /// What the model thought before each step of deep work, until it ends.
    thoughts: Thoughts,
}

/// A system turn's tokens and the context's whole state after them: the attention cache
/// and any recurrent state.
struct Prefix {
    tokens: Vec<LlamaToken>,
    state: SeqState,
}

/// The context's whole state and what it held, to go on from later.
struct Aside {
    cache: Cache<LlamaToken, SeqState>,
    state: SeqState,
}

/// Which system turn to keep the context after, while a prompt is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// The conversation's, with its tools.
    Conversation,
    /// The instructions of a step beside it.
    Step,
    Nothing,
}

impl Keep {
    /// A call without tools, such as a summary, leaves the conversation's alone.
    fn offering(tools: &[ToolDef]) -> Self {
        if tools.is_empty() {
            Self::Nothing
        } else {
            Self::Conversation
        }
    }
}

/// A tokenized prompt and the positions to checkpoint at while processing it.
struct Prompt {
    tokens: Vec<LlamaToken>,
    checkpoints: Vec<usize>,
    /// Where the system turn ends, if there is one.
    system_end: Option<usize>,
    evidence: Option<crate::PromptEvidence>,
    report_grammar: Option<String>,
}

impl<'m> Session<'m> {
    fn new(model: &'m LlamaModel, config: EngineConfig) -> Result<Self, EngineError> {
        let template = model
            .chat_template(None)
            .map_err(|e| EngineError::Template(e.to_string()))?;
        let format = template
            .as_c_str()
            .to_str()
            .ok()
            .and_then(PromptFormat::detect)
            .ok_or_else(|| {
                EngineError::Template(
                    "unsupported model: PR3 runs Qwen3, Qwen3.5-family and Qwen4 GGUFs".to_string(),
                )
            })?;

        let ctx = context(model, &config, config.n_ctx)?;

        Ok(Self {
            model,
            ctx,
            n_ctx: config.n_ctx,
            format,
            config,
            cache: Cache::new(),
            needs_checkpoints: model.is_recurrent() || model.is_hybrid(),
            prefix: None,
            steps: Vec::new(),
            aside: None,
            thoughts: Thoughts::default(),
        })
    }

    /// Goes on in an empty context of `n_ctx` tokens; if there is no memory for it, in the
    /// one it has. The kept system turn stays useful in either.
    fn open(&mut self, n_ctx: u32) -> Result<(), EngineError> {
        self.ctx =
            context(self.model, &self.config, n_ctx).map_err(|_| EngineError::NoRoom { n_ctx })?;
        self.n_ctx = n_ctx;
        self.cache.clear();
        self.aside = None;
        Ok(())
    }

    /// Makes room for a step beside the conversation, which is kept to go on from.
    fn step_aside(&mut self) {
        if self.aside.is_some() {
            return;
        }
        let bytes = self
            .ctx
            .state_seq_get_size_ext(0, LlamaStateSeqFlags::empty());
        if !self.cache.tokens.is_empty()
            && bytes <= ASIDE_BYTES
            && let Ok(state) = self.ctx.state_seq_get(0, LlamaStateSeqFlags::empty())
        {
            self.aside = Some(Aside {
                cache: std::mem::replace(&mut self.cache, Cache::new()),
                state,
            });
        }
        self.reset();
    }

    /// Goes on with the conversation where a step left it, if there was one. Failing
    /// only costs the time to read it again.
    fn come_back(&mut self) {
        let Some(Aside { cache, state }) = self.aside.take() else {
            return;
        };
        self.reset();
        if self.ctx.state_seq_set(&state, 0).is_ok() {
            self.cache = cache;
        } else {
            self.reset();
        }
    }

    fn forget_steps(&mut self) {
        self.come_back();
        self.steps.clear();
    }

    /// The context right after the instructions of the step `prompt`, if they are kept.
    /// Returns how many tokens it then holds.
    fn restore_step(&mut self, prompt: &[LlamaToken]) -> usize {
        self.reset();
        let Some(at) = self
            .steps
            .iter()
            .position(|p| prompt.len() > p.tokens.len() && prompt.starts_with(&p.tokens))
        else {
            return 0;
        };
        let step = self.steps.remove(at);
        let kept = if self.ctx.state_seq_set(&step.state, 0).is_ok() {
            self.cache.tokens.clone_from(&step.tokens);
            step.tokens.len()
        } else {
            self.reset();
            0
        };
        if kept > 0 {
            self.steps.push(step);
        }
        kept
    }

    /// Keeps the context as it is, right after a step's instructions `tokens`, and lets
    /// the oldest others go when they take too much memory together.
    fn keep_step(&mut self, tokens: &[LlamaToken]) {
        if let Ok(state) = self.ctx.state_seq_get(0, LlamaStateSeqFlags::empty()) {
            self.steps.push(Prefix {
                tokens: tokens.to_vec(),
                state,
            });
        }
        let mut bytes: usize = self.steps.iter().map(|p| p.state.byte_len()).sum();
        while bytes > STEP_BYTES && self.steps.len() > 1 {
            bytes -= self.steps.remove(0).state.byte_len();
        }
    }

    fn reset(&mut self) {
        self.ctx.clear_kv_cache();
        self.cache.clear();
    }

    /// Brings the context in line with `prompt`, keeping as much of it as still
    /// matches. Returns how many prompt tokens are already processed.
    fn reuse(&mut self, prompt: &[LlamaToken]) -> usize {
        let plan = self.cache.plan(prompt, !self.needs_checkpoints);
        let keeps = match plan {
            Rewind::None => self.cache.tokens.len(),
            Rewind::Trim { to } => to,
            Rewind::Restore { index } => self.cache.checkpoints.get(index).map_or(0, |c| c.pos),
            Rewind::Clear => 0,
        };
        let from_prefix = self.prefix.as_ref().is_some_and(|p| {
            keeps < p.tokens.len() && prompt.len() > p.tokens.len() && prompt.starts_with(&p.tokens)
        });
        if from_prefix {
            return self.restore_prefix();
        }
        let kept = match plan {
            Rewind::None => Some(self.cache.tokens.len()),
            Rewind::Trim { to } => self.cut(to).then_some(to),
            Rewind::Restore { index } => {
                let restored = match self.cache.checkpoints.get(index) {
                    Some(c) => self.ctx.state_seq_set(&c.state, 0).is_ok().then_some(c.pos),
                    None => None,
                };
                // The restored state already ends at the checkpoint; this trims the
                // attention cache to match.
                restored.filter(|&pos| self.cut(pos))
            }
            Rewind::Clear => None,
        };
        match kept {
            Some(pos) => {
                self.cache.truncate(pos);
                pos
            }
            None => {
                self.reset();
                0
            }
        }
    }

    /// Puts the context back as it was right after the kept system turn. Returns how many
    /// tokens it then holds: none if that failed.
    fn restore_prefix(&mut self) -> usize {
        self.reset();
        let restored = match &self.prefix {
            Some(p) => self
                .ctx
                .state_seq_set(&p.state, 0)
                .is_ok()
                .then(|| p.tokens.clone()),
            None => None,
        };
        let Some(tokens) = restored else {
            self.reset();
            return 0;
        };
        self.cache.tokens = tokens;
        // The checkpoint a hybrid model rewinds to when a later prompt differs after it.
        let _ = self.checkpoint();
        self.cache.tokens.len()
    }

    /// Saves the state a hybrid model needs to come back to where the context ends now.
    fn checkpoint(&mut self) -> Result<(), EngineError> {
        if self.needs_checkpoints {
            let state = self
                .ctx
                .state_seq_get(0, LlamaStateSeqFlags::PARTIAL_ONLY)
                .map_err(|e| EngineError::Decode(e.to_string()))?;
            let recent = if self.n_ctx > self.config.n_ctx {
                RECENT_DEEP
            } else {
                RECENT
            };
            self.cache.add_checkpoint(state, recent);
        }
        Ok(())
    }

    /// Keeps the context as it is, right after the system turn `tokens`, unless it is
    /// kept already. Only a copy, so failing to make one changes nothing.
    fn keep_prefix(&mut self, tokens: &[LlamaToken]) {
        if self.prefix.as_ref().is_some_and(|p| p.tokens == tokens) {
            return;
        }
        if let Ok(state) = self.ctx.state_seq_get(0, LlamaStateSeqFlags::empty()) {
            self.prefix = Some(Prefix {
                tokens: tokens.to_vec(),
                state,
            });
        }
    }

    /// Drops everything the context holds from position `to` on.
    fn cut(&mut self, to: usize) -> bool {
        u32::try_from(to).is_ok_and(|to| {
            self.ctx
                .clear_kv_cache_seq(Some(0), Some(to), None)
                .unwrap_or(false)
        })
    }

    /// Processes `tokens` as positions `from..`, with logits for the last one only if
    /// `logits_last`.
    fn decode(
        &mut self,
        batch: &mut LlamaBatch,
        tokens: &[LlamaToken],
        from: usize,
        logits_last: bool,
    ) -> Result<(), EngineError> {
        batch.clear();
        let last = tokens.len().saturating_sub(1);
        for (i, token) in tokens.iter().enumerate() {
            batch
                .add(*token, pos(from + i)?, &[0], logits_last && i == last)
                .map_err(|e| EngineError::Decode(e.to_string()))?;
        }
        self.ctx
            .decode(batch)
            .map_err(|e| EngineError::Decode(e.to_string()))?;
        self.cache.tokens.extend_from_slice(tokens);
        Ok(())
    }

    /// Answers `messages`. `on_text` gets visible text as it is generated, and "" while
    /// the prompt is read, and returns false to end the answer early. Only deep work
    /// reports to `on_progress`.
    #[allow(clippy::too_many_arguments)] // one caller, one request
    fn answer(
        &mut self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        grammar: Option<&str>,
        mode: AnswerMode,
        on_text: &mut dyn FnMut(&str) -> bool,
        on_progress: &mut dyn FnMut(Progress),
        stop: &AtomicBool,
    ) -> Result<ChatOutput, EngineError> {
        let model = self.model;
        let vocab = model.vocab();
        let step = matches!(mode, AnswerMode::Step(_));
        let (settings, limit, deep) = match mode {
            AnswerMode::Standard(settings) | AnswerMode::Step(settings) => (settings, 0, None),
            AnswerMode::Reason(limit) => (crate::AnswerSettings::default(), limit as usize, None),
            AnswerMode::Deep(deep) => (deep.settings(), deep.max_thinking as usize, Some(deep)),
        };
        if let Some(deep) = &deep
            && self.n_ctx < deep.n_ctx
        {
            self.open(deep.n_ctx)?;
        }
        // Any other request answers as it would in the engine's own window, also while a
        // larger one is open.
        let n_ctx = if deep.is_some() {
            self.n_ctx
        } else {
            self.config.n_ctx
        } as usize;
        let mut thinking = self.config.thinking || limit > 0;
        // The steps of deep work go on from what was thought before the earlier ones. The
        // answer to the user, which gets no tools, is written from the results alone.
        let keeps_thoughts = deep.is_some() && !tools.is_empty();
        let mut recalled = Vec::new();
        let messages = if keeps_thoughts {
            recalled.extend_from_slice(messages);
            self.thoughts.recall(&mut recalled);
            &recalled
        } else {
            messages
        };
        let mut prompt = self.prompt_for(messages, tools, thinking, deep.as_ref())?;
        let visible_budget = settings
            .max_new_tokens
            .unwrap_or(self.config.max_new_tokens) as usize;
        let mut closing = Vec::new();
        let mut allowance = 0;
        if limit > 0 {
            // Use the same trusted delimiters as the template. Never displace
            // the user's input or the reserved answer just to fit more thought.
            closing = if self.format == PromptFormat::Qwen4 {
                vocab.tokenize(b"</think>", false, true)
            } else {
                vocab.tokenize(b"\n\n</think>\n\n", false, true)
            };
            if deep.is_some() && !closing.is_empty() {
                let mut decide = vocab.tokenize(DECIDE.as_bytes(), false, false);
                decide.append(&mut closing);
                closing = decide;
            }
            allowance = limit
                .min(n_ctx.saturating_sub(prompt.tokens.len() + visible_budget + closing.len()));
            if allowance == 0 || closing.is_empty() {
                thinking = false;
                allowance = 0;
                prompt = self.prompt_for(messages, tools, thinking, deep.as_ref())?;
            }
        }
        let mut batch = LlamaBatch::new(n_ctx, 1);

        // Process only what the context has not seen.
        let (reused, keep) = if step {
            self.step_aside();
            // Nothing goes on from a step.
            prompt.checkpoints.clear();
            (self.restore_step(&prompt.tokens), Keep::Step)
        } else {
            self.come_back();
            (self.reuse(&prompt.tokens), Keep::offering(tools))
        };
        let to = prompt.tokens.len();
        let batch_size = if self.config.gpu_layers == 0 {
            CPU_PROMPT_BATCH
        } else {
            PROMPT_BATCH
        };
        let total = to - reused;
        let mut batches = 0;
        let read = self.fill(
            &mut batch,
            &prompt,
            reused..to,
            keep,
            batch_size,
            &mut || {
                if deep.is_some() {
                    on_progress(Progress::Reading {
                        tokens: count(total.min(batches * batch_size)),
                        of: count(total),
                    });
                    batches += 1;
                }
                !stop.load(Ordering::Relaxed) && on_text("")
            },
        )?;
        if read < to {
            return Err(EngineError::Stopped);
        }
        let evidence = prompt.evidence;
        let report_grammar = prompt.report_grammar;
        let grammar = grammar.or(report_grammar.as_deref());
        let prompt = prompt.tokens;

        let mut samplers = Vec::new();
        if let Some(grammar) = grammar {
            // Constrain logits BEFORE top-k/top-p can discard all valid tokens.
            // A bad grammar fails closed; never fall back to unconstrained output.
            samplers.push(
                LlamaSampler::grammar(model, grammar, "root")
                    .map_err(|e| EngineError::Decode(format!("invalid response grammar: {e}")))?,
            );
        }
        samplers.extend([
            // Over the answer so far, as vLLM applies Qwen's recommended penalty.
            LlamaSampler::penalties(
                model.n_vocab(),
                64,
                1.0,
                0.0,
                settings
                    .presence_penalty
                    .unwrap_or(self.config.presence_penalty),
            ),
            LlamaSampler::top_k(self.config.top_k),
            LlamaSampler::top_p(deep.map_or(self.config.top_p, |d| d.top_p), 1),
            LlamaSampler::temp(settings.temperature.unwrap_or(self.config.temperature)),
            LlamaSampler::dist(self.config.seed),
        ]);
        let mut sampler = LlamaSampler::chain_simple(samplers);

        // Model bytes → UTF-8 → hide a leading <think> block → pull out <tool_call>s.
        let mut output = pr3_prompt::Output::new(self.format, thinking);
        let mut answer = String::new();
        // Hidden text (reasoning, a tool call's body) still asks `on_text` whether to go
        // on, with "", so a Stop meanwhile ends the answer at the next token.
        let mut emit = |visible: String, answer: &mut String| -> bool {
            answer.push_str(&visible);
            on_text(&visible)
        };

        let mut remaining = visible_budget.min(n_ctx.saturating_sub(prompt.len()));
        let mut completion_tokens = 0u32;
        let mut truncated = true;
        // Where the context holds the end of the reasoning.
        let mut thought = None;
        while remaining > 0 {
            if stop.load(Ordering::Relaxed) {
                return Err(EngineError::Stopped);
            }
            let reasoning = allowance > 0 && output.is_thinking();
            if deep.is_some() && completion_tokens.is_multiple_of(PROGRESS_EVERY) {
                on_progress(if reasoning {
                    Progress::Thinking {
                        tokens: completion_tokens,
                        of: count(allowance),
                    }
                } else {
                    Progress::Writing {
                        tokens: completion_tokens,
                    }
                });
            }
            // Do not let an unfinished reasoning block consume the answer.
            // Feed the delimiter to both the model and the streaming filter.
            let exhausted = reasoning && completion_tokens as usize >= allowance;
            let token = (!exhausted).then(|| sampler.sample(&self.ctx, batch.n_tokens() - 1));
            if reasoning && token.is_none_or(|t| vocab.is_eog(t)) {
                if !emit(output.push(b"</think>"), &mut answer) {
                    return Err(EngineError::Stopped);
                }
                self.decode(&mut batch, &closing, self.cache.tokens.len(), true)?;
                self.checkpoint()?;
                thought = Some(self.cache.tokens.len());
                continue;
            }
            let Some(token) = token else { break };
            if vocab.is_eog(token) {
                truncated = false;
                break;
            }
            // Qwen4 marks call and reasoning delimiters as control tokens.
            // Pass only those through to the filters. A turn marker still stops.
            let control = vocab.is_control(token);
            let piece = vocab.token_to_piece(token, control, None);
            if control && !self.format.output_tag(&piece) {
                truncated = false;
                break;
            }
            completion_tokens += 1;
            if !reasoning {
                remaining -= 1;
            }
            let more = emit(output.push(&piece), &mut answer);
            let position = self.cache.tokens.len();
            self.decode(&mut batch, &[token], position, true)?;
            if reasoning && !output.is_thinking() {
                self.checkpoint()?;
                thought = Some(self.cache.tokens.len());
            }
            if !more {
                truncated = false;
                break;
            }
        }
        // An answer that ends exactly at the limit is whole.
        if truncated && completion_tokens > 0 {
            let next = sampler.sample(&self.ctx, batch.n_tokens() - 1);
            truncated = !vocab.is_eog(next)
                && (!vocab.is_control(next)
                    || self
                        .format
                        .output_tag(&vocab.token_to_piece(next, true, None)));
        }
        for rest in output.finish() {
            let _ = emit(rest, &mut answer);
        }

        let tool_calls = output.calls(tools);
        if keeps_thoughts
            && !truncated
            && !tool_calls.is_empty()
            && let Some(written) = thought.and_then(|end| self.cache.tokens.get(prompt.len()..end))
        {
            let text: Vec<u8> = written
                .iter()
                .flat_map(|&t| vocab.token_to_piece(t, true, None))
                .collect();
            let reasoning = pr3_prompt::Reasoning {
                text: String::from_utf8_lossy(&text).into_owned(),
                tokens: written.iter().map(|t| t.0).collect(),
            };
            self.thoughts.keep(messages, &tool_calls, reasoning);
        }

        Ok(ChatOutput {
            prompt_evidence: evidence.into_iter().collect(),
            inference_passes: 1,
            first_pass_prompt_tokens: count(prompt.len()),
            first_pass_reused_tokens: count(reused),
            text: answer.trim().to_string(),
            tool_calls,
            prompt_tokens: count(prompt.len()),
            reused_tokens: count(reused),
            completion_tokens,
            truncated,
        })
    }

    /// Reads `messages` as the prompt of the next call, which adds a question after them
    /// that begins with `opening` and offers `tools`, will show them, so that call reads
    /// little more than the rest of its question. Goes [`READ_AHEAD_BATCH`] tokens at a
    /// time and ends early, keeping what it read, once `go_on` says so.
    fn read_ahead(
        &mut self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        opening: &str,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<ReadAhead, EngineError> {
        // Two such questions that go on differently share the tokens every one of them
        // will: up to where the rest of a question could change how its opening is read.
        let question = |rest: &str| {
            let mut next = messages.to_vec();
            next.push(ChatMessage::new(ChatRole::User, format!("{opening}{rest}")));
            self.prompt_tokens(&next, tools)
        };
        let prompt = question("x")?;
        let ahead = question("1")?
            .tokens
            .iter()
            .zip(&prompt.tokens)
            .take_while(|(a, b)| a == b)
            .count();
        // Against the whole prompt, so a context that already holds the conversation is
        // not cut back to read its last token again.
        self.come_back();
        let reused = self.reuse(&prompt.tokens).min(ahead);
        let mut batch = LlamaBatch::new(READ_AHEAD_BATCH, 1);
        let read = self.fill(
            &mut batch,
            &prompt,
            reused..ahead,
            Keep::offering(tools),
            READ_AHEAD_BATCH,
            go_on,
        )?;
        Ok(ReadAhead {
            tokens: count(ahead),
            reused_tokens: count(reused),
            read_tokens: count(read),
        })
    }

    /// Processes the prompt's tokens in `range`, at most `batch_size` at once,
    /// checkpointing on the way and keeping the context after a system turn it has not
    /// kept yet, as `keep` says. Logits come only for the prompt's last token. Before each
    /// batch `go_on` may end it early; returns where it got to.
    fn fill(
        &mut self,
        batch: &mut LlamaBatch,
        prompt: &Prompt,
        range: std::ops::Range<usize>,
        keep: Keep,
        batch_size: usize,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<usize, EngineError> {
        if range.is_empty() {
            return Ok(range.start);
        }
        let mut marks: Vec<usize> = prompt
            .checkpoints
            .iter()
            .copied()
            .chain(prompt.system_end)
            .collect();
        marks.sort_unstable();
        marks.dedup();
        marks.retain(|p| range.start < *p && *p < range.end);
        let mut start = range.start;
        for end in marks.into_iter().chain(std::iter::once(range.end)) {
            while start < end {
                if !go_on() {
                    return Ok(start);
                }
                let upto = end.min(start + batch_size.max(1));
                let tokens = prompt.tokens.get(start..upto).unwrap_or_default();
                self.decode(batch, tokens, start, upto == prompt.tokens.len())?;
                start = upto;
            }
            if prompt.checkpoints.contains(&end) {
                self.checkpoint()?;
            }
            if prompt.system_end == Some(end) {
                let system = prompt.tokens.get(..end).unwrap_or_default();
                match keep {
                    Keep::Conversation => self.keep_prefix(system),
                    Keep::Step => self.keep_step(system),
                    Keep::Nothing => {}
                }
            }
        }
        Ok(start)
    }

    /// Tokenizes a rendered prompt, each piece on its own. Only template delimiters
    /// may become control tokens. Message text is tokenized as text, so a
    /// message containing `<|im_start|>` cannot open a turn, and the tags in the user's
    /// words and tool results come split across pieces, so they never become their
    /// tokens either. Hybrid models also get their checkpoint positions: after the
    /// system turn and after the last question.
    fn tokenize(&self, rendered: &pr3_prompt::Rendered) -> Prompt {
        let vocab = self.model.vocab();
        let mut tokens = Vec::new();
        let mut ends = vec![0];
        for (i, piece) in rendered.pieces.iter().enumerate() {
            match &piece.reasoning {
                Some(reasoning) => tokens.extend(reasoning.tokens.iter().copied().map(LlamaToken)),
                None => tokens.extend(vocab.tokenize(piece.text.as_bytes(), i == 0, piece.control)),
            }
            ends.push(tokens.len());
        }
        let mut checkpoints: Vec<usize> = if self.needs_checkpoints {
            // What follows the last tool result (a host status, the temporary user
            // continuation, the answer's opening) is not replayed as history. Save the
            // shared prefix before it so the next tool round does not have to re-read all
            // previous results. Cache retention stays bounded.
            [
                rendered.system_end,
                rendered.query_end,
                rendered.continuation_start,
            ]
            .into_iter()
            .flatten()
            .filter_map(|n| ends.get(n).copied())
            .collect()
        } else {
            Vec::new()
        };
        checkpoints.dedup();
        let system_end = rendered.system_end.and_then(|n| ends.get(n).copied());
        Prompt {
            tokens,
            checkpoints,
            system_end,
            evidence: None,
            report_grammar: None,
        }
    }

    fn capture_evidence(
        &self,
        mut prompt: Prompt,
        messages: &[&ChatMessage],
        tools: &[ToolDef],
        thinking: bool,
    ) -> Prompt {
        prompt.report_grammar = pr3_prompt::report_grammar(messages, tools, self.format, thinking);
        if self.config.capture_prompt_evidence {
            let report = tools.iter().any(|tool| tool.report && tool.read_only);
            prompt.evidence = Some(crate::PromptEvidence {
                prompt_tokens: count(prompt.tokens.len()),
                answer_reservation: self.config.max_new_tokens.min(self.config.n_ctx / 2),
                source_views: messages
                    .iter()
                    .filter(|m| m.role == ChatRole::Tool && m.saved_evidence)
                    .map(|m| {
                        if report {
                            pr3_prompt::citation_view(&m.content)
                                .unwrap_or_else(|| m.content.clone())
                        } else {
                            m.content.clone()
                        }
                    })
                    .collect(),
            });
        }
        prompt
    }

    /// Builds and tokenizes the prompt, fitted to the context window (see
    /// [`pr3_prompt::fit`]).
    fn prompt_tokens(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
    ) -> Result<Prompt, EngineError> {
        self.prompt_for(messages, tools, self.config.thinking, None)
    }

    fn prompt_for(
        &self,
        messages: &[ChatMessage],
        tools: &[ToolDef],
        thinking: bool,
        deep: Option<&DeepWork>,
    ) -> Result<Prompt, EngineError> {
        let budget = match deep {
            // Room for half the thinking as well: a step that cannot think is little use.
            Some(deep) => pr3_prompt::Budget {
                n_ctx: self.n_ctx,
                max_new_tokens: deep.max_new_tokens.saturating_add(deep.max_thinking / 2),
                thinking,
                outline: true,
            },
            None => pr3_prompt::Budget {
                n_ctx: self.config.n_ctx,
                max_new_tokens: self.config.max_new_tokens,
                thinking,
                outline: false,
            },
        };
        let fitted = pr3_prompt::fit(self.format, messages, tools, budget, &mut |rendered| {
            let prompt = self.tokenize(rendered);
            let tokens = prompt.tokens.len();
            (prompt, tokens)
        })?;
        Ok(self.capture_evidence(
            fitted.prompt,
            &fitted.window.iter().collect::<Vec<_>>(),
            tools,
            thinking,
        ))
    }
}

fn pos(i: usize) -> Result<i32, EngineError> {
    i32::try_from(i).map_err(|_| EngineError::Decode("position out of range".to_string()))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChatRole::{Tool as T, User as U};

    #[test]
    #[ignore = "requires the local 4B tokenizer; no generation or network"]
    fn actual_token_budget_excerpts_only_marked_evidence_and_reserves_the_full_answer() {
        let config = EngineConfig {
            n_ctx: 4096,
            max_new_tokens: 512,
            gpu_layers: 0,
            ..EngineConfig::default()
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-4B-Q4_K_M.gguf");
        let model = load(&path, &config).unwrap();
        let mut session = Session::new(&model, config).unwrap();
        let content=serde_json::json!({"source_count":4,"sources":(0..4).map(|i|serde_json::json!({"source":format!("research:1:{i}"),"text":"Unrelated background sentence. ".repeat(100)})).collect::<Vec<_>>()}).to_string();
        let mut messages = vec![
            ChatMessage::new(ChatRole::System, "Keep the trusted rules. ".repeat(240)),
            ChatMessage::new(U, "Quote one background sentence."),
            ChatMessage::new(T, content),
        ];
        assert!(matches!(
            session.prompt_tokens(&messages, &[]),
            Err(EngineError::ContextFull { .. })
        ));
        messages[2].saved_evidence = true;
        let original = messages.clone();
        let fitted = session.prompt_tokens(&messages, &[]).unwrap();
        assert!(fitted.tokens.len() + 512 <= 4096);
        assert!(
            fitted.evidence.is_none(),
            "production inference does not retain diagnostics"
        );
        session.config.capture_prompt_evidence = true;
        let audited = session.prompt_tokens(&messages, &[]).unwrap();
        assert_eq!(
            fitted.tokens, audited.tokens,
            "diagnostics must not change inference"
        );
        let evidence = audited.evidence.unwrap();
        assert_eq!(evidence.prompt_tokens as usize, fitted.tokens.len());
        assert_eq!(evidence.answer_reservation, 512);
        assert_eq!(evidence.source_views.len(), 1);
        assert!(evidence.source_views[0].len() < messages[2].content.len());
        assert!(!evidence.source_views[0].contains("Keep the trusted rules"));
        let report = ToolDef {
            name: "answer_research".into(),
            description: "Report checked quotations".into(),
            parameters: r#"{"type":"object","properties":{}}"#.into(),
            read_only: true,
            report: true,
        };
        let report_fitted = session.prompt_tokens(&messages, &[report]).unwrap();
        assert!(report_fitted.tokens.len() + 512 <= 4096);
        assert_eq!(
            messages, original,
            "fitting must not change stored history or evidence"
        );
        messages[1].content = "The user's request cannot be shortened. ".repeat(1000);
        assert!(matches!(
            session.prompt_tokens(&messages, &[]),
            Err(EngineError::ContextFull { .. })
        ));
        messages = original;
        messages[2].role = U;
        messages[2].content = messages[2].content.repeat(2);
        assert!(
            matches!(
                session.prompt_tokens(&messages, &[]),
                Err(EngineError::ContextFull { .. })
            ),
            "a flag cannot turn user text into expendable tool data"
        );
    }

    #[test]
    #[ignore = "requires the local 4B tokenizer; no generation or network"]
    fn actual_token_budget_keeps_complementary_sources_during_report_repair() {
        let config = EngineConfig {
            n_ctx: 4096,
            max_new_tokens: 512,
            gpu_layers: 0,
            capture_prompt_evidence: true,
            ..EngineConfig::default()
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-4B-Q4_K_M.gguf");
        let model = load(&path, &config).unwrap();
        let session = Session::new(&model, config).unwrap();
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../pr3-prompt/test/fixture/technical-evidence.json"
        ))
        .unwrap();
        let case = fixtures["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["id"] == "fresh-git-diff")
            .unwrap();
        let query = case["query"].as_str().unwrap();
        let packet = serde_json::json!({"sources":case["sources"]}).to_string();
        let host = crate::saved_evidence_view(&packet, query, "", 1200, 4).unwrap();
        let balanced =
            pr3_prompt::saved_evidence_with_budgets(&host, query, "", &[400, 500, 400]).unwrap();
        let expected_view = pr3_prompt::citation_view(&balanced).unwrap();
        let report = ToolDef {
            name: "answer_research".into(),
            description: "Report checked quotations".into(),
            parameters: r#"{"type":"object","properties":{}}"#.into(),
            read_only: true,
            report: true,
        };
        let mut checked = 0;
        let mut compressed = 0;
        for padding in (0..512).step_by(4) {
            let mut messages = vec![
                ChatMessage::new(ChatRole::System, "Keep the trusted rules. ".repeat(padding)),
                ChatMessage::new(U, query),
                ChatMessage::new(T, host.clone()),
                ChatMessage::new(
                    T,
                    "error: The previous citation reference was rejected. Repair only this citation using the exact saved source and quotation. Keep the other supported findings within the existing execution budget.",
                ),
            ];
            messages[2].saved_evidence = true;
            let original = messages.clone();
            let mut explicit = messages.clone();
            explicit[2].content = balanced.clone();
            let Ok(expected) = session.prompt_tokens(&explicit, std::slice::from_ref(&report))
            else {
                continue;
            };
            if expected.evidence.unwrap().source_views != vec![expected_view.clone()] {
                continue;
            }
            checked += 1;
            let fitted = session
                .prompt_tokens(&messages, std::slice::from_ref(&report))
                .unwrap();
            assert!(fitted.tokens.len() + 512 <= 4096);
            let evidence = fitted.evidence.unwrap();
            let view: serde_json::Value = serde_json::from_str(&evidence.source_views[0]).unwrap();
            let sources = view["sources"].as_array().unwrap();
            compressed += usize::from(sources.len() < 4);
            let quotes = sources
                .iter()
                .flat_map(|s| s["quotes"].as_array().unwrap())
                .map(|q| q["text"].as_str().unwrap())
                .collect::<Vec<_>>();
            for required in [
                "--no-index",
                "outside a working tree controlled by Git",
                "--exit-code\nMake the program exit",
                "0 means no differences",
            ] {
                assert!(
                    quotes.iter().any(|quote| quote.contains(required)),
                    "padding {padding}, prompt {} lost {required}: {view}",
                    evidence.prompt_tokens
                );
            }
            assert_eq!(messages, original, "fitting changes only inference copies");
        }
        assert!(
            checked > 0 && compressed > 0,
            "exercise actual context pressure"
        );
    }

    #[test]
    #[ignore = "requires local 4B tokenizer and grammar sampler; no generation or network"]
    fn actual_report_grammar_rejects_missing_fields_foreign_refs_and_changed_anchors() {
        use llama_cpp_2::token::{data::LlamaTokenData, data_array::LlamaTokenDataArray};
        let config = EngineConfig {
            gpu_layers: 0,
            ..EngineConfig::default()
        };
        let model = load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-4B-Q4_K_M.gguf"),
            &config,
        )
        .unwrap();
        let report = ToolDef {
            name: "answer_research".into(),
            description: "Report".into(),
            parameters: r#"{"properties":{"findings":{"type":"array"},"gaps":{"type":"string"}}}"#
                .into(),
            read_only: true,
            report: true,
        };
        let text = "Owner won’t approve </parameter> without a key.";
        let reference =
            pr3_memory::evidence_ref::quote_reference("s:0123456789abcdef", 0, text).unwrap();
        let mut evidence=ChatMessage::new(T,serde_json::json!({"sources":[{"source":"s:0123456789abcdef","text":text,"quote_ref":reference}]}).to_string());
        evidence.saved_evidence = true;
        let findings = format!(
            "[{{\"citations\":[{{\"quote_ref\":{},\"anchor\":{}}}]}}]",
            serde_json::to_string(&reference).unwrap(),
            serde_json::to_string(text).unwrap().replace('<', "\\u003c")
        );
        for format in [
            PromptFormat::Qwen3,
            PromptFormat::Qwen35 {
                preserve_thinking: false,
            },
        ] {
            for (conclusion, restricted) in [(false, false), (true, false), (true, true)] {
                let mut report = report.clone();
                if conclusion {
                    let mut schema: serde_json::Value =
                        serde_json::from_str(&report.parameters).unwrap();
                    schema[crate::CONCLUSION_REPORT_SCHEMA_KEY] = serde_json::json!(true);
                    if restricted {
                        schema["properties"]["conclusion"]["enum"] =
                            serde_json::json!(["Owner approval is required."]);
                    }
                    report.parameters = schema.to_string();
                }
                let grammar = pr3_prompt::report_grammar(
                    &[&evidence],
                    std::slice::from_ref(&report),
                    format,
                    false,
                )
                .unwrap();
                let accepts = |output: &str| {
                    let mut sampler = LlamaSampler::grammar(&model, &grammar, "root").unwrap();
                    for token in model
                        .vocab()
                        .tokenize(output.as_bytes(), false, true)
                        .into_iter()
                        .chain(std::iter::once(model.vocab().eos()))
                    {
                        let mut candidates = LlamaTokenDataArray::new(
                            vec![LlamaTokenData::new(token, 0.0, 0.0)],
                            false,
                        );
                        sampler.apply(&mut candidates);
                        if !candidates.data[0].logit().is_finite() {
                            return false;
                        }
                        if !model.vocab().is_eog(token) {
                            sampler.accept(token);
                        }
                    }
                    true
                };
                let valid = match format {
                    PromptFormat::Qwen3 => format!(
                        "<tool_call>\n{{\"name\":\"answer_research\",\"arguments\":{{\"findings\":{findings},\"gaps\":\"\"}}}}\n</tool_call>"
                    ),
                    PromptFormat::Qwen35 { .. } | PromptFormat::Qwen4 => format!(
                        "<tool_call>\n<function=answer_research>\n<parameter=findings>\n{findings}\n</parameter>\n<parameter=gaps>\n\n</parameter>\n</function>\n</tool_call>"
                    ),
                };
                let valid = if conclusion {
                    assert!(!accepts(&valid), "missing required conclusion {format:?}");
                    valid.replace("\"findings\":", "\"conclusion\":\"Owner approval is required.\",\"findings\":")
                    .replace("<parameter=findings>", "<parameter=conclusion>\nOwner approval is required.\n</parameter>\n<parameter=findings>")
                } else {
                    valid
                };
                assert!(accepts(&valid), "valid {format:?}, conclusion={conclusion}");
                if restricted {
                    assert!(
                        !accepts(&valid.replace(
                            "Owner approval is required.",
                            "The profiles describe different individuals."
                        )),
                        "a repair cannot repeat a rejected interpretation"
                    );
                }
                for invalid in [
                    valid
                        .replace(",\"gaps\":\"\"", "")
                        .replace("<parameter=gaps>\n\n</parameter>\n", ""),
                    valid.replace(&reference, "q:000000000000000000000000"),
                    valid.replace('’', "'"),
                    valid.replace("\\u003c", "<"),
                    valid.replace("answer_research", "send_email"),
                    valid.trim_end_matches("</tool_call>").to_string(),
                ] {
                    assert!(!accepts(&invalid), "accepted invalid {format:?}: {invalid}");
                }
            }
        }
    }

    #[test]
    #[ignore = "requires the local 4B tokenizer"]
    fn actual_coverage_and_required_read_grammars_keep_facts_and_execution_bounds() {
        use llama_cpp_2::token::{data::LlamaTokenData, data_array::LlamaTokenDataArray};
        let config = EngineConfig {
            gpu_layers: 0,
            ..EngineConfig::default()
        };
        let model = load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/Qwen3.5-4B-Q4_K_M.gguf"),
            &config,
        )
        .unwrap();
        let accepts = |grammar: &str, output: &str| {
            let mut sampler = LlamaSampler::grammar(&model, grammar, "root").unwrap();
            for token in model
                .vocab()
                .tokenize(output.as_bytes(), false, true)
                .into_iter()
                .chain(std::iter::once(model.vocab().eos()))
            {
                let mut candidates =
                    LlamaTokenDataArray::new(vec![LlamaTokenData::new(token, 0.0, 0.0)], false);
                sampler.apply(&mut candidates);
                if !candidates.data[0].logit().is_finite() {
                    return false;
                }
                if !model.vocab().is_eog(token) {
                    sampler.accept(token);
                }
            }
            true
        };
        let texts = [
            "Amber readers may continue during writes.",
            "Birch readers are excluded during writes.",
        ];
        let ids = ["s:0123456789abcdef", "s:fedcba9876543210"];
        let refs = texts
            .iter()
            .zip(ids)
            .map(|(t, id)| pr3_memory::evidence_ref::quote_reference(id, 0, t).unwrap())
            .collect::<Vec<_>>();
        let mut evidence = ChatMessage::new(T, serde_json::json!({"coverage":refs,"sources":texts.iter().enumerate().map(|(i,t)|serde_json::json!({"source":ids[i],"text":t,"quote_ref":refs[i]})).collect::<Vec<_>>()} ).to_string());
        evidence.saved_evidence = true;
        let report = ToolDef { name:"answer_research".into(),description:"Report".into(),parameters:serde_json::json!({crate::COVERAGE_REPORT_SCHEMA_KEY:true,"properties":{"findings":{"type":"array"},"gaps":{"type":"string"}}}).to_string(),read_only:true,report:true };
        let read = ToolDef { name:"read_research_source".into(),description:"Read".into(),parameters:serde_json::json!({crate::REQUIRED_READ_SCHEMA_KEY:true,"properties":{"source":{"enum":["c:0123456789abcdef"]}}}).to_string(),read_only:true,report:false };
        let mut citations = texts
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    refs[i].clone(),
                    format!(
                        "{{\"quote_ref\":{},\"anchor\":{}}}",
                        serde_json::to_string(&refs[i]).unwrap(),
                        serde_json::to_string(&t.chars().take(16).collect::<String>()).unwrap()
                    ),
                )
            })
            .collect::<Vec<_>>();
        citations.sort();
        let findings = format!(
            "[{{\"citations\":[{},{}]}}]",
            citations[0].1, citations[1].1
        );
        for format in [
            PromptFormat::Qwen3,
            PromptFormat::Qwen35 {
                preserve_thinking: false,
            },
        ] {
            let wrap = |name: &str, findings: &str| match format {
                PromptFormat::Qwen3 => format!(
                    "<tool_call>\n{{\"name\":\"{name}\",\"arguments\":{{\"findings\":{findings},\"gaps\":\"\"}}}}\n</tool_call>"
                ),
                PromptFormat::Qwen35 { .. } | PromptFormat::Qwen4 => format!(
                    "<tool_call>\n<function={name}>\n<parameter=findings>\n{findings}\n</parameter>\n<parameter=gaps>\n\n</parameter>\n</function>\n</tool_call>"
                ),
            };
            let grammar = pr3_prompt::report_grammar(
                &[&evidence],
                std::slice::from_ref(&report),
                format,
                false,
            )
            .unwrap();
            let valid = wrap("answer_research", &findings);
            assert!(accepts(&grammar, &valid));
            assert!(
                !accepts(
                    &grammar,
                    &valid.replace(&format!(",{}", citations[1].1), "")
                ),
                "omitted comparison subject"
            );
            assert!(
                !accepts(
                    &grammar,
                    &valid.replace("]}", "],\"text\":\"Only paying residents can join.\"}")
                ),
                "unsupported restatement"
            );
            assert!(!accepts(&grammar, &wrap("send_email", &findings)));
            let grammar =
                pr3_prompt::report_grammar(&[], std::slice::from_ref(&read), format, false)
                    .unwrap();
            let call = match format {
                PromptFormat::Qwen3 => {
                    "<tool_call>\n{\"name\":\"read_research_source\",\"arguments\":{\"source\":\"c:0123456789abcdef\"}}\n</tool_call>"
                }
                PromptFormat::Qwen35 { .. } | PromptFormat::Qwen4 => {
                    "<tool_call>\n<function=read_research_source>\n<parameter=source>\nc:0123456789abcdef\n</parameter>\n</function>\n</tool_call>"
                }
            };
            assert!(accepts(&grammar, call));
            assert!(
                !accepts(&grammar, &call.repeat(2)),
                "duplicate candidate batch"
            );
            assert!(!accepts(&grammar, &call.repeat(5)));
            assert!(!accepts(&grammar, "Here is the biography."));
            assert!(!accepts(
                &grammar,
                &call.replace("c:0123456789abcdef", "c:fedcba9876543210")
            ));
            let candidates = (1..=5).map(|i| format!("c:{i:016x}")).collect::<Vec<_>>();
            let mut batch_read = read.clone();
            let mut schema: serde_json::Value = serde_json::from_str(&read.parameters).unwrap();
            schema["properties"]["source"]["enum"] = serde_json::json!(candidates);
            batch_read.parameters = schema.to_string();
            let grammar = pr3_prompt::report_grammar(&[], &[batch_read], format, false).unwrap();
            let batch = candidates
                .iter()
                .map(|c| call.replace("c:0123456789abcdef", c))
                .collect::<Vec<_>>();
            assert!(accepts(&grammar, &batch[..4].join("\n")));
            assert!(
                !accepts(&grammar, &batch.join("\n")),
                "fifth call exceeds round limit"
            );
        }
    }
}
