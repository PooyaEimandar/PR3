//! Voice to voice with LFM3-Omni: PR3's calls (docs Sec. 4.3, "Speech, voice first").
//! One model hears the user, answers, and says its answer in the chosen language and
//! voice. Both files, the model and its audio projector (which holds the audio encoder
//! and the speech codec), stay on the device.
//!
//! A [`VoiceChat`] keeps the model and one conversation on its own thread, on four
//! sequences of one context. The caller passes the microphone's audio with
//! [`VoiceChat::hear`] while the user talks: the model hears it as it comes, under its
//! speech-recognition prompt ("Perform ASR in Arabic."), so once the user stops
//! ([`VoiceChat::answer`]) what they said is written out in about a tenth of a second.
//! With a [`Recognizer`] of the caller's, the turn is kept in memory and heard by that
//! once it ends instead.
//! A configured writer can take the question first. Otherwise the speech model
//! drafts an answer, greedily as the model card advises for text, on a
//! copy of the conversation. On replayed live calls it answered clear turns well, in
//! about a tenth of a second, but lost its way on unclear ones: to a sound or half a
//! sentence it said who it was ("I'm PR3, made by Pooya Eimandar", or "LFM3-Omni, built
//! by Liquid AI" without that in its instructions), said the user's words back, or
//! repeated an answer it had given, and no instructions or banned words cured that. So
//! the draft is judged once its first two pieces are written ([`DECIDE_ON`]), and one
//! that does any of these ([`lost`]) is not said: a [`Writer`], PR3's own chat model in
//! the app, answers instead. The call stays quiet until the first phrase is ready.
//! A good draft is spoken as the rest is written. Either answer ends before a
//! sentence that names PR3 when neither its first nor the user did. Each sentence is spoken as soon
//! as it is whole, by the same model under its speech prompt ("Perform TTS in Arabic
//! using a male voice."), and what was said goes into the conversation, whoever wrote
//! it. Measured on a Mac, the model's own interleaved speech started sooner, but spoke
//! only English, in one voice: in Arabic it read the Arabic text with English sounds;
//! and answering the audio directly, it repeated Arabic questions back instead of
//! answering them. Answers stream back as
//! text and 24 kHz audio, and stop early when the caller says so, as when the user
//! talks over them. Hearing is ported from llama.cpp's realtime server
//! (`tools/server/server-realtime.cpp`), speech from its `llama-tts`, at the pinned
//! version.

mod ffi;
mod reading;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use self::reading::{Alternatives, term};
use crate::{EngineError, backend};
use pr3_prompt::Utf8Stream;

/// The microphone's audio: 16 kHz mono, as 32-bit floats from -1 to 1.
pub const HEARD_RATE: u32 = 16_000;
/// The voice's audio: 24 kHz mono.
pub const SPOKEN_RATE: u32 = 24_000;

/// The languages LFM3-Omni speaks, by the tag PR3 stores and the name the model is told.
/// It understands more than it speaks; these are the ones it answers in aloud.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("en", "American English"),
    ("en-GB", "British English"),
    ("es", "Spanish"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("he", "Hebrew"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("sv", "Swedish"),
    ("tr", "Turkish"),
    ("zh", "Chinese"),
];

/// The model's two voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Gender {
    #[default]
    Female,
    Male,
}

impl Gender {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Female => "female",
            Self::Male => "male",
        }
    }
}

/// How a conversation starts.
#[derive(Debug, Clone)]
pub struct VoiceConfig {
    /// On the GPU (Metal on Apple devices); otherwise on the CPU.
    pub gpu: bool,
    /// Context window in tokens: about 12.5 a second of the user's speech, and the
    /// answers' text. When it fills, the conversation starts over.
    pub context: u32,
    /// The language PR3 speaks, a tag from [`LANGUAGES`]; another is passed on as given.
    pub language: String,
    pub voice: Gender,
    /// The system turn of the conversation.
    pub instructions: String,
    /// Seeds the voice's sampling; `None` for a new seed each sentence.
    pub seed: Option<u32>,
    /// CPU threads for the model's work: by default as many as the device has, up to
    /// four.
    pub threads: usize,
    /// Hears the user in place of the call model, which still hears the turns this one
    /// makes nothing of, and very long ones.
    pub recognizer: Option<Arc<dyn Recognizer>>,
    /// Allow one recognition pass during the caller's pause. Keeps a bounded
    /// copy of this turn in memory in case the caller continues.
    pub early_transcription: bool,
    /// Answers selected turns directly and replaces poor drafts. Without one,
    /// the model's own is always said.
    pub writer: Option<Arc<dyn Writer>>,
    /// Whether the writer waits while speech is made, for a writer on the same CPU: on a
    /// Galaxy S25 Ultra the two models at once made speech slower than it was played,
    /// and the phone's speaker ran dry dozens of times in each market answer, with a
    /// click each time.
    pub writer_waits: bool,
}

/// Hears what the user said in a call.
pub trait Recognizer: Send + Sync {
    /// The text of one turn, 16 kHz mono audio.
    fn transcribe(&self, audio: &[f32]) -> Result<String, String>;
}

impl std::fmt::Debug for dyn Recognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recognizer")
    }
}

/// Writes an answer before or in place of the speech model. Told the call's
/// exchanges so far, each what the user said and what PR3 said back, what the user just
/// said, and what the answer `need`s, it calls `piece` with each piece of its answer as
/// it is written, and stops early once `piece` returns false. The answer is said in the
/// call's language and voice.
pub trait Writer: Send + Sync {
    /// Choose only between the two readings supported by the audio, locally.
    fn resolve(
        &self,
        _before: &[(String, String)],
        _heard: &str,
        _alternative: &str,
        _stop: &AtomicBool,
    ) -> Reading {
        Reading::Original
    }

    /// This writer owns the whole conversation, including error handling.
    /// Skip the speech model's separate dialogue history and never substitute
    /// an unverified answer if the writer returns without a response.
    fn owns_conversation(&self) -> bool {
        false
    }

    /// Route to this writer before drafting. A writer may leave quick exchanges
    /// to the speech model and handle questions and corrections directly.
    fn prefers(&self, _heard: &str) -> bool {
        false
    }

    /// The call goes on in `language`: the next answer is said in it.
    fn change_language(&self, _language: &str) {}

    fn write(
        &self,
        before: &[(String, String)],
        heard: &str,
        need: Need,
        stop: &Arc<AtomicBool>,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String>;
}

/// The result of resolving an acoustic ambiguity before committing a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Original,
    Alternative,
    Unclear,
}

/// What a [`Writer`] is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Neither acoustic reading made sense. Ask for clarification locally.
    Clarify,
    /// A conversational answer or a correction to the call model's draft.
    Answer,
    /// An answer with current facts: the call model, which knows nothing after its
    /// training, turned the question down for want of them, as when asked what Bitcoin
    /// will cost next week it said "I can't predict Bitcoin prices". A web search, where
    /// the user allows one, tells what the market shows.
    CurrentFacts,
}

impl std::fmt::Debug for dyn Writer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Writer")
    }
}

impl VoiceConfig {
    pub fn new(language: &str, voice: Gender) -> Self {
        Self {
            gpu: cfg!(target_vendor = "apple"),
            context: 8192,
            language: language.to_string(),
            voice,
            instructions: instructions(language),
            seed: None,
            threads: std::thread::available_parallelism().map_or(4, |n| n.get().min(4)),
            recognizer: None,
            early_transcription: false,
            writer: None,
            writer_waits: false,
        }
    }
}

/// The name LFM3-Omni knows `language` by, as a [`Writer`] is told it too.
pub fn language_name(language: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(tag, _)| tag.eq_ignore_ascii_case(language))
        .map_or(language, |(_, name)| name)
}

/// The name the model's speech recognition knows `language` by.
fn heard_name(language: &str) -> &str {
    match language_name(language) {
        "American English" | "British English" => "English",
        name => name,
    }
}

/// The system turn for a call in `language`. The model was taught to call itself
/// LFM3-Omni, made by Liquid AI: told only that it was PR3, it said so anyway, answered
/// "your name is PR3" with "No, I'm LFM3-Omni", and then put that into its answers to
/// whatever came next. Named plainly, with who made it, it answered as PR3 throughout;
/// "only when asked" in place of "when asked" brought Liquid AI back.
pub fn instructions(language: &str) -> String {
    format!(
        "Your name is PR3. You are a private assistant that runs on the user's own \
         device, made by Pooya Eimandar, and you are talking with the user out loud. When \
         asked who you are or who made you, say that you are PR3, made by Pooya Eimandar. \
         Never call yourself LFM, Omni or a language model, and never mention Liquid AI. \
         The user is the person talking to you; you are not the user. Answer what the user \
         just said in {}, in one to three short spoken sentences, with no lists, symbols \
         or formatting, and do not repeat the user's words back. Answer directly and \
         naturally without announcing that you are thinking. Respond with text.",
        language_name(language)
    )
}

/// The model's speech prompt for `text`, as its "tts" chat template renders it.
fn speech_prompt(language: &str, voice: Gender, text: &str) -> String {
    format!(
        "{BEGIN}<|im_start|>system\nPerform TTS in {} using a {} voice.{END}{USER}{text}{END}\
         <|im_start|>assistant\n<think></think><|audio_start|>",
        language_name(language),
        voice.as_str()
    )
}

