//! Real-model check of calls: LFM3-Omni hears English questions said by the Mac's own
//! voice, fed as a microphone gives them, answers aloud in the voice asked for,
//! remembers the first in the second, stops when told to, and answers nothing to
//! silence. PR3 waits quietly for a slow writer and resumes its own draft if the
//! writer fails. Prints each turn's timing.
//! Opt-in because it needs the model and a Mac's `say`:
//! cargo test -p pr3-llamacpp --features voice --release --test voice -- --ignored --nocapture
//! PR3_VOICE_DIR names the folder with the two GGUFs (default model/lfm3-omni).

#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_macros)] // a test (clippy.toml)

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pr3_llamacpp::voice::{
    Gender, HEARD_RATE, Need, SPOKEN_RATE, Spoken, VoiceChat, VoiceConfig, Writer, call_opening,
};

const MODEL: &str = "LFM3-Omni-2B-Q4_K_M.gguf";
const PROJECTOR: &str = "mmproj-LFM3-Omni-2B-Q8_0.gguf";

fn folder() -> PathBuf {
    std::env::var_os("PR3_VOICE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/lfm3-omni"),
        PathBuf::from,
    )
}

#[test]
#[ignore = "requires the local call model"]
fn read_aloud_uses_the_call_voice_and_honors_stop() {
    let dir = folder();
    let stop = AtomicBool::new(false);
    let mut samples = Vec::new();
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(42);
    pr3_llamacpp::voice::read_aloud(
        &dir.join(MODEL),
        &dir.join(PROJECTOR),
        config.clone(),
        "The morning train leaves at nine. Bring your ticket.",
        &stop,
        &mut |audio| samples.extend(audio),
    )
    .unwrap();
    assert!(samples.len() > SPOKEN_RATE as usize);
    assert!(samples.iter().all(|sample| sample.is_finite()));
    assert!(samples.iter().any(|sample| sample.abs() > 0.01));
    let mut packets = 0;
    pr3_llamacpp::voice::read_aloud(
        &dir.join(MODEL),
        &dir.join(PROJECTOR),
        config,
        "The morning train leaves at nine. Bring your ticket.",
        &stop,
        &mut |_| {
            stop.store(true, Ordering::SeqCst);
            packets += 1;
        },
    )
    .unwrap();
    assert_eq!(packets, 1);
}

/// `text` said by the Mac's `voice`, as 16 kHz mono samples.
fn said(voice: &str, text: &str) -> Vec<f32> {
    // Tests run side by side, so each recording gets a file of its own.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "pr3-voice-{voice}-{}-{}.wav",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let status = Command::new("say")
        .args([
            "-v",
            voice,
            "--file-format=WAVE",
            "--data-format=LEI16@16000",
            "-o",
        ])
        .arg(&path)
        .arg(text)
        .status()
        .expect("say runs");
    assert!(status.success(), "say -v {voice}");
    let wav = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let mut at = 12;
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        if &wav[at..at + 4] == b"data" {
            return wav[at + 8..(at + 8 + size).min(wav.len())]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
                .collect();
        }
        at += 8 + size + size % 2;
    }
    panic!("no data chunk");
}

/// Median pitch of the voiced 40 ms windows, by autocorrelation.
fn pitch(samples: &[f32]) -> f64 {
    let rate = SPOKEN_RATE as usize;
    let win = rate / 25;
    let (lo, hi) = (rate / 400, rate / 70);
    let mut found = Vec::new();
    for frame in samples.chunks_exact(win) {
        let energy: f32 = frame.iter().map(|s| s * s).sum();
        if energy / (win as f32) < 1e-4 {
            continue;
        }
        let mut best = (0.0f32, 0usize);
        for lag in lo..hi {
            let r: f32 = frame[..win - lag]
                .iter()
                .zip(&frame[lag..])
                .map(|(a, b)| a * b)
                .sum();
            if r > best.0 {
                best = (r, lag);
            }
        }
        if best.1 > 0 && best.0 / energy > 0.5 {
            found.push(rate as f64 / best.1 as f64);
        }
    }
    found.sort_by(f64::total_cmp);
    found.get(found.len() / 2).copied().unwrap_or(0.0)
}

