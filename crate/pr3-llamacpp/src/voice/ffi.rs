//! The only `unsafe` code in this crate: llama.cpp's speech generation for LFM3-Omni,
//! which `llama-cpp-2` does not wrap yet. Everything here belongs to one [`Loaded`]
//! model, created, used and freed on the voice's own thread; it is never shared.
//!
//! The functions of `mtmd-helper.h` that drive the model's speech (`mtmd_helper_gen_audio_*`)
//! are compiled into the bindings' `mtmd` library but not in their generated Rust, so they
//! are declared here, against the header of the pinned llama.cpp (1579b02).

#![allow(unsafe_code)]

use std::ffi::{CString, c_char};
use std::path::Path;
use std::ptr::{self, NonNull};

use llama_cpp_sys_2 as sys;

/// `struct mtmd_helper_gen_audio_inp` of `mtmd-helper.h`, field for field.
#[repr(C)]
#[derive(Clone, Copy)]
struct GenAudioInp {
    stream: bool,
    seq_id: sys::llama_seq_id,
    prompt: *const c_char,
    prompt_len: usize,
    n_past: i32,
    out_mode: u32,
    speaker_ref: *mut sys::mtmd_bitmap,
    speaker_ref_text: *const c_char,
    lang: *const c_char,
    top_k: i32,
    top_p: f32,
    temp: f32,
    seed: u32,
    speed: f32,
    loudness: f32,
    cfg_scale: f32,
    flow_steps: i32,
    out_type: u32,
}

/// The four sequences one context holds: the conversation, in text; the sentence being
/// spoken; the user's turn being heard; and the model's own answer, drafted on a copy of
/// the conversation, since a sequence of this model cannot be cut back.
pub(super) const TALK: sys::llama_seq_id = 0;
pub(super) const SPEECH: sys::llama_seq_id = 1;
pub(super) const HEARING: sys::llama_seq_id = 2;
pub(super) const DRAFT: sys::llama_seq_id = 3;

/// `LLAMA_TOKEN_NULL` of `llama.h`, a macro the bindings leave out.
const TOKEN_NULL: sys::llama_token = -1;

/// `enum mtmd_helper_gen_audio_outtype`: 32-bit float samples.
const OUTTYPE_PCM: u32 = 0;

#[repr(C)]
struct GenAudio {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    fn mtmd_helper_gen_audio_inp_default() -> GenAudioInp;
    fn mtmd_helper_gen_audio_init(
        lctx: *mut sys::llama_context,
        mctx: *mut sys::mtmd_context,
    ) -> *mut GenAudio;
    fn mtmd_helper_gen_audio_free(ctx: *mut GenAudio);
    fn mtmd_helper_gen_audio_set_input(ctx: *mut GenAudio, inp: *const GenAudioInp) -> i32;
    fn mtmd_helper_gen_audio_step_prompt(ctx: *mut GenAudio, n_batch: i32) -> i32;
    fn mtmd_helper_gen_audio_step_gen(
        ctx: *mut GenAudio,
        sampled: sys::llama_token,
        h_state_in: *const f32,
        h_state_out: *mut *const f32,
        out_stop: *mut bool,
    ) -> i32;
    fn mtmd_helper_gen_audio_get_output(
        ctx: *mut GenAudio,
        out_sample_rate: *mut i32,
        out_data: *mut *const c_char,
        out_data_len: *mut usize,
        out_n_samples: *mut i64,
    ) -> i32;
    fn mtmd_helper_gen_audio_flush(ctx: *mut GenAudio) -> i32;
}

/// What one step of an answer gave.
pub(super) struct Step {
    /// The model's hidden state for the next step; `None` when the step made no frame.
    pub hidden: Option<Vec<f32>>,
    /// The answer ended.
    pub stop: bool,
}

/// LFM3-Omni with its audio projector, one context and its speech generator.
pub(super) struct Loaded {
    model: NonNull<sys::llama_model>,
    context: NonNull<sys::llama_context>,
    mtmd: NonNull<sys::mtmd_context>,
    generator: NonNull<GenAudio>,
    vocab: NonNull<sys::llama_vocab>,
    /// The width of the hidden state, and of an input row (audio or token embedding).
    pub n_embd: usize,
    pub n_embd_inp: usize,
    n_vocab: usize,
    pub n_ctx: i32,
    pub n_batch: i32,
    /// Tokens an answer may not use: those that would switch it to speech, which
    /// [`Loaded::start_speech`] makes on its own sequence.
    banned: Vec<sys::llama_token>,
}