/// What PR3 says in `language` as a call begins, to the user by `name` when it is
/// known: "Hello Ada, how can I help you?"
pub fn greeting(language: &str, name: Option<&str>) -> String {
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    let (with, without) = match language.to_ascii_lowercase().as_str() {
        "ar" => (
            "مرحبا {}، كيف يمكنني مساعدتك؟",
            "مرحبا، كيف يمكنني مساعدتك؟",
        ),
        "da" => (
            "Hej {}, hvordan kan jeg hjælpe dig?",
            "Hej, hvordan kan jeg hjælpe dig?",
        ),
        "de" => (
            "Hallo {}, wie kann ich dir helfen?",
            "Hallo, wie kann ich dir helfen?",
        ),
        "el" => (
            "Γεια σου {}, πώς μπορώ να σε βοηθήσω;",
            "Γεια σου, πώς μπορώ να σε βοηθήσω;",
        ),
        "es" => (
            "Hola {}, ¿en qué puedo ayudarte?",
            "Hola, ¿en qué puedo ayudarte?",
        ),
        "fi" => ("Hei {}, miten voin auttaa?", "Hei, miten voin auttaa?"),
        "fr" => (
            "Bonjour {}, comment puis-je vous aider ?",
            "Bonjour, comment puis-je vous aider ?",
        ),
        "he" => ("שלום {}, איך אפשר לעזור?", "שלום, איך אפשר לעזור?"),
        "it" => (
            "Ciao {}, come posso aiutarti?",
            "Ciao, come posso aiutarti?",
        ),
        "ja" => (
            "こんにちは、{}さん。何かお手伝いできることはありますか？",
            "こんにちは。何かお手伝いできることはありますか？",
        ),
        "ko" => (
            "안녕하세요, {}님. 무엇을 도와드릴까요?",
            "안녕하세요. 무엇을 도와드릴까요?",
        ),
        "nl" => (
            "Hallo {}, waarmee kan ik je helpen?",
            "Hallo, waarmee kan ik je helpen?",
        ),
        "pl" => ("Cześć {}, w czym mogę pomóc?", "Cześć, w czym mogę pomóc?"),
        "pt" => ("Olá {}, como posso ajudar?", "Olá, como posso ajudar?"),
        "sv" => (
            "Hej {}, hur kan jag hjälpa dig?",
            "Hej, hur kan jag hjälpa dig?",
        ),
        "tr" => (
            "Merhaba {}, size nasıl yardımcı olabilirim?",
            "Merhaba, size nasıl yardımcı olabilirim?",
        ),
        "zh" => (
            "你好，{}，有什么可以帮你的吗？",
            "你好，有什么可以帮你的吗？",
        ),
        _ => (
            "Hello {}, how can I help you?",
            "Hello, how can I help you?",
        ),
    };
    name.map_or_else(|| without.to_string(), |name| with.replacen("{}", name, 1))
}

/// Short openings rotate independently of the fixed sample used for timing
/// speech during warm-up. The name comes only from a confirmed memory.
pub fn call_opening(language: &str, name: Option<&str>, turn: usize) -> String {
    let name = name.map(str::trim).filter(|s| !s.is_empty());
    let lines = match language {
        "ar" => ["أهلاً{}.", "مرحباً{}، أنا أسمعك.", "أهلاً بك{}."],
        "da" => ["Hej{}.", "Hej{}, jeg lytter.", "Godt at høre fra dig{}."],
        "de" => ["Hallo{}.", "Hi{}, ich höre zu.", "Schön, dich zu hören{}."],
        "el" => ["Γεια σου{}.", "Σε ακούω{}.", "Χαίρομαι που σε ακούω{}."],
        "es" => ["Hola{}.", "Te escucho{}.", "Qué gusto oírte{}."],
        "fi" => ["Hei{}.", "Moi{}, kuuntelen.", "Kiva kuulla sinusta{}."],
        "fr" => [
            "Salut{}.",
            "Bonjour{}, je t’écoute.",
            "Ça fait plaisir de t’entendre{}.",
        ],
        "he" => ["שלום{}.", "היי{}, אני כאן.", "טוב לשמוע אותך{}."],
        "it" => ["Ciao{}.", "Ti ascolto{}.", "Che bello sentirti{}."],
        "ja" => [
            "こんにちは{}。",
            "もしもし{}。",
            "お話を聞かせてください{}。",
        ],
        "ko" => ["안녕하세요{}.", "듣고 있어요{}.", "반가워요{}."],
        "nl" => ["Hoi{}.", "Hallo{}, ik luister.", "Fijn je te horen{}."],
        "pl" => ["Cześć{}.", "Słucham{}.", "Miło cię słyszeć{}."],
        "pt" => ["Olá{}.", "Oi{}, estou ouvindo.", "Que bom ouvir você{}."],
        "sv" => [
            "Hej{}.",
            "Hallå{}, jag lyssnar.",
            "Kul att höra från dig{}.",
        ],
        "tr" => ["Selam{}.", "Seni dinliyorum{}.", "Sesini duymak güzel{}."],
        "zh" => ["你好{}。", "嗨{}，我在听。", "很高兴听到你的声音{}。"],
        _ => [
            "Hey{}.",
            "Hi{}, what's on your mind?",
            "Good to hear from you{}.",
        ],
    };
    let address = name.map_or_else(String::new, |name| match language {
        "ja" => format!("、{name}さん"),
        "ko" => format!(", {name}님"),
        "zh" => format!("，{name}"),
        "ar" => format!(" يا {name}"),
        _ => format!(", {name}"),
    });
    lines[turn % lines.len()].replace("{}", &address)
}

/// Why the model's own answer to `heard` would not do, if it would not. Its clearest
/// signs of having lost its way, from replays of two live calls: it names itself
/// (it said who it was to sounds and half sentences, and the user asking who it is
/// is better answered by the [`Writer`] too); it says the user's words back; or it says
/// much the same as an answer already given in the call, which it copies once said.
/// Its confidence told nothing: those answers were as sure as good ones.
fn lost(heard: &str, draft: &str, before: &[(String, String)]) -> Option<Lost> {
    let draft_plain = plain(draft);
    if draft_plain.is_empty() {
        return Some(Lost::Empty);
    }
    if wants_current_facts(draft) || asks_current_facts(heard) {
        return Some(Lost::Outdated);
    }
    if names_itself(draft) {
        return Some(Lost::Names);
    }
    let heard_plain = plain(heard);
    let heard_len = heard_plain.chars().count();
    if heard_len > 0
        && (heard_plain.contains(&draft_plain)
            || (heard_len >= 3 && draft_plain.starts_with(&heard_plain))
            || (heard_len >= 8 && draft_plain.contains(&heard_plain)))
    {
        return Some(Lost::Echo);
    }
    let mine = trigrams(&draft_plain);
    let length = draft_plain.chars().count();
    let repeats = before.iter().any(|(_, said)| {
        let earlier = plain(said);
        // At the decision point only the opening is available. Comparing
        // it with a much longer reply hides even a nearly verbatim copy.
        if length >= 60 && earlier.chars().count() > length {
            let opening = trigrams(&earlier.chars().take(length).collect::<String>());
            if mine.intersection(&opening).count() * 5 >= mine.len().max(opening.len()) * 4 {
                return true;
            }
        }
        let theirs = trigrams(&earlier);
        let more = mine.len().max(theirs.len()).max(1);
        // Three in five of the longer answer's runs of three letters: much the same
        // answer, not one fact of an earlier answer said again.
        mine.intersection(&theirs).count() * 5 >= more * 3
    });
    repeats.then_some(Lost::Repeats)
}

/// Whether `draft` turns the question down for want of current facts, or of a forecast
/// or advice that would rest on them: "I can't predict Bitcoin prices", "I don't have
/// real-time data". Its refusals are recognized in English only for now.
fn wants_current_facts(draft: &str) -> bool {
    let text = draft.to_lowercase().replace('\u{2019}', "'");
    let refuses = [
        "can't",
        "cannot",
        "can not",
        "unable to",
        "not able to",
        "don't have",
        "do not have",
        "no access",
        "not possible to",
    ]
    .iter()
    .any(|words| text.contains(words));
    let current = [
        "predict",
        "forecast",
        "real-time",
        "real time",
        "current",
        "latest",
        "up-to-date",
        "up to date",
        "live data",
        "browse",
        "look up",
        "check the",
        "access to",
        "the internet",
        "the web",
        "financial advice",
        "investment advice",
    ]
    .iter()
    .any(|words| text.contains(words));
    refuses && current
}

/// Whether `heard` asks after a price or a market, which the call model knows only as
/// they were when it was trained, and answers from that as if it were now. Other current
/// facts, the news or the weather, go to the writer only when the model turns them
/// down. Recognized in English only for now.
pub fn asks_current_facts(heard: &str) -> bool {
    asks_about_markets(heard)
        || heard.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word.to_lowercase().as_str(),
                "forecast" | "forecasts" | "weather" | "headlines"
            )
        })
}

/// The market-specific subset of current-fact questions. A weather forecast
/// should not receive the financial cautions when a search is unavailable.
pub fn asks_about_markets(heard: &str) -> bool {
    let text = heard.to_lowercase();
    text.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word,
            "price"
                | "prices"
                | "market"
                | "markets"
                | "stock"
                | "stocks"
                | "crypto"
                | "bitcoin"
                | "btc"
                | "ethereum"
                | "invest"
                | "investing"
                | "investment"
        )
    }) || text.contains("exchange rate")
}

/// Whether `heard` doubts the facts just given, or asks for them again: "Your data is
/// outdated." On a phone the call model answered that, after the writer's market
/// answer, with "data can indeed become stale over time" and an old price. Recognized
/// in English only for now.
fn doubts_facts(heard: &str) -> bool {
    let text = heard.to_lowercase().replace('\u{2019}', "'");
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|word| {
        matches!(
            *word,
            "outdated"
                | "old"
                | "stale"
                | "wrong"
                | "incorrect"
                | "inaccurate"
                | "mistake"
                | "mistaken"
                | "sure"
                | "update"
                | "updated"
                | "newer"
                | "newest"
                | "latest"
                | "today"
                | "current"
                | "currently"
        )
    }) || [
        "out of date",
        "not right",
        "not correct",
        "not true",
        "check again",
        "look again",
        "right now",
    ]
    .iter()
    .any(|words| text.contains(words))
}

/// Resolves explicit follow-ups against the preceding public search, when available.
pub fn search_words(previous_search: Option<&str>, heard: &str) -> String {
    let Some(previous) = previous_search else {
        return heard.to_owned();
    };
    let lower = heard.trim().to_lowercase().replace('’', "'");
    if lower.starts_with("and ")
        || lower.starts_with("what about ")
        || lower.starts_with("how about ")
    {
        format!("{previous} {heard}")
    } else if doubts_facts(heard)
        && !asks_current_facts(heard)
        && [
            "your data",
            "your answer",
            "that ",
            "that's ",
            "those ",
            "are you sure",
            "check again",
            "look again",
            "what is it ",
        ]
        .iter()
        .any(|reference| lower.contains(reference))
    {
        previous.to_owned()
    } else {
        heard.to_owned()
    }
}