/// What one turn came to.
struct Turn {
    heard: String,
    text: String,
    speech: Vec<f32>,
    stopped: bool,
    first_sound: Option<Duration>,
    first_text: Option<Duration>,
}

/// Feeds `audio` 100 ms at a time at the pace it is spoken, then asks for the answer;
/// `stop_after` stops it once that much speech has come.
fn turn(chat: &VoiceChat, audio: &[f32], stop_after: Option<usize>) -> Turn {
    feed(chat, audio);
    finish_turn(chat, stop_after)
}

fn feed(chat: &VoiceChat, audio: &[f32]) {
    let started = Instant::now();
    for (i, piece) in audio.chunks(HEARD_RATE as usize / 10).enumerate() {
        chat.hear(piece.to_vec()).unwrap();
        let due = Duration::from_millis(100 * (i as u64 + 1));
        if let Some(wait) = due.checked_sub(started.elapsed()) {
            std::thread::sleep(wait);
        }
    }
}

fn finish_turn(chat: &VoiceChat, stop_after: Option<usize>) -> Turn {
    let asked = Instant::now();
    let answer = chat.answer().unwrap();
    let mut done = Turn {
        heard: String::new(),
        text: String::new(),
        speech: Vec::new(),
        stopped: false,
        first_sound: None,
        first_text: None,
    };
    loop {
        match answer
            .spoken
            .recv_timeout(Duration::from_secs(60))
            .unwrap()
            .unwrap()
        {
            Spoken::Heard(heard) => done.heard = heard,
            Spoken::Text(text) => {
                done.first_text.get_or_insert_with(|| asked.elapsed());
                done.text.push_str(&text);
            }
            Spoken::Audio(audio) => {
                assert!(
                    !done.text.trim().is_empty(),
                    "audio arrived before the answer"
                );
                done.first_sound.get_or_insert_with(|| asked.elapsed());
                done.speech.extend(audio);
                if stop_after.is_some_and(|most| done.speech.len() >= most) {
                    answer.stop();
                }
            }
            Spoken::Done { stopped } => {
                done.stopped = stopped;
                break;
            }
        }
    }
    let spoken = done.speech.len() as f64 / f64::from(SPOKEN_RATE);
    let took = asked.elapsed().as_secs_f64();
    println!(
        "heard: {}\nanswer: {}\nfirst sound {:.0} ms, {spoken:.1} s of speech in {took:.2} s, pitch {:.0} Hz",
        done.heard,
        done.text.trim(),
        done.first_sound
            .map_or(f64::NAN, |d| d.as_secs_f64() * 1000.0),
        pitch(&done.speech),
    );
    done
}

