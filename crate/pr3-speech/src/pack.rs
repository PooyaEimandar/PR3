//! PR3's own recognizer, the speech pack: for the languages this device's engines do not
//! hear, such as Persian and Arabic on most phones and Macs. The microphone's raw audio
//! is cut at the user's pauses into stretches a speech model transcribes on the device
//! (Qwen3-ASR in the app); nothing is sent anywhere, and no audio is kept once a
//! session ends.
//!
//! A session reports what it has so far about once a second of speech, and repeats it
//! while the user keeps talking, so the caller's own pause detection follows the voice
//! rather than the model's speed.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::{Heard, OnHeard, Recognizer, SpeechError};

/// Audio is 16 kHz mono, as 32-bit floats from -1 to 1.
pub const SAMPLE_RATE: usize = 16_000;

/// The microphone, raw: what the speech pack listens to.
pub trait Microphone: Send + Sync {
    /// Starts capturing. The first time, the system asks for the microphone; this blocks
    /// until the user answers, so it is never called on the main thread.
    fn start(&self) -> Result<(), SpeechError>;

    /// What was captured since the last read, 16 kHz mono, waiting up to `timeout` for
    /// some: empty when none came. Fails when capture stopped on its own, as when the
    /// microphone was lost.
    fn read(&self, timeout: Duration) -> Result<Vec<f32>, SpeechError>;

    /// Stops capturing and drops what was not read.
    fn stop(&self);

    /// As [`Recognizer::begin_call`]: capture shares the call's audio path, which takes
    /// PR3's own voice out of what the microphone hears.
    fn begin_call(&self) -> bool {
        false
    }

    /// Some platforms only learn whether echo cancellation is active after
    /// opening the recorder and attaching to its audio session.
    fn start_call(&self) -> Result<bool, SpeechError> {
        let duplex = self.begin_call();
        self.start()?;
        Ok(duplex)
    }

    /// As [`Recognizer::end_call`].
    fn end_call(&self) {}
}

/// Turns a stretch of 16 kHz mono audio, at most [`LONGEST`] samples, into text.
pub type Transcribe = Arc<dyn Fn(Vec<f32>) -> Result<String, SpeechError> + Send + Sync>;

/// Audio is judged in frames of 20 ms.
const FRAME: usize = SAMPLE_RATE / 50;
/// A stretch ends after this much quiet once someone spoke in it.
const PAUSE: usize = SAMPLE_RATE * 7 / 10;
/// Past this a stretch ends at the next quiet frame, and at [`LONGEST`] regardless.
const LONG: usize = SAMPLE_RATE * 20;
/// The longest stretch the model takes at once.
pub const LONGEST: usize = SAMPLE_RATE * 24;
/// Audio kept from before speech begins, whose first sounds are quiet.
const LEAD: usize = SAMPLE_RATE * 3 / 10;
/// New speech heard before the stretch so far is transcribed again.
const PARTIAL_EVERY: usize = SAMPLE_RATE;
/// How often a session says it still hears the user.
const BEAT: Duration = Duration::from_millis(250);
/// The longest a read waits, so stopping is noticed soon.
const READ: Duration = Duration::from_millis(100);

const RUN: u8 = 0;
const STOP: u8 = 1;
const CANCEL: u8 = 2;

struct Session {
    control: Arc<AtomicU8>,
    worker: JoinHandle<Result<String, SpeechError>>,
}

/// A [`Recognizer`] over a [`Microphone`] and a speech model.
pub struct PackRecognizer {
    locale: String,
    microphone: Arc<dyn Microphone>,
    transcribe: Transcribe,
    session: Mutex<Option<Session>>,
}

impl PackRecognizer {
    /// Hears the user in `locale` (a BCP 47 tag, for display: the model tells languages
    /// apart itself).
    pub fn new(locale: &str, microphone: Arc<dyn Microphone>, transcribe: Transcribe) -> Self {
        Self {
            locale: locale.to_string(),
            microphone,
            transcribe,
            session: Mutex::new(None),
        }
    }

    fn end(&self, how: u8) -> Option<Result<String, SpeechError>> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        session.control.store(how, Ordering::SeqCst);
        Some(
            session.worker.join().unwrap_or_else(|_| {
                Err(SpeechError::Platform("the speech pack stopped".to_string()))
            }),
        )
    }
}