/// Whether `text` names PR3, the call model or its provider. A person's
/// name alone could belong to the caller.
fn names_itself(text: &str) -> bool {
    ["PR3", "LFM", "Liquid AI"]
        .iter()
        .any(|name| text.contains(name))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lost {
    Empty,
    /// It turned the question down for want of current facts.
    Outdated,
    Names,
    Echo,
    Repeats,
}

/// `text`'s letters and digits, lower-cased, without spaces or punctuation.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The runs of three characters in `text`.
fn trigrams(text: &str) -> std::collections::HashSet<[char; 3]> {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}

/// A piece of an answer, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Spoken {
    /// What the user said, as the model heard it; first, once. Empty when it heard no
    /// words, as in a noise: then nothing is answered, and the turn is forgotten.
    Heard(String),
    /// Text of what is being said; pieces join with nothing in between.
    Text(String),
    /// Speech, 24 kHz mono.
    Audio(Vec<f32>),
    /// The answer ended; `stopped` when the caller stopped it.
    Done { stopped: bool },
}

/// An answer under way.
pub struct Answer {
    pub spoken: mpsc::Receiver<Result<Spoken, EngineError>>,
    stop: Arc<AtomicBool>,
}

impl Answer {
    /// Stops the answer at its next step; what was said so far stays in the conversation.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

enum Job {
    Hear(Vec<f32>),
    PrepareTranscript,
    DiscardTurn,
    Answer {
        spoken: mpsc::Sender<Result<Spoken, EngineError>>,
        stop: Arc<AtomicBool>,
    },
    Greet {
        text: String,
        spoken: mpsc::Sender<Result<Spoken, EngineError>>,
        stop: Arc<AtomicBool>,
    },
    Language(String, Option<Arc<dyn Recognizer>>),
    StartOver,
}

/// LFM3-Omni and one spoken conversation.
pub struct VoiceChat {
    output_muted: Arc<AtomicBool>,
    jobs: Option<mpsc::Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    speed: f64,
}

impl VoiceChat {
    /// Loads the model and its projector on the voice's own thread and waits until they
    /// are ready.
    pub fn open(model: &Path, projector: &Path, config: VoiceConfig) -> Result<Self, EngineError> {
        for path in [model, projector] {
            if !path.is_file() {
                return Err(EngineError::Load(format!("{} not found", path.display())));
            }
        }
        let (ready, loaded) = mpsc::channel();
        let (jobs, inbox) = mpsc::channel();
        let (model, projector) = (model.to_path_buf(), projector.to_path_buf());
        let output_muted = Arc::new(AtomicBool::new(false));
        let muted = Arc::clone(&output_muted);
        let thread = std::thread::Builder::new()
            .name("pr3-voice".to_string())
            .spawn(move || run(&model, &projector, config, &ready, &inbox, muted))
            .map_err(|e| EngineError::Backend(e.to_string()))?;
        match loaded.recv() {
            Ok(Ok(speed)) => Ok(Self {
                jobs: Some(jobs),
                output_muted,
                thread: Some(thread),
                speed,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(EngineError::Load("the voice thread stopped".to_string()))
            }
        }
    }

    /// Skip speech synthesis while keeping the transcript and conversation.
    /// Once unmuted, resume at a phrase boundary.
    pub fn mute_output(&self, muted: bool) {
        self.output_muted.store(muted, Ordering::SeqCst);
    }

    /// Seconds of speech generated per second during silent warm-up.
    /// Above 1 the model speaks faster than it is heard. On a GPU the first
    /// sentence is slower than the rest, as the GPU prepares its work; on a CPU it is
    /// about as fast as a call's.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    fn send(&self, job: Job) -> Result<(), EngineError> {
        self.jobs
            .as_ref()
            .ok_or(EngineError::Stopped)?
            .send(job)
            .map_err(|_| EngineError::Stopped)
    }

    /// Adds the user's speech, 16 kHz mono, to the turn they are taking; the first
    /// audio after an answer opens a new turn. Returns at once: the model hears it on
    /// its own thread, after any answer under way.
    pub fn hear(&self, samples: Vec<f32>) -> Result<(), EngineError> {
        self.send(Job::Hear(samples))
    }

    /// Finish recognition on the voice worker while the turn is still open.
    /// A later `hear` invalidates this result. Only `answer` can call the writer.
    pub fn prepare_transcript(&self) -> Result<(), EngineError> {
        self.send(Job::PrepareTranscript)
    }

    /// Cancel unfinished speech without losing any completed exchanges.
    pub fn discard_turn(&self) -> Result<(), EngineError> {
        self.send(Job::DiscardTurn)
    }

