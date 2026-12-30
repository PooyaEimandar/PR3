//! PR3's own recognizer, the speech pack: for the languages this device's engines do not
//! hear, such as Persian and Arabic on most phones and Macs. The microphone's raw audio
//! is cut at the user's pauses into stretches a speech model transcribes on the device
//! ([`Transcriber`](crate::Transcriber) in the app); nothing is sent anywhere, and no audio is kept once a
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
const READ: Duration = Duration::from_millis(20);

const RUN: u8 = 0;
const STOP: u8 = 1;
const CANCEL: u8 = 2;

// Serialize only microphone I/O. A slow preview must never keep recording
// after release, or prevent cancellation from closing the microphone.
#[derive(Default)]
struct Capture {
    command: AtomicU8,
    tail: Mutex<Option<Result<Vec<f32>, SpeechError>>>,
}

impl Capture {
    fn close(&self, mic: &dyn Microphone) {
        let mut tail = self.tail.lock().unwrap_or_else(PoisonError::into_inner);
        tail.get_or_insert_with(|| self.finish(mic));
    }

    fn finish(&self, mic: &dyn Microphone) -> Result<Vec<f32>, SpeechError> {
        let samples = if self.command.load(Ordering::SeqCst) == STOP {
            mic.read(Duration::ZERO)
        } else {
            Ok(Vec::new())
        };
        mic.stop();
        samples
    }

    // Either thread may reach the end first. Only the worker takes the
    // buffered samples, and the device is closed exactly once.
    fn read(&self, mic: &dyn Microphone) -> Result<(Vec<f32>, bool), SpeechError> {
        let mut tail = self.tail.lock().unwrap_or_else(PoisonError::into_inner);
        if self.command.load(Ordering::SeqCst) == RUN {
            return Ok((mic.read(READ)?, false));
        }
        let last = tail.get_or_insert_with(|| self.finish(mic));
        Ok((std::mem::replace(last, Ok(Vec::new()))?, true))
    }
}

struct Session {
    capture: Arc<Capture>,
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
    /// Hears the user in `locale` (a BCP 47 tag, for display: `transcribe` hears that
    /// language).
    pub fn new(locale: &str, microphone: Arc<dyn Microphone>, transcribe: Transcribe) -> Self {
        Self {
            locale: locale.to_string(),
            microphone,
            transcribe,
            session: Mutex::new(None),
        }
    }