impl Drop for Loaded {
    fn drop(&mut self) {
        // SAFETY: each pointer came from its constructor in `load`, is freed once here,
        // users first: the generator and projector hold the context and the model.
        unsafe {
            mtmd_helper_gen_audio_free(self.generator.as_ptr());
            sys::mtmd_free(self.mtmd.as_ptr());
            sys::llama_free(self.context.as_ptr());
            sys::llama_model_free(self.model.as_ptr());
        }
    }
}

fn c_path(path: &Path) -> Result<CString, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not UTF-8", path.display()))?;
    CString::new(text).map_err(|e| e.to_string())
}

/// How the call model is loaded. Its weights stay in the mapped file, which the system
/// may drop and read again when memory is short. By default llama.cpp copies them into
/// memory of its own on a CPU, rearranged for speed: with the chat model's copy that
/// held so much that Android ended PR3 in a call. Speech is made about 2% slower
/// without the copy.
fn model_params(gpu: bool) -> sys::llama_model_params {
    // SAFETY: returns a plain struct and has no preconditions.
    let mut params = unsafe { sys::llama_model_default_params() };
    params.n_gpu_layers = if gpu { 999 } else { 0 };
    params.load_mode = sys::LLAMA_LOAD_MODE_MMAP;
    params.use_extra_bufts = false;
    params
}

/// Frees what `load` made before it failed.
struct Partial {
    model: *mut sys::llama_model,
    context: *mut sys::llama_context,
    mtmd: *mut sys::mtmd_context,
}

impl Drop for Partial {
    fn drop(&mut self) {
        // SAFETY: null or made by `load` and not yet owned by a `Loaded`.
        unsafe {
            if !self.mtmd.is_null() {
                sys::mtmd_free(self.mtmd);
            }
            if !self.context.is_null() {
                sys::llama_free(self.context);
            }
            if !self.model.is_null() {
                sys::llama_model_free(self.model);
            }
        }
    }
}