    /// Ends the user's turn and answers it. Pieces arrive on [`Answer::spoken`] as they
    /// are made, much faster than they are spoken, and end with [`Spoken::Done`].
    pub fn answer(&self) -> Result<Answer, EngineError> {
        let (spoken, receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.send(Job::Answer {
            spoken,
            stop: Arc::clone(&stop),
        })?;
        Ok(Answer {
            spoken: receiver,
            stop,
        })
    }

    /// Says `text` to open the conversation, as PR3 greeting the user, before they say
    /// anything; it goes into the conversation as PR3's first words. Pieces arrive as
    /// for [`VoiceChat::answer`], with no [`Spoken::Heard`].
    pub fn greet(&self, text: &str) -> Result<Answer, EngineError> {
        let (spoken, receiver) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.send(Job::Greet {
            text: text.to_string(),
            spoken,
            stop: Arc::clone(&stop),
        })?;
        Ok(Answer {
            spoken: receiver,
            stop,
        })
    }

    /// Goes on in `language`, a tag from [`LANGUAGES`], hearing the user with
    /// `recognizer` where there is one. It takes effect after any answer under way;
    /// a turn the user is still taking is dropped. A [`Writer`] that owns the
    /// conversation keeps what was said, and otherwise it starts over.
    pub fn change_language(
        &self,
        language: &str,
        recognizer: Option<Arc<dyn Recognizer>>,
    ) -> Result<(), EngineError> {
        self.send(Job::Language(language.to_owned(), recognizer))
    }

    /// Forgets the conversation; the next turn starts a new one.
    pub fn start_over(&self) -> Result<(), EngineError> {
        self.send(Job::StartOver)
    }
}

impl Drop for VoiceChat {
    fn drop(&mut self) {
        self.jobs = None; // ends the thread's loop
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The turn markup of LFM3's chat template (ChatML, every answer opening with an empty
/// `<think></think>`); the model must know each marker as one token.
const BEGIN: &str = "<|startoftext|>";
const USER: &str = "<|im_start|>user\n";
const END: &str = "<|im_end|>\n";
const ASSISTANT: &str = "<|im_start|>assistant\n<think></think>";

/// Room kept free for a turn, its answer and the sentence being spoken: when less is
/// left before a new turn, the conversation starts over. About a minute of speech.
const ROOM: i32 = 1024;
/// Tokens an answer may take: far more than three short sentences.
const LONGEST_ANSWER: usize = 400;
/// The model's own answer is judged once this many pieces of it are written to say
/// (all of it, when shorter), so a long answer starts as soon as a short one. On the
/// replayed turns of three live calls, 60 in all, two pieces were judged as the whole
/// answer was; on the first alone, 12 were not (a sentence naming PR3 came second, or
/// "Hi!" passed for the user's "Hi there.").
const DECIDE_ON: usize = 2;
/// Tokens of what the user said in one turn.
const LONGEST_HEARD: usize = 300;
/// The longest turn kept for a [`Recognizer`], a minute. The app ends a turn sooner.
const LONGEST_RECORDING: usize = 60 * HEARD_RATE as usize;
/// A turn with less speech than this, 0.1 s, is not heard: in silence the model's
/// hearing wrote "you". The caller decides when someone talks; this is a floor.
const QUIETEST_TURN: usize = HEARD_RATE as usize / 10;
/// Match the call gate between answers (-60 dBFS). During playback the
/// microphone already applies a stricter threshold before it opens a turn.
const FRAME: usize = HEARD_RATE as usize / 50;
const SPEECH_LEVEL: f32 = 0.001;

/// Align independent transcripts around one disputed term. Preserve the
/// primary transcript's formatting. Reject insertions, deletions and
/// unrelated rewrites. A term may have been split into two spoken words.
pub fn reading_change<'a>(
    heard: &str,
    other: &'a str,
) -> Option<(std::ops::Range<usize>, &'a str)> {
    fn terms(text: &str) -> Vec<std::ops::Range<usize>> {
        let mut next = 0;
        text.split_whitespace()
            .map(|raw| {
                let tail = &text[next..];
                let start = text.len() - tail.trim_start().len();
                next = start + raw.len();
                let word = term(raw);
                start..start + word.len()
            })
            .collect()
    }
    let a = terms(heard);
    let b = terms(other);
    let same = |(left, right): &(&std::ops::Range<usize>, &std::ops::Range<usize>)| {
        heard[(*left).clone()].to_lowercase() == other[(*right).clone()].to_lowercase()
    };
    let start = a.iter().zip(&b).take_while(same).count();
    let end = a[start..]
        .iter()
        .rev()
        .zip(b[start..].iter().rev())
        .take_while(same)
        .count();
    let a = &a[start..a.len() - end];
    let b = &b[start..b.len() - end];
    if !matches!((a.len(), b.len()), (1, 1) | (1, 2) | (2, 1)) {
        return None;
    }
    let range = a.first()?.start..a.last()?.end;
    let second = &other[b.first()?.start..b.last()?.end];
    let first = &heard[range.clone()];
    if !first.chars().any(char::is_alphabetic) || !second.chars().any(char::is_alphabetic) {
        return None;
    }
    // A word split must not add an instruction or drop a qualification.
    if a.len() != b.len() && plain(first) != plain(second) {
        return None;
    }
    Some((range, second))
}

/// The samples of `audio` in frames loud enough to be speech.
fn voiced(audio: &[f32]) -> usize {
    audio
        .chunks(FRAME)
        .filter(|frame| {
            let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
            power.sqrt() > SPEECH_LEVEL
        })
        .map(<[f32]>::len)
        .sum()
}

struct Conversation {
    output_muted: Arc<AtomicBool>,
    llama: ffi::Loaded,
    instructions: String,
    language: String,
    voice: Gender,
    seed: Option<u32>,
    /// Positions the conversation uses.
    n_past: i32,
    /// The user's turn being heard, on its own sequence: its stream, and the positions
    /// it uses.
    turn: Option<(ffi::Stream, i32)>,
    /// What closes the last answer, written before the next turn.
    closing: &'static str,
    /// A failure while hearing, reported by the next answer.
    failed: Option<EngineError>,
    recognizer: Option<Arc<dyn Recognizer>>,
    /// The turn being heard, for the recognizer.
    recording: Vec<f32>,
    /// Samples of the turn being heard that are loud enough to be speech.
    voiced: usize,
    /// Answers when the model's own would not do.
    writer: Option<Arc<dyn Writer>>,
    /// The host owns the dialogue. The voice model only hears and speaks.
    hosted: bool,
    /// Whether the writer waits while speech is made ([`VoiceConfig::writer_waits`]).
    writer_waits: bool,
    /// The call's exchanges so far: what the user said and what PR3 said back.
    exchanges: Vec<(String, String)>,
    /// Whether the last answer was the writer's, with current facts: a doubt about them
    /// next goes to the writer too.
    facts_last: bool,
    /// Seconds of speech a character of text made, as last measured: how long a
    /// sentence will be, before its speech is made.
    spoken_per_char: Option<f64>,
    /// Wall time includes prompt processing and delivery overhead.
    last_speech_rate: Option<f64>,
}

fn run(
    model: &Path,
    projector: &Path,
    mut config: VoiceConfig,
    ready: &mpsc::Sender<Result<f64, EngineError>>,
    inbox: &mpsc::Receiver<Job>,
    output_muted: Arc<AtomicBool>,
) {
    let early_transcription = config.early_transcription;
    let recognizer = config.recognizer.take();
    let mut talk = match load_voice(model, projector, config, output_muted) {
        Ok(talk) => talk,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let speed = talk.warm_up();
    talk.recognizer = recognizer;
    if ready.send(Ok(speed)).is_err() {
        return;
    }
    serve(&mut talk, inbox, early_transcription);
}

/// Synthesize existing text with the call voice, without opening a conversation,
/// warming up recognition or asking a language model to generate a reply.
pub fn read_aloud(
    model: &Path,
    projector: &Path,
    config: VoiceConfig,
    text: &str,
    stop: &AtomicBool,
    out: &mut dyn FnMut(Vec<f32>),
) -> Result<(), EngineError> {
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut talk = load_voice(model, projector, config, Arc::default())?;
    let mut sentences = Sentences::default();
    // Bound even a long unbroken OCR line or URL. Feed the normal call
    // sentence splitter in small pieces so its pending buffer stays bounded.
    let mut remaining = text;
    while !remaining.is_empty() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut end = remaining.len().min(768);
        while !remaining.is_char_boundary(end) {
            end -= 1;
        }
        let (chunk, rest) = remaining.split_at(end);
        remaining = rest;
        let mut ready = sentences.push(chunk);
        if (remaining.is_empty() || sentences.pending.len() >= 768)
            && let Some(last) = sentences.finish()
        {
            ready.push(last);
        }
        for sentence in ready {
            if !talk.speak(&sentence, stop, &mut |samples| {
                if !stop.load(Ordering::Relaxed) {
                    out(samples);
                }
            })? {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn load_voice(
    model: &Path,
    projector: &Path,
    config: VoiceConfig,
    output_muted: Arc<AtomicBool>,
) -> Result<Conversation, EngineError> {
    let loaded = backend().and_then(|_| {
        ffi::Loaded::load(
            model,
            projector,
            config.gpu,
            config.context,
            i32::try_from(config.threads.max(1)).unwrap_or(4),
        )
        .map_err(EngineError::Load)
    });
    let loaded = loaded.and_then(|llama| {
        let markers = [
            "<|startoftext|>",
            "<|im_start|>",
            "<|im_end|>",
            "<|mixed_start|>",
        ];
        for marker in markers {
            if llama.tokenize(marker).map(|t| t.len()) != Ok(1) {
                return Err(EngineError::Load(format!(
                    "not LFM3-Omni's chat format: {marker} is not a token"
                )));
            }
        }
        Ok(llama)
    });
    let loaded = loaded.map(|mut llama| {
        // An answer stays in text; the speech is made apart, sentence by sentence.
        let switches = ["<|audio_start|>", "<|mixed_start|>", "<|audio_out|>"]
            .iter()
            .filter_map(|marker| match llama.tokenize(marker) {
                Ok(tokens) if tokens.len() == 1 => tokens.first().copied(),
                _ => None,
            })
            .collect();
        llama.ban(switches);
        llama
    });
    Ok(Conversation {
        output_muted,
        llama: loaded?,
        instructions: config.instructions,
        language: config.language,
        voice: config.voice,
        seed: config.seed,
        n_past: 0,
        turn: None,
        closing: "",
        failed: None,
        voiced: 0,
        recognizer: None,
        recording: Vec::new(),
        hosted: config
            .writer
            .as_ref()
            .is_some_and(|writer| writer.owns_conversation()),
        writer: config.writer,
        writer_waits: config.writer_waits,
        exchanges: Vec::new(),
        facts_last: false,
        spoken_per_char: None,
        last_speech_rate: None,
    })
}

type Transcript = (String, Option<String>);

/// Finishing the recognizer consumes its stream. Keep the exact samples until
/// the caller commits or resumes. Longer turns stay on the normal streaming
/// path to bound both storage and the cost of reopening the stream.
#[derive(Default)]
struct TurnPreview {
    samples: Vec<f32>,
    transcript: Option<Transcript>,
}

const PREVIEW_LIMIT: usize = 12 * HEARD_RATE as usize;

fn serve(talk: &mut Conversation, inbox: &mpsc::Receiver<Job>, early_transcription: bool) {
    let new_preview = || early_transcription.then(TurnPreview::default);
    let mut preview = new_preview();
    while let Ok(job) = inbox.recv() {
        match job {
            Job::Hear(samples) => {
                if samples.is_empty() {
                    continue;
                }
                if let Some(pending) = &mut preview {
                    if pending.transcript.is_some() {
                        // Caller resumed. Restore the entire prefix once, including
                        // quiet consonants, then stream normally until answer().
                        talk.drop_turn();
                        talk.failed = talk.hear(&pending.samples).err();
                        preview = None;
                    } else if pending.samples.len() + samples.len() <= PREVIEW_LIMIT {
                        pending.samples.extend_from_slice(&samples);
                    } else {
                        preview = None;
                    }
                }
                if talk.failed.is_none()
                    && let Err(e) = talk.hear(&samples)
                {
                    talk.failed = Some(e);
                }
            }
            Job::PrepareTranscript => {
                if let Some(pending) = &mut preview
                    && pending.transcript.is_none()
                    && talk.failed.is_none()
                    && talk.voiced >= QUIETEST_TURN
                {
                    match talk.transcribe() {
                        Ok(text) => pending.transcript = Some(text),
                        Err(_) => {
                            // An optional early pass must not lose the question.
                            talk.drop_turn();
                            talk.failed = talk.hear(&pending.samples).err();
                            preview = None;
                        }
                    }
                }
            }
            Job::DiscardTurn => {
                preview = new_preview();
                talk.drop_turn();
            }
            Job::Answer { spoken, stop } => {
                let transcript = preview.take().and_then(|p| p.transcript);
                preview = new_preview();
                let result = match talk.failed.take() {
                    Some(e) => Err(e),
                    None => talk.answer(&spoken, &stop, transcript),
                };
                if let Err(e) = result {
                    // The conversation may be half written; the next turn starts over.
                    talk.start_over();
                    let _ = spoken.send(Err(e));
                }
            }
            Job::Greet { text, spoken, stop } => {
                if let Err(e) = talk.greet(&text, &spoken, &stop) {
                    talk.start_over();
                    let _ = spoken.send(Err(e));
                }
            }
            Job::Language(language, recognizer) => {
                preview = new_preview();
                talk.change_language(language, recognizer);
            }
            Job::StartOver => {
                preview = new_preview();
                talk.start_over();
            }
        }
    }
}

fn failed(e: String) -> EngineError {
    EngineError::Decode(e)
}

impl Conversation {
    /// Hears, answers and speaks, unheard, and forgets it. The GPU prepares its work
    /// the first time each kind is run, which would otherwise slow the call's first
    /// answer (on a Mac, its first sound came 755 ms after the user stopped, against
    /// about 320 ms for later answers). Measure speech speed with a greeting in the
    /// call's language and discard the audio.
    fn warm_up(&mut self) -> f64 {
        let stop = AtomicBool::new(false);
        let _ = self.hear(&[0.0; HEARD_RATE as usize / 2]);
        let _ = self.transcribe();
        let opening = format!("{BEGIN}{USER}Hi{END}{ASSISTANT}");
        if !self.hosted && self.write(ffi::TALK, 0, &opening, true).is_ok() {
            let _ = self.llama.pick_text();
        }
        let sample = greeting(&self.language, None);
        let mut speed = self.measure_speech(&sample, &stop);
        // Retry missing audio once. A slow sample is still usable, and
        // repeating it under load delays the call for no benefit.
        if speed == 0.0 {
            speed = self.measure_speech(&sample, &stop);
        }
        self.start_over();
        speed
    }

    fn measure_speech(&mut self, text: &str, stop: &AtomicBool) -> f64 {
        let started = Instant::now();
        let mut samples = 0;
        let _ = self.speak(text, stop, &mut |piece| samples += piece.len());
        let took = started.elapsed().as_secs_f64();
        let made = samples as f64 / f64::from(SPOKEN_RATE);
        if took > 0.0 { made / took } else { 0.0 }
    }

    fn change_language(&mut self, language: String, recognizer: Option<Arc<dyn Recognizer>>) {
        self.instructions = instructions(&language);
        self.language = language;
        self.recognizer = recognizer;
        // A voice in another language takes another time for a character.
        self.spoken_per_char = None;
        if let Some(writer) = &self.writer {
            writer.change_language(&self.language);
        }
        if self.hosted {
            self.drop_turn();
        } else {
            // The instructions the conversation opened with name the old language.
            self.start_over();
        }
    }

    /// Forgets the turn being heard.
    fn drop_turn(&mut self) {
        self.llama.clear(ffi::HEARING);
        self.turn = None;
        self.recording.clear();
        self.voiced = 0;
        self.failed = None;
    }

    fn start_over(&mut self) {
        for seq in [ffi::TALK, ffi::SPEECH, ffi::DRAFT] {
            self.llama.clear(seq);
        }
        self.drop_turn();
        self.exchanges.clear();
        self.facts_last = false;
        self.n_past = 0;
        self.closing = "";
    }

    fn context_full(&self, more: i32) -> EngineError {
        EngineError::ContextFull {
            prompt_tokens: usize::try_from(self.n_past + more).unwrap_or(usize::MAX),
            n_ctx: u32::try_from(self.llama.n_ctx).unwrap_or(0),
        }
    }

    /// Writes `text` into sequence `seq` at `pos`; returns its length in tokens. The
    /// turn being heard counts from 0 beside the conversation, which counts from its
    /// start.
    fn write(&mut self, seq: i32, pos: i32, text: &str, logits: bool) -> Result<i32, EngineError> {
        let tokens = self.llama.tokenize(text).map_err(failed)?;
        let n = i32::try_from(tokens.len()).map_err(|e| failed(e.to_string()))?;
        let before = if seq == ffi::HEARING {
            self.n_past + pos
        } else {
            pos
        };
        if before + n + 64 >= self.llama.n_ctx {
            return Err(self.context_full(before + n - self.n_past));
        }
        self.llama
            .decode_tokens(seq, &tokens, pos, logits)
            .map_err(failed)?;
        Ok(n)
    }

    /// Hears the rows the turn's stream has ready.
    fn take_rows(&mut self) -> Result<(), EngineError> {
        let Some((stream, _)) = self.turn.as_mut() else {
            return Ok(());
        };
        let rows = stream.rows().map_err(failed)?;
        let n =
            i32::try_from(rows.len() / self.llama.n_embd_inp).map_err(|e| failed(e.to_string()))?;
        let Some((_, at)) = self.turn.as_mut() else {
            return Ok(());
        };
        let at = *at;
        if n == 0 {
            return Ok(());
        }
        if self.n_past + at + n + 64 >= self.llama.n_ctx {
            return Err(self.context_full(at + n));
        }
        self.llama
            .decode_rows(ffi::HEARING, &rows, at)
            .map_err(failed)?;
        if let Some((_, at)) = self.turn.as_mut() {
            *at += n;
        }
        Ok(())
    }

    /// Open the call model's own speech recognition sequence.
    fn open_turn(&mut self) -> Result<(), EngineError> {
        self.llama.clear(ffi::HEARING);
        let header = format!(
            "{BEGIN}<|im_start|>system\nPerform ASR in {}.{END}{USER}",
            heard_name(&self.language)
        );
        let n = self.write(ffi::HEARING, 0, &header, false)?;
        let stream = self.llama.open_stream().map_err(failed)?;
        self.turn = Some((stream, n));
        Ok(())
    }

    fn hear(&mut self, samples: &[f32]) -> Result<(), EngineError> {
        if self.turn.is_none() && self.recording.is_empty() {
            if self.n_past > 0 && self.n_past + ROOM >= self.llama.n_ctx {
                self.start_over();
            }
            self.voiced = 0;
        }
        self.voiced += voiced(samples);
        if self.turn.is_none() && self.recognizer.is_some() {
            if self.recording.len() + samples.len() <= LONGEST_RECORDING {
                self.recording.extend_from_slice(samples);
                return Ok(());
            }
            // Replay what was kept once and stream the rest to the call model, without
            // losing the last words.
            let prefix = std::mem::take(&mut self.recording);
            self.stream_audio(&prefix)?;
        }
        self.stream_audio(samples)
    }

    fn stream_audio(&mut self, samples: &[f32]) -> Result<(), EngineError> {
        if self.turn.is_none() {
            self.open_turn()?;
        }
        if let Some((stream, _)) = self.turn.as_mut() {
            stream.push(samples).map_err(failed)?;
        }
        self.take_rows()
    }

    /// What the user said in the turn just heard, as text; the turn's sequence is
    /// emptied.
    fn transcribe(&mut self) -> Result<(String, Option<String>), EngineError> {
        if !self.recording.is_empty() {
            let audio = std::mem::take(&mut self.recording);
            if let Some(recognizer) = &self.recognizer
                && let Ok(text) = recognizer.transcribe(&audio)
                && text.chars().any(char::is_alphanumeric)
            {
                return Ok((text, None));
            }
            // An empty result or a model error shouldn't swallow a question.
            self.stream_audio(&audio)?;
        }
        self.transcribe_stream()
    }

    fn transcribe_stream(&mut self) -> Result<(String, Option<String>), EngineError> {
        let Some((stream, _)) = self.turn.as_mut() else {
            return Ok((String::new(), None));
        };
        stream.end().map_err(failed)?;
        self.take_rows()?;
        let Some((_, mut at)) = self.turn.take() else {
            return Ok((String::new(), None));
        };
        at += self.write(ffi::HEARING, at, &format!("{END}{ASSISTANT}"), true)?;
        let mut candidates = Alternatives::default();
        let mut heard = Vec::new();
        for _ in 0..LONGEST_HEARD {
            let (token, other) = self.llama.pick_reading().map_err(failed)?;
            if self.llama.ends(token) {
                break;
            }
            let piece = self.llama.piece(token);
            if self.writer.is_some()
                && let Some((id, gap)) = other
            {
                candidates.consider(heard.len(), &piece, &self.llama.piece(id), gap);
            }
            heard.extend_from_slice(&piece);
            self.llama
                .decode_tokens(ffi::HEARING, &[token], at, true)
                .map_err(failed)?;
            at += 1;
        }
        self.llama.clear(ffi::HEARING);
        let other = std::str::from_utf8(&heard)
            .ok()
            .and_then(|raw| candidates.reading(raw))
            .map(|s| s.trim().to_owned());
        Ok((String::from_utf8_lossy(&heard).trim().to_owned(), other))
    }

    fn answer(
        &mut self,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &Arc<AtomicBool>,
        prepared: Option<Transcript>,
    ) -> Result<(), EngineError> {
        // Silence is no turn: the model's hearing makes up a word for it ("you").
        let (mut heard, other) = if self.voiced < QUIETEST_TURN {
            self.recording.clear();
            self.turn = None;
            self.llama.clear(ffi::HEARING);
            (String::new(), None)
        } else if let Some(transcript) = prepared {
            transcript
        } else {
            self.transcribe()?
        };
        self.voiced = 0;
        let mut clarify = false;
        if let (Some(writer), Some(alternate)) = (&self.writer, other)
            && !stop.load(Ordering::Acquire)
        {
            match writer.resolve(&self.exchanges, &heard, &alternate, stop) {
                Reading::Alternative => heard = alternate,
                Reading::Unclear => clarify = true,
                Reading::Original => {}
            }
        }
        let words = heard.chars().any(char::is_alphanumeric);
        let _ = spoken.send(Ok(Spoken::Heard(if words {
            heard.clone()
        } else {
            String::new()
        })));
        if !words || stop.load(Ordering::SeqCst) {
            // A caller can resume while recognition is still finishing. Keep
            // their first clause available to the writer, even if no reply began.
            if words {
                self.remember(heard, String::new());
            }
            let _ = spoken.send(Ok(Spoken::Done { stopped: words }));
            return Ok(());
        }

        if !self.hosted {
            let opening = if self.n_past == 0 {
                format!("{BEGIN}<|im_start|>system\n{}{END}", self.instructions)
            } else {
                self.closing.to_string()
            };
            let turn = format!("{opening}{USER}{heard}{END}{ASSISTANT}");
            self.n_past += self.write(ffi::TALK, self.n_past, &turn, true)?;
            self.closing = END;
            self.llama.copy(ffi::TALK, ffi::DRAFT);
        }
        let replied = self.reply(&heard, clarify, spoken, stop);
        self.llama.clear(ffi::DRAFT);
        let (said, stopped) = replied?;
        // The conversation goes on from what was said, whoever wrote it.
        if !self.hosted && !said.is_empty() {
            self.n_past += self.write(ffi::TALK, self.n_past, &said, false)?;
        }
        self.llama.clear(ffi::SPEECH);
        self.remember(heard, said);
        let _ = spoken.send(Ok(Spoken::Done { stopped }));
        Ok(())
    }

    fn remember(&mut self, heard: String, said: String) {
        // Hosted calls never fill a dialogue KV cache, so bound their short
        // recognition context independently of the host's persisted history.
        if self.hosted && self.exchanges.len() >= 32 {
            // Half at once: a writer reads its conversation again whenever its start
            // changes.
            self.exchanges.drain(..16);
        }
        self.exchanges.push((heard, said));
    }

    /// Says `text` to open the conversation, which it starts; a conversation already
    /// under way is left as it is, unsaid.
    fn greet(
        &mut self,
        text: &str,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &AtomicBool,
    ) -> Result<(), EngineError> {
        let mut said = SoFar::new("");
        let mut stopped = false;
        if self.closing.is_empty() && self.exchanges.is_empty() {
            if let Some(cut) = self.say_piece(text, &mut said, spoken, stop)? {
                stopped = cut;
            }
            if !said.text.is_empty() {
                if !self.hosted {
                    let opening = format!(
                        "{BEGIN}<|im_start|>system\n{}{END}{ASSISTANT}{}",
                        self.instructions, said.text
                    );
                    self.n_past += self.write(ffi::TALK, 0, &opening, false)?;
                }
                self.closing = END;
            }
            self.llama.clear(ffi::SPEECH);
        }
        let _ = spoken.send(Ok(Spoken::Done { stopped }));
        Ok(())
    }

    /// Answers the turn just written, whose conversation is copied to the draft's
    /// sequence: the model drafts its own answer there, and once its first
    /// [`DECIDE_ON`] pieces are written (all of it, when shorter) it is either said, each
    /// piece as the next is drafted, or, when it has lost its way, set aside for the
    /// writer's. Answers what was said and whether the caller stopped it.
    fn reply(
        &mut self,
        heard: &str,
        clarify: bool,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &Arc<AtomicBool>,
    ) -> Result<(String, bool), EngineError> {
        let mut draft = Draft {
            at: self.n_past,
            picked: None,
            tokens: 0,
            utf8: Utf8Stream::default(),
            sentences: Sentences::default(),
            text: String::new(),
            ended: false,
        };
        // Skip both the draft cost and its influence on a substantive answer.
        let facts_last = std::mem::take(&mut self.facts_last);
        let current = asks_current_facts(heard) || (facts_last && doubts_facts(heard));
        let asked_at_once = self
            .writer
            .as_ref()
            .is_some_and(|w| self.hosted || clarify || current || w.prefers(heard));
        if asked_at_once && let Some(writer) = self.writer.clone() {
            let need = if clarify {
                Need::Clarify
            } else if current {
                Need::CurrentFacts
            } else {
                Need::Answer
            };
            if let Some(written) = self.consult(&writer, heard, need, spoken, stop)? {
                self.facts_last = need == Need::CurrentFacts && !written.1;
                return Ok(written);
            }
        }
        if self.hosted {
            return Ok((String::new(), true));
        }
        let mut ready = Vec::new();
        while ready.len() < DECIDE_ON && !draft.ended {
            if stop.load(Ordering::Acquire) {
                return Ok((String::new(), true));
            }
            ready.extend(self.draft_more(&mut draft, stop)?);
        }
        let why = lost(heard, &draft.text, &self.exchanges);
        let need = if why == Some(Lost::Outdated) {
            Need::CurrentFacts
        } else {
            Need::Answer
        };
        // A writer that said nothing when asked at once is not asked again.
        if !asked_at_once
            && let Some(writer) = why.and(self.writer.clone())
            && let Some(written) = self.consult(&writer, heard, need, spoken, stop)?
        {
            self.facts_last = need == Need::CurrentFacts;
            return Ok(written);
        }
        // Said as drafted; when the writer was asked, it said nothing, and the model's
        // own answer is better than silence.
        let mut said = SoFar::new(heard);
        loop {
            for piece in std::mem::take(&mut ready) {
                if let Some(stopped) = self.say_piece(&piece, &mut said, spoken, stop)? {
                    return Ok((said.text, stopped));
                }
            }
            if draft.ended || stop.load(Ordering::Acquire) {
                return Ok((said.text, stop.load(Ordering::Acquire)));
            }
            ready = self.draft_more(&mut draft, stop)?;
        }
    }

    /// Drafts on until a piece of the answer is whole to say, or the draft ends, and
    /// answers the pieces: once it has ended, all that is left, then nothing. Each
    /// token goes into the draft only as the next is picked: saying a piece uses the
    /// context too, and the next token is picked from the draft's last decode.
    fn draft_more(
        &mut self,
        draft: &mut Draft,
        stop: &AtomicBool,
    ) -> Result<Vec<String>, EngineError> {
        while !draft.ended && !stop.load(Ordering::Acquire) {
            if let Some(token) = draft.picked.take() {
                if draft.at + ROOM / 4 >= self.llama.n_ctx {
                    draft.ended = true;
                    break;
                }
                self.llama
                    .decode_tokens(ffi::DRAFT, &[token], draft.at, true)
                    .map_err(failed)?;
                draft.at += 1;
            }
            let token = self.llama.pick_text().map_err(failed)?;
            if self.llama.ends(token) || draft.tokens == LONGEST_ANSWER {
                draft.ended = true;
                break;
            }
            draft.tokens += 1;
            draft.picked = Some(token);
            let text = draft.utf8.push(&self.llama.piece(token));
            draft.text.push_str(&text);
            let whole = draft.sentences.push(&text);
            if !whole.is_empty() {
                return Ok(whole);
            }
        }
        let rest = draft.utf8.finish();
        draft.text.push_str(&rest);
        let mut whole = draft.sentences.push(&rest);
        whole.extend(draft.sentences.finish());
        Ok(whole)
    }

    /// Run the writer on its own thread. Wait silently for a complete phrase, then
    /// speak while the writer continues. If it fails before providing an answer,
    /// return None so the call model can resume its draft.
    fn consult(
        &mut self,
        writer: &Arc<dyn Writer>,
        heard: &str,
        need: Need,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &Arc<AtomicBool>,
    ) -> Result<Option<(String, bool)>, EngineError> {
        let (pieces, written) = mpsc::channel::<Result<String, String>>();
        // Set while speech is made, when the writer waits for it.
        let making = Arc::new(AtomicBool::new(false));
        let job = (
            Arc::clone(writer),
            self.exchanges.clone(),
            heard.to_string(),
            Arc::clone(stop),
            Arc::clone(&making),
        );
        std::thread::Builder::new()
            .name("pr3-call-writer".to_string())
            .spawn(move || {
                let (writer, before, heard, stop, making) = job;
                let result = writer.write(&before, &heard, need, &stop, &mut |piece| {
                    // Held between its pieces, the writer's model does no work.
                    while making.load(Ordering::SeqCst) && !stop.load(Ordering::SeqCst) {
                        std::thread::sleep(WAIT_STEP);
                    }
                    !stop.load(Ordering::SeqCst) && pieces.send(Ok(piece.to_string())).is_ok()
                });
                if let Err(e) = result {
                    let _ = pieces.send(Err(e));
                }
            })
            .map_err(|e| EngineError::Backend(e.to_string()))?;

        let mut sentences = Sentences::default();
        let mut said = SoFar::new(heard);
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(Some((said.text, true)));
            }
            // Poll only for cancellation. A slow writer never triggers playback.
            let whole = match written.recv_timeout(Duration::from_millis(50)) {
                Ok(Ok(piece)) => sentences.push(&piece),
                Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
            };
            for sentence in whole {
                let _held = Holding::new(&making, self.writer_waits);
                // Returning drops the channel, so the writer stops at its next piece.
                if let Some(stopped) = self.say_piece(&sentence, &mut said, spoken, stop)? {
                    return Ok(Some((said.text, stopped)));
                }
            }
        }
        if let Some(last) = sentences.finish()
            && let Some(stopped) = self.say_piece(&last, &mut said, spoken, stop)?
        {
            return Ok(Some((said.text, stopped)));
        }
        Ok((!said.text.is_empty()).then_some((said.text, false)))
    }

    /// Says `piece` of an answer, its text first, after what was said `so_far`; answers
    /// whether the answer ends here, and if so whether the caller stopped it.
    fn say_piece(
        &mut self,
        piece: &str,
        so_far: &mut SoFar,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &AtomicBool,
    ) -> Result<Option<bool>, EngineError> {
        if so_far.ends_before(piece) {
            return Ok(Some(false));
        }
        let first = so_far.text.is_empty();
        if stop.load(Ordering::SeqCst) {
            return Ok(Some(true));
        }
        let text = if first {
            piece.to_string()
        } else {
            format!(" {piece}")
        };
        let _ = spoken.send(Ok(Spoken::Text(text.clone())));
        if !self.output_muted.load(Ordering::SeqCst) && !self.say(piece, spoken, stop)? {
            return Ok(Some(true));
        }
        so_far.named |= first && names_itself(piece);
        so_far.text.push_str(&text);
        Ok(None)
    }

    /// Says `sentence`, streaming its speech; false when stopped while saying it.
    fn say(
        &mut self,
        sentence: &str,
        spoken: &mpsc::Sender<Result<Spoken, EngineError>>,
        stop: &AtomicBool,
    ) -> Result<bool, EngineError> {
        self.speak(sentence, stop, &mut |audio| {
            let _ = spoken.send(Ok(Spoken::Audio(audio)));
        })
    }

    /// Speaks `sentence`, passing its speech to `out` as it is made; false when stopped
    /// while speaking it.
    fn speak(
        &mut self,
        sentence: &str,
        stop: &AtomicBool,
        out: &mut dyn FnMut(Vec<f32>),
    ) -> Result<bool, EngineError> {
        let text = speakable(sentence);
        if !text.chars().any(char::is_alphanumeric) {
            return Ok(true);
        }
        let chars = text.chars().count();
        // Speech is held until enough of it is made to play the sentence through
        // ([`ahead_enough`]): played as it was made, slower than real time, a phone's
        // speaker ran dry mid-word and clicked.
        let expected = chars as f64 * self.spoken_per_char.unwrap_or(SPOKEN_PER_CHAR);
        let speech_start = Instant::now();
        let mut first_packet = None;
        let mut held: Vec<Vec<f32>> = Vec::new();
        let mut flowing = false;
        let mut made = 0;
        let prompt = speech_prompt(&self.language, self.voice, &text);
        self.llama
            .start_speech(&prompt, self.seed.unwrap_or(u32::MAX))
            .map_err(failed)?;
        let mut hidden = self.llama.hidden().map_err(failed)?;
        // The speech of a runaway sentence is cut: at most about three times as long
        // as its text takes to say.
        let most = 25 + 2 * text.chars().count();
        let mut said = true;
        for frame in 0..most {
            if stop.load(Ordering::SeqCst) || self.output_muted.load(Ordering::SeqCst) {
                said = false;
            }
            let step = if said {
                Some(self.llama.step(&hidden).map_err(failed)?)
            } else {
                None
            };
            let done = step.as_ref().is_none_or(|s| s.stop) || frame + 1 == most;
            if let Some(next) = step.and_then(|s| s.hidden) {
                hidden = next;
            }
            if done {
                self.llama.flush().map_err(failed)?;
            }
            let audio = self.llama.speech().map_err(failed)?;
            if said && !audio.is_empty() {
                made += audio.len();
                if flowing {
                    out(audio);
                } else {
                    held.push(audio);
                    let seconds = made as f64 / f64::from(SPOKEN_RATE);
                    // Loading the prompt and making the first packet are one-off
                    // costs. Measure only the rate of subsequent PCM production.
                    let (started, first) =
                        *first_packet.get_or_insert_with(|| (Instant::now(), seconds));
                    if (seconds == first
                        && first_ready(
                            self.last_speech_rate,
                            seconds,
                            speech_start.elapsed().as_secs_f64(),
                        ))
                        || (seconds > first
                            && ahead_enough(
                                seconds,
                                seconds - first,
                                started.elapsed().as_secs_f64(),
                                expected,
                            ))
                    {
                        flowing = true;
                        held.drain(..).for_each(&mut *out);
                    }
                }
            }
            if done {
                break;
            }
        }
        self.last_speech_rate = if said && made > 0 {
            Some(made as f64 / f64::from(SPOKEN_RATE) / speech_start.elapsed().as_secs_f64())
        } else {
            None
        };
        if said {
            held.drain(..).for_each(&mut *out);
            let per_char = made as f64 / f64::from(SPOKEN_RATE) / chars as f64;
            if per_char > 0.0 {
                self.spoken_per_char = Some(
                    self.spoken_per_char
                        .map_or(per_char, |was| was * 0.7 + per_char * 0.3),
                );
            }
        }
        // Mute ends only this phrase's audio. Interrupting the call ends the reply.
        Ok(!stop.load(Ordering::SeqCst))
    }
}

/// Seconds of speech a character of text makes until measured: about what the model
/// made of English.
const SPOKEN_PER_CHAR: f64 = 0.07;
/// Speech held before a sentence starts playing, at least, in seconds.
const LEAST_AHEAD: f64 = 0.1;
/// How much longer than expected a sentence is taken to be, to spare.
const LONGER: f64 = 1.25;

/// Avoid waiting for a second packet only if both the preceding phrase
/// and this one (including startup) beat playback with a safety margin.
/// Recheck after every phrase so a busy or throttled phone still buffers.
fn first_ready(previous: Option<f64>, seconds: f64, took: f64) -> bool {
    seconds >= LEAST_AHEAD
        && previous.is_some_and(|rate| rate >= LONGER)
        && seconds >= took * LONGER
}

/// Whether `made` seconds buffered, with `produced` made in `took` seconds, are enough to
/// start playing it, when it is `expected` seconds long: at the pace so far, the rest is
/// made before what is ahead of it is played. Made at `pace` times real time, that is
/// once `made` is at least `(1 - pace)` of the whole; made faster than it plays, at
/// once.
fn ahead_enough(made: f64, produced: f64, took: f64, expected: f64) -> bool {
    if made < LEAST_AHEAD {
        return false;
    }
    if took <= 0.0 {
        return true;
    }
    let pace = produced / took;
    made >= expected * LONGER * (1.0 - pace)
}

/// How often a writer held while speech is made looks again.
const WAIT_STEP: Duration = Duration::from_millis(10);

/// Holds a [`Writer`] that waits while speech is made, until dropped.
struct Holding<'a>(Option<&'a AtomicBool>);

impl<'a> Holding<'a> {
    fn new(making: &'a AtomicBool, waits: bool) -> Self {
        if waits {
            making.store(true, Ordering::SeqCst);
            Self(Some(making))
        } else {
            Self(None)
        }
    }
}

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        if let Some(making) = self.0 {
            making.store(false, Ordering::SeqCst);
        }
    }
}

/// What an answer to `heard` has said so far, and whether PR3's name is the subject:
/// the user's words or the answer's first piece named it.
struct SoFar {
    text: String,
    named: bool,
}

impl SoFar {
    fn new(heard: &str) -> Self {
        Self {
            text: String::new(),
            named: names_itself(heard),
        }
    }

