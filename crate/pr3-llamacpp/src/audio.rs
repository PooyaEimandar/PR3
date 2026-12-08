//! Speech to text with Qwen3-ASR, through llama.cpp's multimodal library (`mtmd`): PR3's
//! own recognizer for the languages a device's engines do not hear, such as Persian and
//! Arabic (docs Sec. 4.3, "Speech, voice first").
//!
//! The model and its audio projector are two GGUF files. One [`Transcriber`] keeps both,
//! and one small context, on its own thread; each call transcribes one stretch of
//! 16 kHz mono audio and names the language the model heard. The model picks the
//! language itself: telling it which one made its transcripts worse when measured.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::mtmd::{
    MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText, mtmd_default_marker,
};
use llama_cpp_2::sampling::LlamaSampler;

use crate::{EngineError, backend};

/// The languages Qwen3-ASR hears, by BCP 47 tag and the name it writes for each.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("en", "English"),
    ("es", "Spanish"),
    ("fa", "Persian"),
    ("fi", "Finnish"),
    ("fil", "Filipino"),
    ("fr", "French"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("mk", "Macedonian"),
    ("ms", "Malay"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sv", "Swedish"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("vi", "Vietnamese"),
    ("yue", "Cantonese"),
    ("zh", "Chinese"),
];

/// Audio is 16 kHz mono, as 32-bit floats from -1 to 1.
pub const SAMPLE_RATE: u32 = 16_000;

/// The longest stretch one call takes, in seconds. Its audio becomes about 12.5 tokens a
/// second, which with the prompt and the transcript fits [`CONTEXT`].
pub const LONGEST_SECONDS: usize = 24;

/// Context window in tokens. Small on purpose: its cache is about 110 KB a token.
const CONTEXT: u32 = 1024;

/// Transcript tokens allowed per second of audio, beyond a few for the language name:
/// more than anyone speaks, so a model stuck repeating itself stops.
const TOKENS_PER_SECOND: usize = 10;

/// What one stretch of audio said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transcript {
    /// The language the model heard, as a tag from [`LANGUAGES`]; `None` when it heard no
    /// speech or named a language PR3 does not know.
    pub language: Option<String>,
    pub text: String,
}

struct Job {
    samples: Vec<f32>,
    reply: mpsc::Sender<Result<Transcript, EngineError>>,
}