#[test]
#[ignore = "needs the local call model and macOS voices"]
fn preparing_a_transcript_hides_recognition_time_without_committing_a_pause() {
    // Hold the reply constant to isolate recognition and time to first PCM.
    struct Fixed(AtomicUsize);
    impl Writer for Fixed {
        fn owns_conversation(&self) -> bool {
            true
        }
        fn write(
            &self,
            _: &[(String, String)],
            _: &str,
            _: Need,
            _: &Arc<AtomicBool>,
            piece: &mut dyn FnMut(&str) -> bool,
        ) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::Relaxed);
            piece("Here is the answer.");
            Ok(())
        }
    }
    let dir = folder();
    let writer = Arc::new(Fixed(AtomicUsize::new(0)));
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(7);
    config.writer = Some(writer.clone());
    config.early_transcription = true;
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    for (i, voice) in ["Samantha", "Daniel", "Rishi", "Samantha"]
        .iter()
        .enumerate()
    {
        let audio = said(
            voice,
            "Which framework would you use to build a distributed database?",
        );
        let mut previous = None;
        for early in [i % 2 == 0, i % 2 != 0] {
            let calls = writer.0.load(Ordering::Relaxed);
            feed(&chat, &audio);
            std::thread::sleep(Duration::from_millis(300));
            if early {
                chat.prepare_transcript().unwrap();
            }
            std::thread::sleep(Duration::from_millis(500));
            assert_eq!(writer.0.load(Ordering::Relaxed), calls);
            let result = finish_turn(&chat, None);
            assert_eq!(writer.0.load(Ordering::Relaxed), calls + 1);
            assert!(result.heard.to_lowercase().contains("database"));
            println!(
                "preview={early} first_pcm_ms={}",
                result.first_sound.unwrap().as_millis()
            );
            if let Some(text) = previous {
                assert_eq!(result.heard, text);
            }
            previous = Some(result.heard);
        }
    }

    chat.mute_output(true);
    chat.hear(said("Samantha", "I am going to Paris.")).unwrap();
    chat.prepare_transcript().unwrap();
    chat.hear(vec![0.0; HEARD_RATE as usize / 2]).unwrap();
    chat.hear(said("Samantha", "And then to London.")).unwrap();
    let resumed = finish_turn(&chat, None).heard.to_lowercase();
    assert!(
        resumed.contains("paris") && resumed.contains("london"),
        "{resumed}"
    );
    chat.hear(said("Samantha", "I am going to Paris.")).unwrap();
    chat.prepare_transcript().unwrap();
    chat.discard_turn().unwrap();
    let next = heard_in(&chat, said("Samantha", "Where is London?")).to_lowercase();
    assert!(!next.contains("paris") && next.contains("london"), "{next}");
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn a_call_hears_answers_aloud_remembers_and_stops() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Male);
    config.seed = Some(7);
    let started = Instant::now();
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    println!("ready in {:.2} s", started.elapsed().as_secs_f64());

    // Heard as said, answered in words and in a male voice (about 100 to 150 Hz). The
    // voice is judged on a long answer: a two-second one has too few voiced moments,
    // spread over 83 to 289 Hz, for its median to say much.
    let first = turn(
        &chat,
        &said(
            "Samantha",
            "My name is Lena. What is a good way to fall asleep faster?",
        ),
        None,
    );
    assert!(
        first.heard.contains("Lena") && first.heard.contains("asleep"),
        "{}",
        first.heard
    );
    assert!(
        first.speech.len() > 4 * SPOKEN_RATE as usize,
        "under four seconds of speech"
    );
    let hz = pitch(&first.speech);
    assert!((80.0..150.0).contains(&hz), "a male voice, not {hz:.0} Hz");
    // Warmed up while it loaded: the first answer starts as soon as later ones do.
    assert!(first.first_sound.unwrap() < Duration::from_secs(1));

    // The conversation goes on.
    let second = turn(&chat, &said("Samantha", "What is my name?"), None);
    assert!(second.text.contains("Lena"), "{}", second.text);

    // Stopped after a second of speech, it stops.
    let long = said(
        "Samantha",
        "Tell me a long story about a lighthouse keeper.",
    );
    let stopped = turn(&chat, &long, Some(SPOKEN_RATE as usize));
    assert!(stopped.stopped);
    // Judged on its first two sentences, a long answer starts as soon as a short one.
    assert!(
        stopped.first_sound.unwrap() < Duration::from_secs(1),
        "{:?}",
        stopped.first_sound
    );
    assert!(
        stopped.speech.len() < SPOKEN_RATE as usize * 3,
        "it went on after the stop"
    );

    // Silence is no turn.
    let quiet = turn(&chat, &[0.0; HEARD_RATE as usize], None);
    assert!(quiet.heard.is_empty() && quiet.text.is_empty() && quiet.speech.is_empty());
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn a_call_greets_first_and_goes_on_from_its_greeting() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(7);
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    let hello = call_opening("en", Some("Lena"), 1);
    let started = Instant::now();
    let greeted = chat.greet(&hello).unwrap();
    let (mut text, mut speech, mut first_sound) = (String::new(), Vec::new(), None);
    loop {
        match greeted
            .spoken
            .recv_timeout(Duration::from_secs(60))
            .unwrap()
            .unwrap()
        {
            Spoken::Heard(heard) => panic!("a greeting hears nothing, not {heard}"),
            Spoken::Text(said) => text.push_str(&said),
            Spoken::Audio(audio) => {
                first_sound.get_or_insert_with(|| started.elapsed());
                speech.extend(audio);
            }
            Spoken::Done { stopped } => {
                assert!(!stopped);
                break;
            }
        }
    }
    println!(
        "greeting: {text}, first sound {:?}, {:.1} s of speech",
        first_sound,
        speech.len() as f64 / f64::from(SPOKEN_RATE)
    );
    assert_eq!(text, "Hi, Lena, what's on your mind?");
    assert!(
        speech.len() > SPOKEN_RATE as usize,
        "under a second of speech"
    );
    assert!(first_sound.unwrap() < Duration::from_secs(1));
    // The greeting is in the conversation: it knows whom it greeted.
    let asked = turn(&chat, &said("Samantha", "What is my name?"), None);
    assert!(asked.text.contains("Lena"), "{}", asked.text);
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn muted_replies_keep_the_conversation_and_unmute_restores_speech() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(7);
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    chat.mute_output(true);
    let first = turn(
        &chat,
        &said(
            "Samantha",
            "My name is Lena. What is the capital of France?",
        ),
        None,
    );
    assert!(first.text.contains("Paris"), "{}", first.text);
    assert!(!first.stopped && first.first_sound.is_none() && first.speech.is_empty());
    chat.mute_output(false);
    let second = turn(&chat, &said("Samantha", "What is my name?"), None);
    assert!(second.text.contains("Lena"), "{}", second.text);
    assert!(!second.stopped && !second.speech.is_empty());
}