    /// Whether the answer ends before `piece`, unsaid: when it names PR3 and nothing
    /// before did. On replayed calls both models tacked an introduction onto answers
    /// that needed none ("I cannot join Orion. I am PR3, your private assistant made by
    /// Pooya Eimandar."); asked who they were, they said so first.
    fn ends_before(&self, piece: &str) -> bool {
        !self.text.is_empty() && !self.named && names_itself(piece)
    }
}

/// The model's own answer as it is drafted, on a copy of the conversation.
struct Draft {
    /// Where the next token goes on the copy.
    at: i32,
    /// The last token picked, not yet in the copy.
    picked: Option<llama_cpp_sys_2::llama_token>,
    tokens: usize,
    utf8: Utf8Stream,
    sentences: Sentences,
    /// All drafted so far.
    text: String,
    ended: bool,
}

/// Cuts an answer into what is said at once: whole sentences as they are written, and
/// a first clause on its own when it is long enough to say, so the first sound comes
/// sooner. A sentence ends at . ! ? … or the Arabic-script ؟ and ۔ once a space follows
/// (so "3.5" stays whole), or at a line break.
#[derive(Default)]
struct Sentences {
    pending: String,
    cut_any: bool,
}

/// A first clause this long, in words, is said on its own.
const FIRST_CLAUSE: usize = 5;
/// Bound how long both the writer and the speech model spend on the first audio.
const FIRST_PHRASE: usize = 10;
/// Past this many words a sentence is cut at the next space.
const LONGEST_SENTENCE: usize = 30;

impl Sentences {
    fn push(&mut self, text: &str) -> Vec<String> {
        self.pending.push_str(text);
        let mut out = Vec::new();
        while let Some(at) = self.cut() {
            let sentence: String = self.pending.drain(..at).collect();
            let sentence = sentence.trim().to_string();
            if !sentence.is_empty() {
                out.push(sentence);
                self.cut_any = true;
            }
        }
        out
    }