    fn end(&self, how: u8) -> Option<Result<String, SpeechError>> {
        let mut current = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let session = current.take()?;
        session.capture.command.store(how, Ordering::SeqCst);
        session.capture.close(self.microphone.as_ref());
        drop(current);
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
        let capture = Arc::new(Capture::default());
        let (microphone, transcribe, flag) = (
            Arc::clone(&self.microphone),
            Arc::clone(&self.transcribe),
            Arc::clone(&capture),
        );
        let worker = std::thread::Builder::new()
            .name("pr3-speech-pack".to_string())
            .spawn(move || {
                let heard = listen(microphone.as_ref(), &transcribe, &on_heard, &flag);
                flag.close(microphone.as_ref());
                if let Err(e) = &heard
                    && flag.command.load(Ordering::SeqCst) == RUN
                {
                    on_heard(Heard::Failed(e));
                }
                heard
            });
        match worker {
            Ok(worker) => {
                *session = Some(Session { capture, worker });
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

/// Keep soft consonants after the last detected word. Only discard the rest
/// of a pause if it stays below even the quiet-room speech threshold.
pub(crate) const TAIL: usize = SAMPLE_RATE / 5;
const QUIET_ROOM: f32 = 0.001;

fn rms(frame: &[f32]) -> f32 {
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt()
}

pub(crate) fn silent(frame: &[f32]) -> bool {
    rms(frame) <= QUIET_ROOM
}

/// Raise low microphone levels only after speech has been detected. Keep
/// headroom for a change of distance. Never amplify the detection signal.
pub(crate) fn level_speech(samples: &mut [f32], ceiling: f32) -> f32 {
    let peak = samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let gain = (0.25 / peak.max(QUIET_ROOM)).clamp(1.0, ceiling);
    if gain > 1.0 {
        for sample in samples {
            *sample *= gain;
        }
    }
    gain
}

/// Limit quiet microphone gain to 24 dB.
pub(crate) const MAX_GAIN: f32 = 16.0;

/// Tells speech from quiet by loudness against the room's own noise, which it follows
/// down at once and up slowly.
pub(crate) struct Gate {
    floor: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Self { floor: 0.003 }
    }
}

impl Gate {
    /// Quieter than this is never speech: about -46 dBFS.
    const QUIETEST: f32 = 0.005;

    pub(crate) fn voiced(&mut self, frame: &[f32]) -> bool {
        self.call_voiced(frame, false)
    }

    /// Keep one room estimate across transitions. Away from the earpiece a
    /// call microphone can hear speech as quietly as -58 dBFS. During playback
    /// use the stricter threshold so residual echo cannot interrupt a reply.
    pub(crate) fn call_voiced(&mut self, frame: &[f32], playing: bool) -> bool {
        let quietest = if playing { Self::QUIETEST } else { QUIET_ROOM };
        if frame.is_empty() {
            return false;
        }
        let loudness = rms(frame);
        self.floor = if loudness < self.floor {
            loudness.max(1e-4)
        } else {
            // Doubles in about five seconds of steady sound.
            (self.floor * 1.003).min(loudness)
        };
        loudness > quietest && loudness > self.floor * 3.0
    }
}

/// One stretch of the session's audio, from just before someone spoke.
#[derive(Default)]
struct Stretch {
    audio: Vec<f32>,
    voiced_samples: usize,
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
            self.voiced_samples += frame.len();
            self.quiet = 0;
        } else {
            self.quiet += frame.len();
            if self.voiced_samples == 0 && self.audio.len() > LEAD {
                let extra = self.audio.len() - LEAD;
                self.audio.drain(..extra);
            }
        }
    }

    // The same 100 ms minimum as a call. Don't ask the recognizer to
    // invent words for an isolated tap, especially at quiet-room sensitivity.
    fn has_speech(&self) -> bool {
        self.voiced_samples >= SAMPLE_RATE / 10
    }

    fn recognition_len(&self) -> usize {
        let after = self.audio.len() - self.quiet.min(self.audio.len());
        let keep = (after + TAIL).min(self.audio.len());
        if self.audio[keep..].chunks(FRAME).all(silent) {
            keep
        } else {
            self.audio.len()
        }
    }

    fn finish(mut self, transcribe: &Transcribe, done: &mut String) -> Result<(), SpeechError> {
        if self.has_speech() {
            let len = self.recognition_len();
            let text = if self.transcribed >= len {
                self.partial
            } else {
                self.audio.truncate(len);
                level_speech(&mut self.audio, MAX_GAIN);
                transcribe(self.audio)?
            };
            *done = joined(done, text.trim());
        }
        Ok(())
    }

    fn ended(&self) -> bool {
        self.voiced_samples > 0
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
    capture: &Capture,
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
        let (chunk, last) = capture.read(microphone)?;
        pending.extend(chunk);
        let mut voiced_now = false;
        let whole = if last {
            pending.len()
        } else {
            pending.len() / FRAME * FRAME
        };
        for frame in pending[..whole].chunks(FRAME) {
            if capture.command.load(Ordering::SeqCst) == CANCEL {
                return Ok(String::new());
            }
            let voiced = gate.voiced(frame);
            voiced_now |= voiced;
            stretch.push(frame, voiced);
            if stretch.ended() {
                std::mem::take(&mut stretch).finish(transcribe, &mut done)?;
            }
        }
        pending.drain(..whole);
        if last {
            break;
        }
        if capture.command.load(Ordering::SeqCst) != RUN {
            continue;
        }
        if stretch.has_speech()
            && stretch.audio.len() >= stretch.transcribed + PARTIAL_EVERY
            && Instant::now() >= next_partial
        {
            let started = Instant::now();
            let mut preview = stretch.audio[..stretch.recognition_len()].to_vec();
            stretch.transcribed = preview.len();
            level_speech(&mut preview, MAX_GAIN);
            stretch.partial = transcribe(preview)?.trim().to_string();
            next_partial = Instant::now() + started.elapsed();
        }
        if capture.command.load(Ordering::SeqCst) != RUN {
            continue;
        }
        let so_far = joined(&done, &stretch.partial);
        if so_far != said || (voiced_now && last_said.elapsed() >= BEAT) {
            on_heard(Heard::Partial(&so_far));
            said = so_far;
            last_said = Instant::now();
        }
    }
    if capture.command.load(Ordering::SeqCst) == CANCEL {
        return Ok(String::new());
    }
    stretch.finish(transcribe, &mut done)?;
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
    fn releasing_during_a_preview_closes_capture_before_waiting_for_the_model() {
        use std::sync::mpsc;
        let mic = Played::new(vec![tone(1.0)], false);
        let (began, ready) = mpsc::channel();
        let (resume, waiting) = mpsc::channel();
        let waiting = Mutex::new(waiting);
        let transcribe: Transcribe = Arc::new(move |audio| {
            if audio.len() == SAMPLE_RATE {
                began.send(()).unwrap();
                waiting
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap();
            }
            Ok(audio.len().to_string())
        });
        let pack = PackRecognizer::new("en", mic.clone(), transcribe);
        let (on_heard, _) = recorder();
        pack.start(on_heard).unwrap();
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        mic.chunks.lock().unwrap().push_back(tone(0.2));
        std::thread::scope(|scope| {
            let stopped = scope.spawn(|| pack.stop());
            let deadline = Instant::now() + Duration::from_secs(1);
            while *mic.capturing.lock().unwrap() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            let released = !*mic.capturing.lock().unwrap();
            mic.chunks.lock().unwrap().push_back(tone(0.5));
            resume.send(()).unwrap();
            let text = stopped.join().unwrap().unwrap();
            assert!(
                released,
                "microphone still recording during final transcription"
            );
            assert_eq!(text, (SAMPLE_RATE * 12 / 10).to_string());
        });
    }

    #[test]
    fn release_observes_capture_errors_and_splits_a_large_backlog() {
        let calls = Arc::new(AtomicUsize::new(0));
        let transcribe = measuring(&calls);
        let run = |mic: Arc<Played>| {
            let capture = Capture::default();
            capture.command.store(STOP, Ordering::SeqCst);
            capture.close(mic.as_ref());
            listen(mic.as_ref(), &transcribe, &recorder().0, &capture)
        };
        assert!(matches!(
            run(Played::new(vec![], true)),
            Err(SpeechError::Platform(_))
        ));
        // A slow preview can leave more than one model window buffered.
        // A pause between utterances must split this just as it would live.
        let audio = [tone(12.0), quiet(1.0), tone(12.0)].concat();
        assert_eq!(run(Played::new(vec![audio], false)).unwrap(), "w120 w120");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn taps_do_not_create_words_and_a_completed_preview_is_not_run_twice() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut text = String::new();
        let mut tap = Stretch::default();
        tap.push(&tone(0.02), true);
        tap.finish(&measuring(&calls), &mut text).unwrap();
        assert!(text.is_empty());
        let mut preview = Stretch::default();
        preview.push(&tone(1.0), true);
        preview.partial = "already heard".into();
        preview.transcribed = preview.audio.len();
        preview.finish(&measuring(&calls), &mut text).unwrap();
        assert_eq!(text, "already heard");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_padded_preview_only_needs_repeating_if_there_is_more_signal() {
        let mut stretch = Stretch::default();
        stretch.push(&tone(0.8), true);
        stretch.push(&quiet(0.2), false);
        stretch.transcribed = stretch.audio.len();
        stretch.partial = "complete".into();
        stretch.push(&quiet(0.4), false);
        assert_eq!(stretch.recognition_len(), stretch.transcribed);
        let mut other = Stretch::default();
        other.push(&tone(0.8), true);
        other.push(&quiet(0.4), false);
        other.push(&tone(0.02), false);
        assert_eq!(other.recognition_len(), other.audio.len());
        let mut text = String::new();
        let transcribe: Transcribe = Arc::new(|_| panic!("duplicate inference"));
        stretch.finish(&transcribe, &mut text).unwrap();
        assert_eq!(text, "complete");
    }

    #[test]
    fn quiet_speech_gets_bounded_gain_that_falls_when_the_speaker_moves_closer() {
        let mut soft = [0.003, -0.004];
        let gain = level_speech(&mut soft, MAX_GAIN);
        assert!(soft[0] > 0.003 && soft[1] < -0.004 && gain <= MAX_GAIN);
        let mut loud = [0.8, -0.95];
        assert_eq!(level_speech(&mut loud, gain), 1.);
        assert_eq!(loud, [0.8, -0.95]);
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
        let mut usual = Gate::default();
        assert!(!usual.voiced(&room) && !usual.call_voiced(&room, false));
        assert!(usual.voiced(&soft));
        assert!(usual.call_voiced(&soft, false));
        assert!(!usual.call_voiced(&soft, true));
    }
}