impl Loaded {
    /// Loads the model and its projector, on the GPU when `gpu`, with a context of
    /// `n_ctx` tokens. The llama.cpp backend must be initialised.
    pub fn load(
        model: &Path,
        projector: &Path,
        gpu: bool,
        n_ctx: u32,
        threads: i32,
    ) -> Result<Self, String> {
        let model_path = c_path(model)?;
        let projector_path = c_path(projector)?;
        let mut partial = Partial {
            model: ptr::null_mut(),
            context: ptr::null_mut(),
            mtmd: ptr::null_mut(),
        };
        // SAFETY: plain llama.cpp calls with valid C strings and their own default
        // parameters; every pointer is checked before use and freed by `partial` or
        // `Loaded` exactly once.
        unsafe {
            partial.model = sys::llama_model_load_from_file(model_path.as_ptr(), model_params(gpu));
            let model = NonNull::new(partial.model).ok_or("the model did not load")?;

            let mut params = sys::llama_context_default_params();
            params.n_ctx = n_ctx;
            params.n_batch = 512;
            params.n_ubatch = 512;
            // The conversation, the sentence being spoken, the turn being heard and the
            // draft share one cache.
            params.n_seq_max = 4;
            params.kv_unified = true;
            params.n_threads = threads;
            params.n_threads_batch = threads;
            // The speech generator reads the hidden state after every step.
            params.embeddings = true;
            partial.context = sys::llama_init_from_model(model.as_ptr(), params);
            let context = NonNull::new(partial.context).ok_or("no context for the model")?;

            let mut mtmd_params = sys::mtmd_context_params_default();
            mtmd_params.use_gpu = gpu;
            mtmd_params.print_timings = false;
            mtmd_params.n_threads = threads;
            partial.mtmd =
                sys::mtmd_init_from_file(projector_path.as_ptr(), model.as_ptr(), mtmd_params);
            let mtmd = NonNull::new(partial.mtmd).ok_or("the audio projector did not load")?;

            let info = sys::mtmd_gen_audio_get_info(mtmd.as_ptr());
            if info.type_ != sys::MTMD_GEN_AUDIO_TYPE_LFM3A
                || !sys::mtmd_support_audio_stream(mtmd.as_ptr())
                || sys::mtmd_get_audio_sample_rate(mtmd.as_ptr()) != 16_000
                || info.sample_rate != 24_000
            {
                return Err("not LFM3-Omni: no streamed speech in and 24 kHz speech out".into());
            }
            let vocab = NonNull::new(sys::llama_model_get_vocab(model.as_ptr()).cast_mut())
                .ok_or("the model has no vocabulary")?;
            // Made last, as `partial` cannot free it: nothing may fail between it and
            // `loaded`, which does.
            let generator =
                NonNull::new(mtmd_helper_gen_audio_init(context.as_ptr(), mtmd.as_ptr()))
                    .ok_or("no speech generator for the model")?;
            let loaded = Self {
                model,
                context,
                mtmd,
                generator,
                vocab,
                n_embd: usize::try_from(sys::llama_model_n_embd(model.as_ptr())).unwrap_or(0),
                n_embd_inp: usize::try_from(sys::llama_model_n_embd_inp(model.as_ptr()))
                    .unwrap_or(0),
                n_vocab: usize::try_from(sys::llama_vocab_n_tokens(vocab.as_ptr())).unwrap_or(0),
                n_ctx: i32::try_from(sys::llama_n_ctx(context.as_ptr())).unwrap_or(0),
                n_batch: i32::try_from(sys::llama_n_batch(context.as_ptr())).unwrap_or(512),
                banned: Vec::new(),
            };
            // `loaded` owns them now.
            partial.model = ptr::null_mut();
            partial.context = ptr::null_mut();
            partial.mtmd = ptr::null_mut();
            if loaded.n_embd == 0 || loaded.n_embd_inp == 0 || loaded.n_vocab == 0 {
                return Err("the model reports no size".into());
            }
            Ok(loaded)
        }
    }

    /// `text` as tokens, its special tokens (`<|im_start|>`) read as such.
    pub fn tokenize(&self, text: &str) -> Result<Vec<sys::llama_token>, String> {
        let len = i32::try_from(text.len()).map_err(|_| "text too long".to_string())?;
        let mut tokens = vec![0; text.len() + 8];
        let room = i32::try_from(tokens.len()).map_err(|_| "text too long".to_string())?;
        // SAFETY: `text` and `tokens` outlive the call, which writes at most `room`.
        let n = unsafe {
            sys::llama_tokenize(
                self.vocab.as_ptr(),
                text.as_ptr().cast(),
                len,
                tokens.as_mut_ptr(),
                room,
                false,
                true,
            )
        };
        let n = usize::try_from(n).map_err(|_| "the text did not tokenize".to_string())?;
        tokens.truncate(n);
        Ok(tokens)
    }

    /// Appends tokens, or rows of input embeddings, to sequence `seq` at `pos`,
    /// `n_batch` at a time; with `logits`, the model's next-token logits after the last.
    fn decode(
        &mut self,
        tokens: &[sys::llama_token],
        rows: &[f32],
        seq: sys::llama_seq_id,
        pos: i32,
        logits: bool,
    ) -> Result<(), String> {
        let n_total = if rows.is_empty() {
            tokens.len()
        } else {
            rows.len() / self.n_embd_inp
        };
        let step = usize::try_from(self.n_batch).unwrap_or(512).max(1);
        let embd = if rows.is_empty() {
            0
        } else {
            i32::try_from(self.n_embd_inp).map_err(|e| e.to_string())?
        };
        let mut done = 0;
        while done < n_total {
            let n = step.min(n_total - done);
            let n_i32 = i32::try_from(n).map_err(|e| e.to_string())?;
            // SAFETY: the batch is made for `n` entries (with rows of `n_embd_inp` when
            // decoding embeddings), filled within those bounds, and freed after use.
            let ret = unsafe {
                let mut batch = sys::llama_batch_init(n_i32, embd, 1);
                for i in 0..n {
                    if rows.is_empty() {
                        *batch.token.add(i) = tokens[done + i];
                    } else {
                        let from = &rows[(done + i) * self.n_embd_inp..][..self.n_embd_inp];
                        ptr::copy_nonoverlapping(
                            from.as_ptr(),
                            batch.embd.add(i * self.n_embd_inp),
                            self.n_embd_inp,
                        );
                    }
                    let at = i32::try_from(done + i).unwrap_or(i32::MAX);
                    *batch.pos.add(i) = pos.saturating_add(at);
                    *batch.n_seq_id.add(i) = 1;
                    *(*batch.seq_id.add(i)) = seq;
                    *batch.logits.add(i) = i8::from(logits && done + i + 1 == n_total);
                }
                batch.n_tokens = n_i32;
                let ret = sys::llama_decode(self.context.as_ptr(), batch);
                sys::llama_batch_free(batch);
                ret
            };
            if ret != 0 {
                return Err(format!("decoding failed ({ret})"));
            }
            done += n;
        }
        Ok(())
    }