    /// Where the pending text's first piece to say ends, if it is whole.
    fn cut(&self) -> Option<usize> {
        let mut words = 0;
        let mut at = 0;
        for part in self.pending.split_inclusive(char::is_whitespace) {
            at += part.len();
            if part.ends_with('\n') {
                return Some(at);
            }
            let Some(word) = part.strip_suffix(char::is_whitespace) else {
                break; // The next token may complete this word or decimal.
            };
            if word.is_empty() {
                continue;
            }
            words += 1;
            let bare = word.trim_end_matches(['”', '’', '"', '\'', ')', ']', '»']);
            let ends = bare.ends_with(['!', '?', '…', '؟', '۔'])
                || (bare.ends_with('.') && !abbreviation(bare));
            let pause = bare.ends_with([',', ';', ':', '،', '؛']);
            if ends
                || (pause && !self.cut_any && words >= FIRST_CLAUSE)
                || (!self.cut_any && words >= FIRST_PHRASE && !abbreviation(bare))
                || words >= LONGEST_SENTENCE
            {
                return Some(at);
            }
        }
        None
    }

    /// What is left once the answer is written.
    fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.pending);
        let rest = rest.trim();
        (!rest.is_empty()).then(|| rest.to_string())
    }
}

/// Keep titles and initials with the words that follow them in a single breath.
fn abbreviation(word: &str) -> bool {
    let word = word.trim_start_matches(['“', '‘', '"', '\'', '(', '[', '«']);
    matches!(
        word.to_ascii_lowercase().as_str(),
        "dr." | "mr." | "ms." | "mrs." | "prof." | "e.g." | "i.e."
    ) || (word.len() == 2 && word.as_bytes()[0].is_ascii_uppercase())
}

