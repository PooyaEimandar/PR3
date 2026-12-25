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

pub(crate) fn transcript_budget(samples: usize) -> usize {
    16 + TOKENS_PER_SECOND * samples.div_ceil(SAMPLE_RATE as usize)
}

/// What one stretch of audio said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Transcript {
    /// The language the model heard, as a tag from [`LANGUAGES`]; `None` when it heard no
    /// speech or named a language PR3 does not know.
    pub language: Option<String>,
    pub text: String,
}

/// A second reading can only come from the recognizer itself. Keep a close
/// runner-up for one complete word, never a partial token, number or punctuation.
#[derive(Default)]
pub(crate) struct Alternatives(Vec<(std::ops::Range<usize>, String, f32)>);

impl Alternatives {
    pub(crate) fn consider(&mut self, offset: usize, piece: &[u8], second: &[u8], gap: f32) {
        // The first word often has no leading space. Elsewhere such a token
        // could be a suffix of the preceding word, so don't replace it.
        fn word(bytes: &[u8], first: bool) -> Option<&str> {
            let token = std::str::from_utf8(bytes).ok()?;
            let text = token.strip_prefix(' ').or(first.then_some(token))?;
            (text.chars().count() >= 3 && text.chars().all(char::is_alphabetic)).then_some(text)
        }
        if (0.0..=CLOSE_MARGIN).contains(&gap)
            && let (Some(a), Some(b)) = (word(piece, offset == 0), word(second, offset == 0))
            && a.to_lowercase() != b.to_lowercase()
        {
            let end = offset + piece.len();
            self.0.push((end - a.len()..end, b.into(), gap));
        }
    }