    /// Appends `tokens` to sequence `seq` at `pos`; with `logits`, ready for
    /// [`Loaded::pick_text`].
    pub fn decode_tokens(
        &mut self,
        seq: sys::llama_seq_id,
        tokens: &[sys::llama_token],
        pos: i32,
        logits: bool,
    ) -> Result<(), String> {
        self.decode(tokens, &[], seq, pos, logits)
    }

    /// Appends input rows, the user's speech, to sequence `seq` at `pos`.
    pub fn decode_rows(
        &mut self,
        seq: sys::llama_seq_id,
        rows: &[f32],
        pos: i32,
    ) -> Result<(), String> {
        self.decode(&[], rows, seq, pos, false)
    }

    /// Bans `tokens` from answers.
    pub fn ban(&mut self, tokens: Vec<sys::llama_token>) {
        self.banned = tokens;
    }

    /// Whether `token` ends an answer.
    pub fn ends(&self, token: sys::llama_token) -> bool {
        // SAFETY: the vocabulary is live.
        unsafe { sys::llama_vocab_is_eog(self.vocab.as_ptr(), token) }
    }

    /// Empties sequence `seq`.
    pub fn clear(&mut self, seq: sys::llama_seq_id) {
        // SAFETY: the context is live; removing a whole sequence is always allowed.
        unsafe {
            sys::llama_memory_seq_rm(sys::llama_get_memory(self.context.as_ptr()), seq, -1, -1);
        }
    }

    /// Makes sequence `to` a copy of the whole of sequence `from`.
    pub fn copy(&mut self, from: sys::llama_seq_id, to: sys::llama_seq_id) {
        // SAFETY: the context is live; copying a whole sequence is allowed for the
        // model's attention cache and its recurrent state alike.
        unsafe {
            sys::llama_memory_seq_cp(
                sys::llama_get_memory(self.context.as_ptr()),
                from,
                to,
                -1,
                -1,
            );
        }
    }

    pub fn open_stream(&self) -> Result<Stream, String> {
        // SAFETY: the projector is live and outlives the stream, which `Stream` frees.
        let stream = unsafe {
            sys::mtmd_audio_stream_init(self.mtmd.as_ptr(), sys::mtmd_audio_stream_params_default())
        };
        NonNull::new(stream)
            .map(|raw| Stream {
                raw,
                n_embd_inp: self.n_embd_inp,
            })
            .ok_or_else(|| "the audio stream did not open".to_string())
    }

    /// Starts speaking on its own sequence, emptied first: `prompt` is the model's
    /// speech prompt, rendered from its "tts" chat template, which ends by opening the
    /// audio. Reads the prompt; [`Loaded::step`] then makes the speech a frame at a time.
    pub fn start_speech(&mut self, prompt: &str, seed: u32) -> Result<(), String> {
        self.clear(SPEECH);
        // SAFETY: the default comes from the library; `prompt` outlives `set_input`,
        // which tokenizes it at once.
        unsafe {
            let mut inp = mtmd_helper_gen_audio_inp_default();
            inp.stream = true;
            inp.seq_id = SPEECH;
            inp.prompt = prompt.as_ptr().cast();
            inp.prompt_len = prompt.len();
            inp.n_past = 0;
            inp.seed = seed;
            inp.out_type = OUTTYPE_PCM;
            if mtmd_helper_gen_audio_set_input(self.generator.as_ptr(), &inp) != 0 {
                return Err("speech did not start".into());
            }
            loop {
                let left = mtmd_helper_gen_audio_step_prompt(self.generator.as_ptr(), self.n_batch);
                if left < 0 {
                    return Err("the speech prompt did not decode".into());
                }
                if left == 0 {
                    return Ok(());
                }
            }
        }
    }