/// `text` as it should sound: Markdown's markers and symbols the voice would read out
/// dropped, links read as their text.
fn speakable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        match after.find("](").and_then(|close| {
            let url = &after[close + 2..];
            url.find(')').map(|end| (&after[..close], &url[end + 1..]))
        }) {
            Some((label, tail)) => {
                out.push_str(&rest[..open]);
                out.push_str(label);
                rest = tail;
            }
            None => {
                out.push_str(&rest[..=open]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out: String = out
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '#' | '`' | '>' | '|' | '~'))
        .collect();
    let out = out.trim_start_matches(['-', '+', ' ']).to_string();
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spoken_language_has_one_tag_and_one_name() {
        assert_eq!(LANGUAGES.len(), 19);
        let mut tags: Vec<_> = LANGUAGES
            .iter()
            .map(|(tag, _)| tag.to_lowercase())
            .collect();
        tags.sort_unstable();
        tags.dedup();
        assert_eq!(tags.len(), LANGUAGES.len());
        assert!(
            !tags.contains(&"fa".to_string()),
            "LFM3-Omni does not speak Persian"
        );
    }

    #[test]
    fn the_instructions_and_speech_prompt_name_the_language_and_voice() {
        assert!(instructions("ar").contains("just said in Arabic,"));
        assert!(instructions("en-gb").contains("just said in British English,"));
        // A tag PR3 does not list is passed on as given.
        assert!(instructions("Catalan").contains("just said in Catalan,"));
        assert!(instructions("en").starts_with("Your name is PR3."));
        assert_eq!(
            speech_prompt("ar", Gender::Male, "مرحبا"),
            "<|startoftext|><|im_start|>system\nPerform TTS in Arabic using a male voice.\
             <|im_end|>\n<|im_start|>user\nمرحبا<|im_end|>\n<|im_start|>assistant\n\
             <think></think><|audio_start|>"
        );
    }

    #[test]
    fn a_draft_turning_down_a_question_for_want_of_current_facts_goes_to_the_writer() {
        let none: &[(String, String)] = &[];
        // Prediction alone does not make an engineering question a news search.
        assert!(!asks_current_facts(
            "How does a model predict the next frame?"
        ));
        assert!(asks_current_facts("What are today's headlines?"));
        // From a live call on a phone.
        for draft in [
            "I can't predict Bitcoin prices, but I can help with other tasks.",
            "I can\u{2019}t provide a price forecast, but I can help with other tasks.",
            "I don't have real-time data on stock prices.",
            "I'm not able to browse the internet.",
            "I cannot give financial advice.",
            "I can't check the weather.",
        ] {
            assert_eq!(
                lost("Bitcoin next week?", draft, none),
                Some(Lost::Outdated),
                "{draft}"
            );
        }
        // Asked after a price, the model answers from what it knew when it was trained.
        for heard in [
            "What will the Bitcoin price be next week?",
            "Can you forecast Bitcoin?",
            "How is the stock market doing?",
            "What's the dollar to euro exchange rate?",
            "What do you think Bitcoin will do next week?",
        ] {
            assert_eq!(
                lost(heard, "Bitcoin is about thirty thousand dollars.", none),
                Some(Lost::Outdated),
                "{heard}"
            );
        }
        assert_eq!(
            lost("Tell me a joke.", "Why did the chicken cross?", none),
            None
        );
        // Turning down something else is the model's own answer to say.
        for draft in [
            "I can't hear you clearly, could you say that again?",
            "I don't have a tail.",
            "The current is strong near the shore.",
        ] {
            assert_eq!(lost("Hm?", draft, none), None, "{draft}");
        }
    }

    #[test]
    fn a_doubt_about_the_facts_searches_for_what_they_answered() {
        let asked = "What will the Bitcoin price be next week?";
        assert!(doubts_facts("Your data is outdated."));
        assert_eq!(search_words(Some(asked), "Your data is outdated."), asked);
        assert_eq!(
            search_words(Some(asked), "Your Bitcoin price."),
            "Your Bitcoin price."
        );
        assert_eq!(search_words(Some(asked), "That's still wrong."), asked);
        for doubt in [
            "That's out of date.",
            "Are you sure?",
            "That's not right.",
            "What is it today?",
            "Can you check again?",
        ] {
            assert!(doubts_facts(doubt), "{doubt}");
        }
        for other in ["Thanks, that helps.", "Tell me a joke.", "Goodbye."] {
            assert!(!doubts_facts(other), "{other}");
        }
        // Too few words to name what they ask about follow the question before.
        assert_eq!(
            search_words(Some(asked), "And Ethereum?"),
            format!("{asked} And Ethereum?")
        );
        // A question of its own is searched as asked.
        let own = "What is the price of Ethereum today?";
        assert_eq!(search_words(Some(asked), own), own);
        assert_eq!(
            search_words(Some(asked), "Weather today?"),
            "Weather today?"
        );
        assert_eq!(search_words(None, "Bitcoin?"), "Bitcoin?");
    }

    #[test]
    fn the_first_packet_requires_both_recent_and_current_headroom() {
        assert!(!first_ready(None, 0.16, 0.05));
        assert!(!first_ready(Some(0.9), 0.16, 0.05));
        assert!(!first_ready(Some(2.0), 0.16, 0.16));
        assert!(!first_ready(Some(2.0), 0.04, 0.01));
        assert!(first_ready(Some(2.0), 0.16, 0.07));
    }

    #[test]
    fn speech_plays_once_the_rest_will_be_made_in_time() {
        // Made faster than real time, it plays once a little is ahead.
        assert!(!ahead_enough(0.05, 0.05, 0.01, 4.0));
        assert!(ahead_enough(0.12, 0.12, 0.06, 4.0));
        // Made at 0.8 times real time, a 4 s sentence waits for a quarter of it
        // (a fifth, with a quarter to spare).
        assert!(!ahead_enough(0.9, 0.9, 0.9 / 0.8, 4.0));
        assert!(ahead_enough(1.0, 1.0, 1.0 / 0.8, 4.0));
        // Made at half real time, it waits for most of it.
        assert!(!ahead_enough(2.4, 2.4, 4.8, 4.0));
        assert!(ahead_enough(2.5, 2.5, 5.0, 4.0));
    }

    #[test]
    fn openings_vary_by_call_with_or_without_a_confirmed_name() {
        for &(language, _) in LANGUAGES {
            for name in [None, Some("Ada")] {
                let lines: std::collections::HashSet<_> =
                    (0..3).map(|i| call_opening(language, name, i)).collect();
                assert_eq!(lines.len(), 3);
                for line in lines {
                    assert_eq!(line.contains("Ada"), name.is_some());
                    assert!(!line.contains("{}") && !line.contains("how can I help"));
                }
            }
        }
    }

    #[test]
    fn a_call_greets_the_user_by_name_in_its_language() {
        assert_eq!(
            greeting("en", Some("Pooya")),
            "Hello Pooya, how can I help you?"
        );
        assert_eq!(greeting("en-GB", None), "Hello, how can I help you?");
        assert_eq!(greeting("en", Some("  ")), "Hello, how can I help you?");
        assert_eq!(
            greeting("de", Some("Ada")),
            "Hallo Ada, wie kann ich dir helfen?"
        );
        assert_eq!(
            greeting("ja", Some("Ada")),
            "こんにちは、Adaさん。何かお手伝いできることはありますか？"
        );
        for (tag, _) in LANGUAGES {
            let named = greeting(tag, Some("Ada"));
            assert!(named.contains("Ada") && !named.contains("{}"), "{tag}");
            assert!(!greeting(tag, None).contains("{}"), "{tag}");
        }
    }

    #[test]
    fn comparing_openings_catches_the_repeated_stack_answer_before_playback() {
        let old = "To implement a neural network-based game engine in C++, you would typically use a stack of layers, each containing a neural network model. Each layer would process the input frame and produce the output frame. The stack would allow you to build up the neural network architecture, with each layer adding complexity and capability.";
        let before = [("What kind of stack?".into(), old.into())];
        let heard = "I mean, what kind of technical stack should I use?";
        let prefix = "For implementing a neural network-based game engine in C++, you would typically use a stack of layers, each containing a neural network model.";
        assert_eq!(lost(heard, prefix, &before), Some(Lost::Repeats));
        assert_eq!(
            lost(
                heard,
                "I would use C++ for the engine and PyTorch for training the model.",
                &before
            ),
            None
        );
    }

    #[test]
    fn a_draft_that_lost_its_way_goes_to_the_writer() {
        let none: &[(String, String)] = &[];
        // From two live calls: sounds and half sentences answered with who it is.
        assert_eq!(
            lost("Sss. Sss.", "I'm PR3, made by Pooya Eimandar.", none),
            Some(Lost::Names)
        );
        assert_eq!(
            lost("Shh.", "I'm LFM3-Omni-2.2B, built by Liquid AI.", none),
            Some(Lost::Names)
        );
        // The user's own words back.
        assert_eq!(
            lost("Look at this!", "Look at this!", none),
            Some(Lost::Echo)
        );
        assert_eq!(
            lost("Hoo yah.", "Hoo yah. How can I help?", none),
            Some(Lost::Echo)
        );
        assert_eq!(
            lost(
                "Motimendir welcome.",
                "I hear you say Motimendir welcome.",
                none
            ),
            Some(Lost::Echo)
        );
        // An answer it already gave, copied.
        let before = [(
            "Hoo yah.".to_string(),
            "I'm still not sure what you mean. Could you say it once more?".to_string(),
        )];
        assert_eq!(
            lost(
                "P W O Y A",
                "I'm still not sure what you're referring to. Could you say it once more?",
                &before
            ),
            Some(Lost::Repeats)
        );
        assert_eq!(lost("Hm.", " ... ", none), Some(Lost::Empty));
        // A fact from an earlier answer, said again, is no repeat.
        let told = [(
            "Who are you?".to_string(),
            "Call me PR3, your assistant on this call. The secret word is mango.".to_string(),
        )];
        assert_eq!(
            lost(
                "What is the secret word?",
                "The secret word is mango.",
                &told
            ),
            None
        );
        // Clear turns, answered well, are said as they are; a user called Pooya too.
        assert_eq!(
            lost(
                "What's the capital of France?",
                "The capital of France is Paris.",
                &before
            ),
            None
        );
        assert_eq!(
            lost(
                "My name is Pooya Eimandar.",
                "Nice to meet you, Pooya Eimandar!",
                &before
            ),
            None
        );
        assert_eq!(
            lost(
                "Okay.",
                "Great! Let me know if you need anything else.",
                &before
            ),
            None
        );
        // Letters without spaces count too.
        let said = [("你好".to_string(), "你好！有什么可以帮你的吗？".to_string())];
        assert_eq!(
            lost("再说一遍", "你好！有什么可以帮你的吗？", &said),
            Some(Lost::Repeats)
        );
    }

    #[test]
    fn an_introduction_tacked_on_ends_the_answer_before_it() {
        let mut so_far = SoFar::new("Join Orion.");
        // The first piece is said, whatever it names.
        assert!(!so_far.ends_before("I am PR3, made by Pooya Eimandar."));
        so_far.text = "I cannot join Orion.".into();
        assert!(so_far.ends_before("I am PR3, your private assistant."));
        assert!(!so_far.ends_before("What would you like to do instead?"));
        // Either part of a name may belong to the caller.
        assert!(!so_far.ends_before("Nice to meet you, Pooya."));
        assert!(!so_far.ends_before("Did I get your surname right, Eimandar?"));
        // An answer about itself goes on naming itself.
        so_far.named = true;
        assert!(!so_far.ends_before("Pooya Eimandar made PR3."));
        // So does one to a user who named it.
        let mut so_far = SoFar::new("You're not built by Liquid AI.");
        so_far.text = "That is not right.".into();
        assert!(!so_far.ends_before("I am PR3, built by Pooya Eimandar."));
    }

    fn cut(pieces: &[&str]) -> Vec<String> {
        let mut sentences = Sentences::default();
        let mut out: Vec<String> = pieces.iter().flat_map(|p| sentences.push(p)).collect();
        out.extend(sentences.finish());
        out
    }

    #[test]
    fn sentences_are_cut_as_they_are_written() {
        assert_eq!(
            cut(&["It costs 3", ".5 euros. Bring", " cash!", " Bye"]),
            ["It costs 3.5 euros.", "Bring cash!", "Bye"]
        );
        assert_eq!(
            cut(&["الرباط هي العاصمة. ", "هل تريد المزيد؟ ", "نعم"]),
            ["الرباط هي العاصمة.", "هل تريد المزيد؟", "نعم"]
        );
        assert_eq!(cut(&["One\nTwo"]), ["One", "Two"]);
    }

    #[test]
    fn titles_and_initials_stay_together_and_quoted_sentences_stream() {
        let mut speech = Sentences::default();
        assert!(speech.push("Dr. A. Riv").is_empty());
        assert!(speech.push("era said, “It's 3.").is_empty());
        assert_eq!(speech.push("5.” Next"), ["Dr. A. Rivera said, “It's 3.5.”"]);
        assert_eq!(speech.finish().as_deref(), Some("Next"));
        assert_eq!(
            cut(&["Try fruit, e.g. apples or pears. ", "Enjoy!"]),
            ["Try fruit, e.g. apples or pears.", "Enjoy!"]
        );
    }

    #[test]
    fn a_long_first_clause_is_said_on_its_own_and_only_the_first() {
        assert_eq!(
            cut(&["Well, yes. If you want to sleep faster, keep a routine, and rest."]),
            [
                "Well, yes.",
                "If you want to sleep faster, keep a routine, and rest."
            ]
        );
        assert_eq!(
            cut(&["The best way to fall asleep, I think, is a routine."]),
            ["The best way to fall asleep,", "I think, is a routine."]
        );
        let long = "word ".repeat(40);
        let pieces = cut(&[&long]);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].split_whitespace().count(), FIRST_PHRASE);
    }

    #[test]
    fn only_audio_loud_enough_for_speech_counts_as_heard() {
        assert_eq!(voiced(&[0.0; HEARD_RATE as usize]), 0);
        // A quiet room's hiss, at about -60 dBFS.
        let hiss: Vec<f32> = (0..1600)
            .map(|i| if i % 2 == 0 { 0.001 } else { -0.001 })
            .collect();
        assert_eq!(voiced(&hiss), 0);
        // A quiet word accepted by the microphone must reach recognition.
        let quiet: Vec<_> = hiss.iter().map(|s| s * 2.0).collect();
        assert_eq!(voiced(&quiet), 1600);
        // Speech at -20 dBFS for 60 ms between quiet: three frames.
        let mut said = vec![0.0; 320];
        said.extend((0..960).map(|i| 0.1 * (i as f32 * 0.2).sin().signum()));
        said.extend(vec![0.0; 320]);
        assert_eq!(voiced(&said), 960);
    }

    #[test]
    fn markdown_is_not_read_out() {
        assert_eq!(
            speakable("- **Rabat** is the [capital](https://x.y)."),
            "Rabat is the capital."
        );
        assert_eq!(speakable("`code` # heading"), "code heading");
    }
}