/// What a writer was told: the exchanges before, and what the user just said.
type Told = (Vec<(String, String)>, String, Need);

const WRITER_DELAY: Duration = Duration::from_millis(900);

fn assert_waited_for_answer(turn: &Turn) {
    let text = turn.first_text.unwrap();
    let sound = turn.first_sound.unwrap();
    assert!(text >= WRITER_DELAY, "text arrived after {text:?}");
    assert!(sound >= text, "sound at {sound:?}, text at {text:?}");
}

/// A writer that takes its time, as a large chat model does, and records what it was
/// told.
struct Slow {
    told: Mutex<Vec<Told>>,
}

impl Writer for Slow {
    fn write(
        &self,
        before: &[(String, String)],
        heard: &str,
        need: Need,
        _stop: &Arc<AtomicBool>,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        self.told
            .lock()
            .unwrap()
            .push((before.to_vec(), heard.to_string(), need));
        std::thread::sleep(WRITER_DELAY);
        for part in [
            "Call me PR3, your assistant ",
            "on this call. ",
            "The secret word is mango.",
        ] {
            if !piece(part) {
                break;
            }
        }
        Ok(())
    }
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn a_slow_writer_gets_the_conversation_and_the_call_waits_quietly() {
    let dir = folder();
    let writer = Arc::new(Slow {
        told: Mutex::default(),
    });
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(7);
    config.writer = Some(writer.clone());
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();

    // A clear turn: the model's own answer is said.
    let first = turn(
        &chat,
        &said("Samantha", "What is the capital of France?"),
        None,
    );
    assert!(first.text.contains("Paris"), "{}", first.text);
    assert!(writer.told.lock().unwrap().is_empty(), "{}", first.text);

    // Asked who it is, its own answer names itself: the writer answers, told the call
    // so far. PR3 stays quiet until it can speak the answer.
    let second = turn(&chat, &said("Samantha", "Who are you?"), None);
    assert_eq!(
        second.text,
        "Call me PR3, your assistant on this call. The secret word is mango."
    );
    let told = writer.told.lock().unwrap().clone();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].0.len(), 1);
    assert!(
        told[0].0[0].0.contains("France") && told[0].1.contains("Who"),
        "{told:?}"
    );
    assert_eq!(told[0].2, Need::Answer);
    assert_waited_for_answer(&second);

    // The conversation goes on from what the writer said.
    let third = turn(&chat, &said("Samantha", "What is the secret word?"), None);
    assert!(
        third.text.to_lowercase().contains("mango"),
        "{}",
        third.text
    );
    assert_eq!(writer.told.lock().unwrap().len(), 1, "{}", third.text);

    // A current-facts request goes straight to the writer and waits quietly too.
    let fourth = turn(
        &chat,
        &said("Samantha", "What will the Bitcoin price be next week?"),
        None,
    );
    let told = writer.told.lock().unwrap().clone();
    assert_eq!(told.len(), 2, "{}", fourth.text);
    assert_eq!(told[1].2, Need::CurrentFacts);
    assert!(told[1].1.contains("Bitcoin"), "{told:?}");
    assert_waited_for_answer(&fourth);
}