    /// The model's hidden state after the last decode.
    pub fn hidden(&self) -> Result<Vec<f32>, String> {
        // SAFETY: with embeddings on, the last output row holds `n_embd` floats until the
        // next decode; they are copied out at once.
        unsafe {
            let h = sys::llama_get_embeddings_ith(self.context.as_ptr(), -1);
            if h.is_null() {
                return Err("no hidden state".into());
            }
            Ok(std::slice::from_raw_parts(h, self.n_embd).to_vec())
        }
    }

    /// The most likely text token after the last decode, greedily, as the model card
    /// advises for text, leaving out the banned ones.
    pub fn pick_text(&self) -> Result<sys::llama_token, String> {
        self.pick_reading().map(|(token, _)| token)
    }

    pub fn pick_reading(&self) -> Result<(i32, Option<(i32, f32)>), String> {
        // SAFETY: the last output row holds `n_vocab` logits until the next decode; they
        // are only read here.
        let logits = unsafe {
            let l = sys::llama_get_logits_ith(self.context.as_ptr(), -1);
            if l.is_null() {
                return Err("no logits".into());
            }
            std::slice::from_raw_parts(l, self.n_vocab)
        };
        let mut best = (f32::NEG_INFINITY, 0);
        let mut second = best;
        for (token, &logit) in (0_i32..).zip(logits) {
            if logit > second.0 && !self.banned.contains(&token) {
                if logit > best.0 {
                    second = best;
                    best = (logit, token);
                } else {
                    second = (logit, token);
                }
            }
        }
        let gap = best.0 - second.0;
        Ok((
            best.1,
            (gap <= super::reading::CLOSE_MARGIN).then_some((second.1, gap)),
        ))
    }

    /// One frame of speech from `hidden`, the state after the last one.
    pub fn step(&mut self, hidden: &[f32]) -> Result<Step, String> {
        let mut next: *const f32 = ptr::null();
        let mut stop = false;
        // SAFETY: `hidden` holds `n_embd` floats; the state the generator returns is
        // valid until its next call and copied out at once.
        unsafe {
            let ret = mtmd_helper_gen_audio_step_gen(
                self.generator.as_ptr(),
                TOKEN_NULL,
                hidden.as_ptr(),
                &mut next,
                &mut stop,
            );
            if ret != 0 {
                return Err("the answer failed to go on".into());
            }
            let hidden =
                (!next.is_null()).then(|| std::slice::from_raw_parts(next, self.n_embd).to_vec());
            Ok(Step { hidden, stop })
        }
    }

    /// Sends what the codec still holds through it; for the end of an answer.
    pub fn flush(&mut self) -> Result<(), String> {
        // SAFETY: the generator is live.
        let ret = unsafe { mtmd_helper_gen_audio_flush(self.generator.as_ptr()) };
        if ret == 0 {
            Ok(())
        } else {
            Err("the speech did not finish".into())
        }
    }