    pub(crate) fn reading(self, said: &str) -> Option<String> {
        let (range, word, _) = self
            .0
            .into_iter()
            .filter(|(range, _, _)| {
                said.get(range.clone()).is_some()
                    && said[range.end..].chars().next().is_none_or(|c| {
                        c.is_whitespace()
                            || matches!(c, ',' | '.' | '?' | '!' | ':' | ';' | '،' | '؟')
                    })
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let mut other = said.to_owned();
        other.replace_range(range, &word);
        Some(other)
    }
}

/// Uncertainty is measured at the decoder, before any chat model sees the
/// text. A one-logit margin means the leading piece is at most e times as
/// likely as the alternative. This is a relative score, not a probability
/// that the word is correct.
pub(crate) const CLOSE_MARGIN: f32 = 1.0;

pub(crate) enum Alternative {
    Word(String),
    /// Byte positions in the trimmed transcript where a different decoding
    /// was plausible but splicing in the next token could corrupt a word.
    Recheck(Vec<usize>),
}

type Readings = (Transcript, Option<Alternative>);

pub(crate) fn term(text: &str) -> &str {
    text.trim_end_matches(['.', ',', '?', '!', '،', '؟', '。', '！', '？'])
}

/// Ignore differences in casing, spaces and sentence punctuation. A token
/// can be part of a UTF-8 character, so defer those decisions to a full read.
fn meaningful_choice(first: &[u8], second: &[u8]) -> bool {
    let normalize = |bytes: &[u8]| {
        std::str::from_utf8(bytes)
            .ok()
            .map(|s| term(s.trim()).to_lowercase())
    };
    match (normalize(first), normalize(second)) {
        (Some(a), Some(b)) => a != b,
        _ => first != second,
    }
}

struct Job {
    alternatives: bool,
    samples: Vec<f32>,
    reply: mpsc::Sender<Result<Readings, EngineError>>,
}

/// A loaded Qwen3-ASR model. Calls are answered one at a time, in order.
#[derive(Debug)]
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
    pub fn transcribe(&self, samples: Vec<f32>) -> Result<Transcript, EngineError> {
        self.readings(samples, false)
            .map(|(transcript, _)| transcript)
    }

    pub(crate) fn readings(
        &self,
        mut samples: Vec<f32>,
        alternatives: bool,
    ) -> Result<Readings, EngineError> {
        samples.truncate(LONGEST_SECONDS * SAMPLE_RATE as usize);
        let (reply, answer) = mpsc::channel();
        self.jobs
            .as_ref()
            .ok_or(EngineError::Stopped)?
            .send(Job {
                samples,
                alternatives,
                reply,
            })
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
        if !mtmd.support_audio() || mtmd.audio_sample_rate() != Some(SAMPLE_RATE) {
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
        let heard = transcribe(
            &model,
            &mut mtmd,
            &mut context,
            &job.samples,
            job.alternatives,
        );
        let _ = job.reply.send(heard);
    }
}

fn transcribe(
    model: &LlamaModel,
    mtmd: &mut MtmdContext,
    context: &mut llama_cpp_2::context::LlamaContext<'_>,
    samples: &[f32],
    alternatives: bool,
) -> Result<Readings, EngineError> {
    // Under a tenth of a second is no speech, and too short for the encoder.
    if samples.len() < SAMPLE_RATE as usize / 10 {
        return Ok((Transcript::default(), None));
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
    let most = transcript_budget(samples.len()).min(CONTEXT as usize - prompt_tokens);
    let vocab = model.vocab();
    let mut sampler = LlamaSampler::greedy();
    let mut batch = LlamaBatch::new(1, 1);
    let mut said = Vec::new();
    let mut candidates = Alternatives::default();
    let mut uncertain = Vec::new();
    let mut text_start = None;
    let mut last = -1;
    for position in (start..).take(most) {
        let token = sampler.sample(context, last);
        let piece = if vocab.is_eog(token) {
            Vec::new()
        } else {
            vocab.token_to_piece(token, true, None)
        };
        // A gap can occur inside a word or when deciding whether to stop.
        // Inspect only the transcript, never the language marker or a
        // dictation job that did not request alternatives.
        if let Some(start) = text_start {
            let logits = context.logits_ith(last);
            let best = logits[token.0 as usize];
            let mut runner = None;
            let mut score = best - CLOSE_MARGIN;
            for (id, &value) in (0_i32..).zip(logits) {
                if value > score && id != token.0 {
                    score = value;
                    runner = Some(llama_cpp_2::token::LlamaToken::new(id));
                }
            }
            if let Some(other) = runner {
                let second = if vocab.is_eog(other) {
                    Vec::new()
                } else {
                    vocab.token_to_piece(other, true, None)
                };
                if meaningful_choice(&piece, &second) {
                    let at = said.len() - start;
                    uncertain
                        .push(at + piece.iter().take_while(|b| b.is_ascii_whitespace()).count());
                    candidates.consider(at, &piece, &second, best - score);
                }
            }
        }
        if vocab.is_eog(token) {
            break;
        }
        said.extend_from_slice(&piece);
        if alternatives && text_start.is_none() {
            const MARKER: &[u8] = b"<asr_text>";
            text_start = said
                .windows(MARKER.len())
                .position(|p| p == MARKER)
                .map(|i| i + MARKER.len());
        }
        batch.clear();
        batch
            .add(token, position, &[0], true)
            .map_err(|e| failed(&e))?;
        context.decode(&mut batch).map_err(|e| failed(&e))?;
        last = 0;
    }
    let other = text_start
        .and_then(|at| std::str::from_utf8(&said[at..]).ok())
        .and_then(|raw| {
            if let Some(other) = candidates.reading(raw) {
                return Some(Alternative::Word(other.trim().to_owned()));
            }
            let leading = raw.len() - raw.trim_start().len();
            let len = term(raw.trim()).len();
            for offset in &mut uncertain {
                *offset = offset.saturating_sub(leading).min(len);
            }
            (!uncertain.is_empty()).then_some(Alternative::Recheck(uncertain))
        });
    Ok((parse(&String::from_utf8_lossy(&said)), other))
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
    #[test]
    fn acoustically_close_pieces_must_differ_in_meaningful_text() {
        for (first, second) in [
            (" Green", "green"),
            ("?", "."),
            ("!", ""),
            (" ", ""),
            ("é.", "É"),
        ] {
            assert!(!meaningful_choice(first.as_bytes(), second.as_bytes()));
        }
        for (first, second) in [
            (".", "++"),
            ("", "ing"),
            ("ly", "ling"),
            (" ports", " sports"),
            ("茶", "車"),
        ] {
            assert!(meaningful_choice(first.as_bytes(), second.as_bytes()));
        }
        assert!(meaningful_choice(&[0xc3], &[0xe0]));
    }

    #[test]
    fn only_close_complete_recognizer_words_can_change() {
        let mut candidates = super::Alternatives::default();
        candidates.consider(0, b" send", b" tend", 0.2);
        candidates.consider(8, b" files", b" tiles", 0.6);
        candidates.consider(14, b" today", b" later", 2.0);
        assert_eq!(
            candidates.reading(" sending files today.").as_deref(),
            Some(" sending tiles today.")
        );
        let mut candidates = super::Alternatives::default();
        candidates.consider(0, b" nine", b" 9", 0.1);
        candidates.consider(5, b" Cats", b" cats", 0.1);
        assert!(candidates.reading(" nine Cats").is_none());
    }

    use super::*;

    #[test]
    fn initial_words_need_no_space_but_suffixes_stay_literal() {
        let mut candidates = Alternatives::default();
        candidates.consider(0, "Écrire".as_bytes(), "Décrire".as_bytes(), 0.4);
        assert_eq!(
            candidates.reading("Écrire le plan?").as_deref(),
            Some("Décrire le plan?")
        );
        let mut candidates = Alternatives::default();
        candidates.consider(2, b"load", b"code", 0.1);
        assert_eq!(candidates.reading("Upload the file."), None);
        let mut candidates = Alternatives::default();
        candidates.consider(0, b"Draw", b"Drop", 0.1);
        assert_eq!(candidates.reading("Drawing a circle."), None);
    }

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