impl Recognizer for PackRecognizer {
    fn start(&self, on_heard: OnHeard) -> Result<(), SpeechError> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if session.as_ref().is_some_and(|s| !s.worker.is_finished()) {
            return Err(SpeechError::Busy);
        }
        self.microphone.start()?;
        let control = Arc::new(AtomicU8::new(RUN));
        let (microphone, transcribe, flag) = (
            Arc::clone(&self.microphone),
            Arc::clone(&self.transcribe),
            Arc::clone(&control),
        );
        let worker = std::thread::Builder::new()
            .name("pr3-speech-pack".to_string())
            .spawn(move || {
                let heard = listen(microphone.as_ref(), &transcribe, &on_heard, &flag);
                microphone.stop();
                if let Err(e) = &heard
                    && flag.load(Ordering::SeqCst) == RUN
                {
                    on_heard(Heard::Failed(e));
                }
                heard
            });
        match worker {
            Ok(worker) => {
                *session = Some(Session { control, worker });
                Ok(())
            }
            Err(e) => {
                self.microphone.stop();
                Err(SpeechError::Platform(e.to_string()))
            }
        }
    }

    fn stop(&self) -> Result<String, SpeechError> {
        self.end(STOP).unwrap_or(Err(SpeechError::NotListening))
    }

    fn cancel(&self) {
        let _ = self.end(CANCEL);
    }

    fn locale(&self) -> &str {
        &self.locale
    }

    fn begin_call(&self) -> bool {
        self.microphone.begin_call()
    }

    fn end_call(&self) {
        self.microphone.end_call();
    }
}

/// Tells speech from quiet by loudness against the room's own noise, which it follows
/// down at once and up slowly.
pub(crate) struct Gate {
    floor: f32,
    /// Quieter than this is never speech.
    quietest: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            floor: 0.003,
            quietest: Self::QUIETEST,
        }
    }
}

impl Gate {
    /// Quieter than this is never speech: about -46 dBFS.
    const QUIETEST: f32 = 0.005;

    /// A gate that takes speech down to about -60 dBFS, for a microphone that cannot
    /// hear PR3's own voice as it listens. A Galaxy S25 Ultra's microphone for voice
    /// calls heard a Mac's voice a metre away at -58 to -43 dBFS, and the room, its
    /// noise taken out, below -70.
    pub(crate) fn quiet_speech() -> Self {
        Self {
            quietest: 0.001,
            ..Self::default()
        }
    }

    pub(crate) fn voiced(&mut self, frame: &[f32]) -> bool {
        if frame.is_empty() {
            return false;
        }
        let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
        let loudness = power.sqrt();
        self.floor = if loudness < self.floor {
            loudness.max(1e-4)
        } else {
            // Doubles in about five seconds of steady sound.
            (self.floor * 1.003).min(loudness)
        };
        loudness > self.quietest && loudness > self.floor * 3.0
    }
}

/// One stretch of the session's audio, from just before someone spoke.
#[derive(Default)]
struct Stretch {
    audio: Vec<f32>,
    spoke: bool,
    /// Quiet since the last speech, in samples.
    quiet: usize,
    /// Its length when last transcribed, and what that said.
    transcribed: usize,
    partial: String,
}

impl Stretch {
    fn push(&mut self, frame: &[f32], voiced: bool) {
        self.audio.extend_from_slice(frame);
        if voiced {
            self.spoke = true;
            self.quiet = 0;
        } else {
            self.quiet += frame.len();
            if !self.spoke && self.audio.len() > LEAD {
                let extra = self.audio.len() - LEAD;
                self.audio.drain(..extra);
            }
        }
    }

    fn ended(&self) -> bool {
        self.spoke
            && (self.quiet >= PAUSE
                || (self.audio.len() >= LONG && self.quiet > 0)
                || self.audio.len() >= LONGEST)
    }
}

fn joined(done: &str, more: &str) -> String {
    match (done.is_empty(), more.is_empty()) {
        (true, _) => more.to_string(),
        (_, true) => done.to_string(),
        _ => format!("{done} {more}"),
    }
}