    /// The speech made since the last call, 24 kHz mono.
    pub fn speech(&mut self) -> Result<Vec<f32>, String> {
        let mut rate = 0;
        let mut data: *const c_char = ptr::null();
        let mut len = 0usize;
        let mut n = 0i64;
        // SAFETY: the output stays valid until the next call; its bytes are copied out
        // at once, as floats, without assuming their alignment.
        unsafe {
            if mtmd_helper_gen_audio_get_output(
                self.generator.as_ptr(),
                &mut rate,
                &mut data,
                &mut len,
                &mut n,
            ) != 0
            {
                return Err("no speech came out".into());
            }
            if data.is_null() || len == 0 {
                return Ok(Vec::new());
            }
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), len);
            Ok(bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_ne_bytes(*b))
                .collect())
        }
    }

    /// The text of `token`, as bytes; nothing for control tokens.
    pub fn piece(&self, token: sys::llama_token) -> Vec<u8> {
        // SAFETY: the vocabulary is live; the buffer is sized by a first call that
        // reports how much it needs.
        unsafe {
            if sys::llama_vocab_is_control(self.vocab.as_ptr(), token) {
                return Vec::new();
            }
            let mut buf = vec![0u8; 32];
            let mut n = sys::llama_token_to_piece(
                self.vocab.as_ptr(),
                token,
                buf.as_mut_ptr().cast(),
                32,
                0,
                false,
            );
            if n < 0 {
                buf = vec![0u8; usize::try_from(-n).unwrap_or(0)];
                n = sys::llama_token_to_piece(
                    self.vocab.as_ptr(),
                    token,
                    buf.as_mut_ptr().cast(),
                    -n,
                    0,
                    false,
                );
            }
            buf.truncate(usize::try_from(n).unwrap_or(0));
            buf
        }
    }
}

/// The user's speech as it comes, turned into input rows.
pub(super) struct Stream {
    raw: NonNull<sys::mtmd_audio_stream>,
    n_embd_inp: usize,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: made by `open_stream`, freed once.
        unsafe { sys::mtmd_audio_stream_free(self.raw.as_ptr()) }
    }
}

impl Stream {
    /// Adds 16 kHz mono samples.
    pub fn push(&mut self, samples: &[f32]) -> Result<(), String> {
        // SAFETY: `samples` outlives the call, which copies them.
        let ret = unsafe {
            sys::mtmd_audio_stream_push(self.raw.as_ptr(), samples.as_ptr(), samples.len())
        };
        if ret == 0 {
            Ok(())
        } else {
            Err("the audio stream has ended".into())
        }
    }

    /// Ends the stream, padding it so its last rows come out.
    pub fn end(&mut self) -> Result<(), String> {
        // SAFETY: the stream is live.
        let ret = unsafe { sys::mtmd_audio_stream_flush(self.raw.as_ptr(), true) };
        if ret == 0 {
            Ok(())
        } else {
            Err("the audio stream did not end".into())
        }
    }

    /// The rows ready so far, `n_embd_inp` floats each; empty when more audio is needed.
    pub fn rows(&mut self) -> Result<Vec<f32>, String> {
        let mut all = Vec::new();
        loop {
            // SAFETY: the stream is live; the rows it returns are valid until the next
            // step and copied out at once.
            unsafe {
                let n = sys::mtmd_audio_stream_step(self.raw.as_ptr(), TOKEN_NULL);
                if n == -2 {
                    return Err("the audio stream failed".into());
                }
                let Ok(n @ 1..) = usize::try_from(n) else {
                    return Ok(all);
                };
                let rows = sys::mtmd_audio_stream_get_output_embd(self.raw.as_ptr());
                if rows.is_null() {
                    return Err("the audio stream gave no rows".into());
                }
                all.extend_from_slice(std::slice::from_raw_parts(rows, n * self.n_embd_inp));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_models_weights_are_never_copied() {
        for gpu in [false, true] {
            let params = model_params(gpu);
            assert_eq!(params.load_mode, sys::LLAMA_LOAD_MODE_MMAP);
            assert!(!params.use_extra_bufts);
        }
    }

    #[test]
    fn the_declared_input_matches_the_library_layout() {
        // SAFETY: a pure function returning a struct by value.
        let inp = unsafe { mtmd_helper_gen_audio_inp_default() };
        // The library's own defaults, read through this declaration: a field out of
        // place would show here as garbage.
        assert_eq!((inp.top_k, inp.top_p, inp.seed), (50, 1.0, u32::MAX));
        assert!(inp.speaker_ref.is_null() && inp.speaker_ref_text.is_null());
        assert_eq!((inp.temp, inp.speed, inp.loudness), (-1.0, 1.0, 0.0));
        assert_eq!((inp.cfg_scale, inp.flow_steps), (0.0, 0));
        assert_eq!((inp.out_type, inp.out_mode, inp.n_past), (1, 0, 0));
        assert!(!inp.stream && inp.prompt.is_null() && inp.lang.is_null());
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<GenAudioInp>(), 96);
    }
}