/// An answer that waits for the caller to interrupt a lookup.
struct Waiting {
    started: AtomicBool,
    cancelled: AtomicBool,
}

impl Writer for Waiting {
    fn owns_conversation(&self) -> bool {
        true
    }

    fn write(
        &self,
        _: &[(String, String)],
        _: &str,
        _: Need,
        stop: &Arc<AtomicBool>,
        piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        if self.started.swap(true, Ordering::SeqCst) {
            piece("Use a GPU.");
            return Ok(());
        }
        let limit = Instant::now() + Duration::from_secs(10);
        while !stop.load(Ordering::Acquire) && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.cancelled
            .store(stop.load(Ordering::Acquire), Ordering::Release);
        piece("An obsolete answer.");
        Ok(())
    }
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn interrupting_a_direct_writer_cancels_it_and_discards_late_speech() {
    let dir = folder();
    let writer = Arc::new(Waiting {
        started: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
    });
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.writer = Some(writer.clone());
    config.writer_waits = true;
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    chat.hear(said("Samantha", "What is the capital of France?"))
        .unwrap();
    let reply = chat.answer().unwrap();
    let read = || {
        reply
            .spoken
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap()
    };
    assert!(matches!(read(), Spoken::Heard(_)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !writer.started.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(writer.started.load(Ordering::Acquire));
    reply.stop();
    assert_eq!(read(), Spoken::Done { stopped: true });
    let next = turn(
        &chat,
        &said("Samantha", "What should I use for rendering?"),
        None,
    );
    assert!(writer.cancelled.load(Ordering::Acquire));
    assert_eq!(next.text, "Use a GPU.");
    assert!(!next.speech.is_empty());
}

/// A writer that fails after a delay.
struct Failing {
    hosted: bool,
}

impl Writer for Failing {
    fn owns_conversation(&self) -> bool {
        self.hosted
    }

    fn write(
        &self,
        _: &[(String, String)],
        _: &str,
        _: Need,
        _: &Arc<AtomicBool>,
        _: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), String> {
        std::thread::sleep(WRITER_DELAY);
        Err("no chat model".to_string())
    }
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn when_the_writer_says_nothing_the_model_s_own_answer_is_said() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.seed = Some(7);
    config.writer = Some(Arc::new(Failing { hosted: false }));
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();

    // The model resumes its own draft when the writer fails.
    let first = turn(&chat, &said("Samantha", "Who are you?"), None);
    assert!(first.text.contains("PR3"), "{}", first.text);
    assert!(!first.text.contains("Liquid AI"), "{}", first.text);
    assert_waited_for_answer(&first);
    assert!(!first.stopped);

    // The conversation goes on from it.
    let second = turn(
        &chat,
        &said("Samantha", "What is the capital of France?"),
        None,
    );
    assert!(second.text.contains("Paris"), "{}", second.text);
}

#[test]
#[ignore = "needs the call model in model/lfm3-omni"]
fn a_hosted_call_never_speaks_a_second_unverified_answer() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Female);
    config.writer = Some(Arc::new(Failing { hosted: true }));
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    let failed = turn(
        &chat,
        &said("Samantha", "What is the capital of France?"),
        None,
    );
    assert!(!failed.heard.is_empty());
    assert!(failed.stopped);
    assert!(failed.text.is_empty() && failed.speech.is_empty());
}

#[test]
#[ignore = "needs the call model and macOS voices"]
fn calls_preserve_technical_terms() {
    let dir = folder();
    let mut config = VoiceConfig::new("en", Gender::Male);
    config.gpu = std::env::var("PR3_TEST_GPU_LAYERS").map_or(true, |v| v != "0");
    let writer = Arc::new(Slow {
        told: Mutex::default(),
    });
    config.writer = Some(writer.clone());
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    chat.mute_output(true);
    for voice in ["Samantha", "Daniel", "Rishi"] {
        for (sentence, terms) in [
            (
                "What stack shall I used for creating neural network game engine?",
                ["stack", "neural network", "game engine"],
            ),
            (
                "Which framework would you use to build a distributed database?",
                ["framework", "distributed", "database"],
            ),
        ] {
            let mut samples = vec![0.0; HEARD_RATE as usize / 4];
            samples.extend(said(voice, sentence));
            samples.extend(vec![0.0; HEARD_RATE as usize]);
            for p in samples.chunks(640) {
                chat.hear(p.to_vec()).unwrap();
            }
            let answer = chat.answer().unwrap();
            let event = answer
                .spoken
                .recv_timeout(Duration::from_secs(60))
                .unwrap()
                .unwrap();
            answer.stop();
            let Spoken::Heard(raw) = event else {
                panic!("expected transcript")
            };
            eprintln!("{voice}: {raw}");
            for term in terms {
                assert!(raw.to_lowercase().contains(term), "{voice}: {raw}");
            }
        }
    }

    // A caller resumes before the first recognition has finished. The writer
    // must still have the missing subject when their continuation arrives.
    chat.start_over().unwrap();
    chat.hear(said("Samantha", "I am going to Paris.")).unwrap();
    let partial = chat.answer().unwrap();
    partial.stop();
    let next = turn(&chat, &said("Samantha", "What is the weather today?"), None);
    assert!(!next.stopped);
    let told = writer.told.lock().unwrap();
    let (previous, latest, _) = told.last().unwrap();
    assert!(latest.to_lowercase().contains("weather"), "{latest}");
    assert_eq!(previous.len(), 1);
    assert!(previous[0].0.contains("Paris") && previous[0].1.is_empty());
    drop(told);
}

/// What `chat` hears in `audio`; its answer is stopped.
fn heard_in(chat: &VoiceChat, audio: Vec<f32>) -> String {
    for piece in audio.chunks(640) {
        chat.hear(piece.to_vec()).unwrap();
    }
    let answer = chat.answer().unwrap();
    let event = answer
        .spoken
        .recv_timeout(Duration::from_secs(60))
        .unwrap()
        .unwrap();
    answer.stop();
    while !matches!(
        answer.spoken.recv(),
        Ok(Ok(Spoken::Done { .. }) | Err(_)) | Err(_)
    ) {}
    let Spoken::Heard(text) = event else {
        panic!("expected transcript")
    };
    text
}

/// The speech pack's Arabic recognizer (script/fetch-model.sh speech ar), in place of the
/// call model's own hearing. PR3_ASR_DIR names its folder (default model/tinyasr).
struct ArabicEars(pr3_speech::Transcriber);

impl pr3_llamacpp::voice::Recognizer for ArabicEars {
    fn transcribe(&self, audio: &[f32]) -> Result<String, String> {
        self.0.transcribe(audio).map_err(|e| e.to_string())
    }
}

fn arabic_ears() -> Arc<dyn pr3_llamacpp::voice::Recognizer> {
    let ears = std::env::var_os("PR3_ASR_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../model/tinyasr"),
        PathBuf::from,
    );
    Arc::new(ArabicEars(
        pr3_speech::Transcriber::open(
            &ears.join("ar.tzf.gz"),
            &ears.join("silero_vad.onnx.gz"),
            "ar",
        )
        .unwrap(),
    ))
}