fn listen(
    microphone: &dyn Microphone,
    transcribe: &Transcribe,
    on_heard: &OnHeard,
    control: &AtomicU8,
) -> Result<String, SpeechError> {
    let mut gate = Gate::default();
    let mut done = String::new();
    let mut stretch = Stretch::default();
    let mut pending: Vec<f32> = Vec::new();
    let mut said = String::new();
    let mut last_said = Instant::now();
    // Partials wait as long as the last one took, so a slow device is not kept busy.
    let mut next_partial = Instant::now();
    loop {
        match control.load(Ordering::SeqCst) {
            CANCEL => return Ok(String::new()),
            STOP => break,
            _ => {}
        }
        pending.extend(microphone.read(READ)?);
        let mut voiced_now = false;
        let (frames, _) = pending.as_chunks::<FRAME>();
        let whole = frames.len() * FRAME;
        for frame in frames {
            let voiced = gate.voiced(frame);
            voiced_now |= voiced;
            stretch.push(frame, voiced);
            if stretch.ended() {
                let text = transcribe(std::mem::take(&mut stretch.audio))?;
                done = joined(&done, text.trim());
                stretch = Stretch::default();
            }
        }
        pending.drain(..whole);
        if stretch.spoke
            && stretch.audio.len() >= stretch.transcribed + PARTIAL_EVERY
            && Instant::now() >= next_partial
        {
            let started = Instant::now();
            stretch.partial = transcribe(stretch.audio.clone())?.trim().to_string();
            stretch.transcribed = stretch.audio.len();
            next_partial = Instant::now() + started.elapsed();
        }
        let so_far = joined(&done, &stretch.partial);
        if so_far != said || (voiced_now && last_said.elapsed() >= BEAT) {
            on_heard(Heard::Partial(&so_far));
            said = so_far;
            last_said = Instant::now();
        }
    }
    // Stopped: what the microphone still holds is the end of the last word, and the
    // stretch under way is transcribed whole.
    pending.extend(microphone.read(Duration::ZERO).unwrap_or_default());
    for frame in pending.chunks(FRAME) {
        let voiced = gate.voiced(frame);
        stretch.push(frame, voiced);
    }
    if stretch.spoke {
        let text = transcribe(stretch.audio)?;
        done = joined(&done, text.trim());
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    use super::*;

    /// Plays its chunks, then silence; or fails once they run out.
    struct Played {
        chunks: Mutex<VecDeque<Vec<f32>>>,
        fails_after: bool,
        capturing: Mutex<bool>,
    }

    impl Played {
        fn new(chunks: Vec<Vec<f32>>, fails_after: bool) -> Arc<Self> {
            Arc::new(Self {
                chunks: Mutex::new(chunks.into()),
                fails_after,
                capturing: Mutex::new(false),
            })
        }
    }

    impl Microphone for Played {
        fn start(&self) -> Result<(), SpeechError> {
            *self.capturing.lock().unwrap() = true;
            Ok(())
        }

        fn read(&self, _timeout: Duration) -> Result<Vec<f32>, SpeechError> {
            if let Some(chunk) = self.chunks.lock().unwrap().pop_front() {
                return Ok(chunk);
            }
            if self.fails_after {
                return Err(SpeechError::Platform("microphone lost".to_string()));
            }
            std::thread::sleep(Duration::from_millis(2));
            Ok(vec![0.0; FRAME])
        }

        fn stop(&self) {
            *self.capturing.lock().unwrap() = false;
        }
    }

    fn tone(seconds: f32) -> Vec<f32> {
        let n = (seconds * SAMPLE_RATE as f32) as usize;
        (0..n)
            .map(|i| 0.3 * (i as f32 * 200.0 * std::f32::consts::TAU / SAMPLE_RATE as f32).sin())
            .collect()
    }

    fn quiet(seconds: f32) -> Vec<f32> {
        vec![0.0; (seconds * SAMPLE_RATE as f32) as usize]
    }

    /// Says how long each stretch's speech was, in tenths of a second, and counts calls.
    fn measuring(calls: &Arc<AtomicUsize>) -> Transcribe {
        let calls = Arc::clone(calls);
        Arc::new(move |audio: Vec<f32>| {
            calls.fetch_add(1, Ordering::SeqCst);
            let loud = audio
                .as_chunks::<FRAME>()
                .0
                .iter()
                .filter(|frame| frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32 > 0.01)
                .count();
            Ok(format!("w{}", loud / 5))
        })
    }

    fn recorder() -> (OnHeard, Arc<Mutex<Vec<String>>>) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let on_heard: OnHeard = Box::new(move |event| {
            let line = match event {
                Heard::Partial(text) => format!("partial: {text}"),
                Heard::Failed(e) => format!("failed: {e}"),
            };
            sink.lock().unwrap().push(line);
        });
        (on_heard, heard)
    }

    fn wait_for(heard: &Arc<Mutex<Vec<String>>>, what: impl Fn(&[String]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !what(&heard.lock().unwrap()) {
            assert!(Instant::now() < deadline, "{:?}", heard.lock().unwrap());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn chunked(audio: &[f32]) -> Vec<Vec<f32>> {
        audio.chunks(1600).map(<[f32]>::to_vec).collect()
    }

    #[test]
    fn speech_is_cut_at_pauses_and_joined_at_the_end() {
        let mut audio = quiet(1.0);
        audio.extend(tone(1.5));
        audio.extend(quiet(1.0));
        audio.extend(tone(0.8));
        let calls = Arc::new(AtomicUsize::new(0));
        let pack = PackRecognizer::new(
            "fa-IR",
            Played::new(chunked(&audio), false),
            measuring(&calls),
        );
        let (on_heard, heard) = recorder();
        pack.start(on_heard).unwrap();
        // Each stretch ends at the pause after it and is reported.
        wait_for(&heard, |h| h.iter().any(|l| l == "partial: w15 w8"));
        assert_eq!(pack.stop().unwrap(), "w15 w8");
        let heard = heard.lock().unwrap();
        assert!(
            heard.iter().all(|l| l.starts_with("partial: ")),
            "{heard:?}"
        );
        // Heartbeats may precede the first words. The first preview, first
        // complete stretch and joined transcript must arrive in that order.
        let mut words = heard.iter().filter(|s| s.as_str() != "partial: ");
        assert_eq!(
            words.next().map(String::as_str),
            Some("partial: w7"),
            "{heard:?}"
        );
        assert!(words.any(|s| s == "partial: w15"), "{heard:?}");
        assert!(words.any(|s| s == "partial: w15 w8"), "{heard:?}");
        // Each stretch is transcribed whole. At least one and at most three
        // previews fit. The real-time backoff can skip later previews when
        // the simulated microphone delivers audio faster than transcription.
        let count = calls.load(Ordering::SeqCst);
        assert!(
            (3..=5).contains(&count),
            "{count} transcriptions, {heard:?}"
        );
    }

    #[test]
    fn quiet_is_never_transcribed() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mic = Played::new(chunked(&quiet(2.0)), false);
        let pack = PackRecognizer::new("ar", Arc::clone(&mic) as _, measuring(&calls));
        let (on_heard, heard) = recorder();
        pack.start(on_heard).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(pack.stop().unwrap(), "");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(heard.lock().unwrap().is_empty());
        assert!(
            !*mic.capturing.lock().unwrap(),
            "the microphone is released"
        );
    }

    #[test]
    fn a_lost_microphone_is_reported_at_once_and_at_stop() {
        let calls = Arc::new(AtomicUsize::new(0));
        let pack = PackRecognizer::new("ar", Played::new(Vec::new(), true), measuring(&calls));
        let (on_heard, heard) = recorder();
        pack.start(on_heard).unwrap();
        wait_for(&heard, |h| h.iter().any(|l| l.starts_with("failed: ")));
        assert!(matches!(pack.stop(), Err(SpeechError::Platform(_))));
        assert!(matches!(pack.stop(), Err(SpeechError::NotListening)));
    }

    #[test]
    fn one_session_at_a_time_and_cancel_keeps_nothing() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut audio = tone(1.2);
        audio.extend(quiet(0.2));
        let pack =
            PackRecognizer::new("fa", Played::new(chunked(&audio), false), measuring(&calls));
        let (on_heard, _) = recorder();
        pack.start(on_heard).unwrap();
        let (again, _) = recorder();
        assert!(matches!(pack.start(again), Err(SpeechError::Busy)));
        pack.cancel();
        assert!(matches!(pack.stop(), Err(SpeechError::NotListening)));
        let (fresh, _) = recorder();
        pack.start(fresh).unwrap();
        pack.cancel();
    }

    #[test]
    fn long_speech_is_cut_before_the_model_s_limit() {
        let mut stretch = Stretch::default();
        let loud = tone(0.02);
        while !stretch.ended() {
            stretch.push(&loud, true);
        }
        assert_eq!(stretch.audio.len(), LONGEST);
        let mut paused = Stretch::default();
        for _ in 0..(LONG / FRAME) {
            paused.push(&loud, true);
        }
        paused.push(&quiet(0.02), false);
        assert!(paused.ended());
    }

    #[test]
    fn the_gate_follows_the_room() {
        let mut gate = Gate::default();
        let hum: Vec<f32> = tone(0.02).iter().map(|s| s * 0.05).collect();
        // A steady hum is learned as the room's floor within a few seconds.
        let hummed = (0..400).filter(|_| gate.voiced(&hum)).count();
        assert!(hummed < 300, "{hummed}");
        assert!(!gate.voiced(&hum));
        assert!(gate.voiced(&tone(0.02)));
        assert!(!gate.voiced(&quiet(0.02)));
    }

    #[test]
    fn only_a_gate_for_quiet_speech_hears_a_voice_at_minus_fifty_dbfs() {
        // In a room whose noise was taken out, a voice at -50 dBFS (amplitude 0.0045).
        let room: Vec<f32> = tone(0.02).iter().map(|s| s * 0.0003).collect();
        let soft: Vec<f32> = tone(0.02).iter().map(|s| s * 0.015).collect();
        let (mut usual, mut quiet) = (Gate::default(), Gate::quiet_speech());
        assert!(!usual.voiced(&room) && !quiet.voiced(&room));
        assert!(!usual.voiced(&soft));
        assert!(quiet.voiced(&soft));
    }
}