/// A loaded Qwen3-ASR model. Calls are answered one at a time, in order.
pub struct Transcriber {
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Transcriber {
    /// Loads the model and its audio projector on the transcriber's own thread, on the
    /// GPU when `gpu`, and waits until they are ready.
    pub fn open(model: &Path, projector: &Path, gpu: bool) -> Result<Self, EngineError> {
        for path in [model, projector] {
            if !path.is_file() {
                return Err(EngineError::Load(format!("{} not found", path.display())));
            }
        }
        let (ready, loaded) = mpsc::channel();
        let (jobs, inbox) = mpsc::channel();
        let (model, projector) = (model.to_path_buf(), projector.to_path_buf());
        let thread = std::thread::Builder::new()
            .name("pr3-asr".to_string())
            .spawn(move || run(&model, &projector, gpu, &ready, &inbox))
            .map_err(|e| EngineError::Backend(e.to_string()))?;
        match loaded.recv() {
            Ok(Ok(())) => Ok(Self {
                jobs: Some(jobs),
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(EngineError::Load(
                    "the speech model thread stopped".to_string(),
                ))
            }
        }
    }

    /// Transcribes `samples`, 16 kHz mono audio of at most [`LONGEST_SECONDS`]; any more
    /// is left out.
    pub fn transcribe(&self, mut samples: Vec<f32>) -> Result<Transcript, EngineError> {
        samples.truncate(LONGEST_SECONDS * SAMPLE_RATE as usize);
        let (reply, answer) = mpsc::channel();
        self.jobs
            .as_ref()
            .ok_or(EngineError::Stopped)?
            .send(Job { samples, reply })
            .map_err(|_| EngineError::Stopped)?;
        answer.recv().map_err(|_| EngineError::Stopped)?
    }
}

impl Drop for Transcriber {
    fn drop(&mut self) {
        self.jobs = None; // ends the thread's loop
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    model: &Path,
    projector: &Path,
    gpu: bool,
    ready: &mpsc::Sender<Result<(), EngineError>>,
    inbox: &mpsc::Receiver<Job>,
) {
    let loaded = (|| {
        let backend = backend()?;
        let layers = if gpu { 999 } else { 0 };
        let model = LlamaModel::load_from_file(
            backend,
            model,
            &LlamaModelParams::default().with_n_gpu_layers(layers),
        )
        .map_err(|e| EngineError::Load(e.to_string()))?;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(4));
        let params = MtmdContextParams {
            use_gpu: gpu,
            print_timings: false,
            n_threads: i32::try_from(threads).unwrap_or(4),
            media_marker: CString::new(mtmd_default_marker())
                .map_err(|e| EngineError::Load(e.to_string()))?,
            image_min_tokens: -1,
            image_max_tokens: -1,
        };
        let projector = projector
            .to_str()
            .ok_or_else(|| EngineError::Load("the projector's path is not UTF-8".to_string()))?;
        let mtmd = MtmdContext::init_from_file(projector, &model, &params)
            .map_err(|e| EngineError::Load(format!("audio projector: {e}")))?;
        if !mtmd.support_audio() || mtmd.get_audio_sample_rate() != Some(SAMPLE_RATE) {
            return Err(EngineError::Load(
                "the projector does not take 16 kHz audio".to_string(),
            ));
        }
        Ok((backend, model, mtmd, threads))
    })();
    let (backend, model, mut mtmd, threads) = match loaded {
        Ok(loaded) => loaded,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let threads = i32::try_from(threads).unwrap_or(4);
    let context = model.new_context(
        backend,
        LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(CONTEXT))
            .with_n_batch(CONTEXT)
            .with_n_threads(threads)
            .with_n_threads_batch(threads),
    );
    let mut context = match context {
        Ok(context) => context,
        Err(e) => {
            let _ = ready.send(Err(EngineError::Load(e.to_string())));
            return;
        }
    };
    if ready.send(Ok(())).is_err() {
        return;
    }
    while let Ok(job) = inbox.recv() {
        context.clear_kv_cache();
        let heard = transcribe(&model, &mut mtmd, &mut context, &job.samples);
        let _ = job.reply.send(heard);
    }
}

fn transcribe(
    model: &LlamaModel,
    mtmd: &mut MtmdContext,
    context: &mut llama_cpp_2::context::LlamaContext<'_>,
    samples: &[f32],
) -> Result<Transcript, EngineError> {
    // Under a tenth of a second is no speech, and too short for the encoder.
    if samples.len() < SAMPLE_RATE as usize / 10 {
        return Ok(Transcript::default());
    }
    let failed = |e: &dyn std::fmt::Display| EngineError::Decode(e.to_string());
    let audio = MtmdBitmap::from_audio_data(samples).map_err(|e| failed(&e))?;
    let prompt = format!(
        "<|im_start|>system\n<|im_end|>\n<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n",
        mtmd_default_marker()
    );
    let chunks = mtmd
        .tokenize(
            MtmdInputText {
                text: prompt,
                add_special: false,
                parse_special: true,
            },
            &[&audio],
        )
        .map_err(|e| failed(&e))?;
    let prompt_tokens = chunks.total_tokens();
    if prompt_tokens >= CONTEXT as usize {
        return Err(EngineError::ContextFull {
            prompt_tokens,
            n_ctx: CONTEXT,
        });
    }
    let start = chunks
        .eval_chunks(mtmd, context, 0, 0, CONTEXT as i32, true)
        .map_err(|e| failed(&e))?;
    let seconds = samples.len().div_ceil(SAMPLE_RATE as usize);
    let most = (16 + TOKENS_PER_SECOND * seconds).min(CONTEXT as usize - prompt_tokens);
    let vocab = model.vocab();
    let mut sampler = LlamaSampler::greedy();
    let mut batch = LlamaBatch::new(1, 1);
    let mut said = Vec::new();
    let mut last = -1;
    for position in (start..).take(most) {
        let token = sampler.sample(context, last);
        if vocab.is_eog(token) {
            break;
        }
        said.extend_from_slice(&vocab.token_to_piece(token, true, None));
        batch.clear();
        batch
            .add(token, position, &[0], true)
            .map_err(|e| failed(&e))?;
        context.decode(&mut batch).map_err(|e| failed(&e))?;
        last = 0;
    }
    Ok(parse(&String::from_utf8_lossy(&said)))
}

/// Reads the model's answer, `language Persian<asr_text>…`, into a transcript.
pub(crate) fn parse(said: &str) -> Transcript {
    let said = said.trim();
    let Some((head, text)) = said.split_once("<asr_text>") else {
        return Transcript {
            language: None,
            text: said.to_string(),
        };
    };
    let name = head.trim().strip_prefix("language").unwrap_or(head).trim();
    let language = LANGUAGES
        .iter()
        .find(|(_, known)| known.eq_ignore_ascii_case(name))
        .map(|(tag, _)| (*tag).to_string());
    Transcript {
        language,
        text: text.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_names_its_language_before_the_text() {
        let heard = parse("language Persian<asr_text>سلام، حالت چطوره؟\n");
        assert_eq!(heard.language.as_deref(), Some("fa"));
        assert_eq!(heard.text, "سلام، حالت چطوره؟");
        let english = parse("language English<asr_text>Call my sister at five.");
        assert_eq!(english.language.as_deref(), Some("en"));
    }

    #[test]
    fn silence_and_unknown_names_have_no_language() {
        assert_eq!(parse("language None<asr_text>"), Transcript::default());
        let odd = parse("language Klingon<asr_text>Qapla'");
        assert_eq!((odd.language, odd.text.as_str()), (None, "Qapla'"));
        let bare = parse("just text");
        assert_eq!((bare.language, bare.text.as_str()), (None, "just text"));
    }

    #[test]
    fn every_language_has_one_tag_and_one_name() {
        let mut tags: Vec<_> = LANGUAGES.iter().map(|(tag, _)| *tag).collect();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), LANGUAGES.len());
        assert!(tags.contains(&"fa") && tags.contains(&"ar"));
    }
}