#[test]
#[ignore = "needs the call model, the Arabic recognizer and macOS voices"]
fn a_call_hears_with_the_recognizer_it_is_given() {
    let dir = folder();
    let mut config = VoiceConfig::new("ar", Gender::Female);
    config.recognizer = Some(arabic_ears());
    let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
    chat.mute_output(true);
    let asked = "أريد أن أحجز موعدا مع الطبيب يوم الثلاثاء.";
    let heard = heard_in(&chat, said("Majed", asked));
    eprintln!("{heard}");
    assert!(
        heard.contains("موعد") && heard.contains("الثلاثاء"),
        "{heard}"
    );
    assert!(heard_in(&chat, vec![0.0; HEARD_RATE as usize]).is_empty());
}

/// Hears the same in every turn.
struct Always(&'static str);

impl pr3_llamacpp::voice::Recognizer for Always {
    fn transcribe(&self, _audio: &[f32]) -> Result<String, String> {
        Ok(self.0.into())
    }
}

#[test]
#[ignore = "needs the call model and macOS voices"]
fn the_call_model_hears_what_the_recognizer_cannot() {
    let dir = folder();
    let asked = said("Samantha", "What is the capital of France?");
    // Longer than is kept for the recognizer: the call model hears it, to the last word.
    let mut long = vec![0.0; 61 * HEARD_RATE as usize];
    long.extend_from_slice(&asked);
    for (hears, audio, word) in [
        ("Which tool works?", &asked, "tool"),
        ("Which tool works?", &long, "France"),
        ("", &asked, "France"),
    ] {
        let mut config = VoiceConfig::new("en", Gender::Female);
        config.recognizer = Some(Arc::new(Always(hears)));
        let chat = VoiceChat::open(&dir.join(MODEL), &dir.join(PROJECTOR), config).unwrap();
        chat.mute_output(true);
        let heard = heard_in(&chat, audio.clone());
        assert!(heard.contains(word), "{hears:?}: {heard}");
    }
}

#[test]
#[ignore = "needs the call model, the Arabic recognizer and macOS voices"]
fn a_call_goes_on_in_another_language() {
    let dir = folder();
    let chat = VoiceChat::open(
        &dir.join(MODEL),
        &dir.join(PROJECTOR),
        VoiceConfig::new("en", Gender::Female),
    )
    .unwrap();
    chat.mute_output(true);
    let asked = "ما هي أفضل طريقة لتعلم السباحة؟";
    let arabic = |text: &str| text.chars().any(|c| ('\u{600}'..='\u{6ff}').contains(&c));
    let heard = heard_in(&chat, said("Majed", asked));
    assert!(!arabic(&heard), "an English call wrote {heard}");
    // Speech heard before the change does not run into the turn after it.
    chat.hear(said("Samantha", "Forget this sentence."))
        .unwrap();
    for ears in [None, Some(arabic_ears())] {
        chat.change_language("ar", ears).unwrap();
        let heard = heard_in(&chat, said("Majed", asked));
        eprintln!("{heard}");
        assert!(heard.contains("طريقة"), "{heard}");
    }
    let answer = turn(&chat, &said("Majed", asked), None);
    assert!(arabic(&answer.text), "{}", answer.text);
    chat.change_language("en", None).unwrap();
    let heard = heard_in(
        &chat,
        said("Samantha", "What is the best way to learn swimming?"),
    );
    assert!(heard.to_lowercase().contains("swimming"), "{heard}");
}
