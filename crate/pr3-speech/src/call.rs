//! A call: PR3 hears the user, answers in its own voice, and listens again, until the
//! call ends; the user can talk over an answer to stop it. The model on the other end,
//! a [`Talker`], hears speech and answers with speech (LFM3-Omni in the app); this side
//! only moves audio and decides whose turn it is, so it is tested on its own.
//!
//! Turns are told apart by loudness, the way the speech pack cuts its stretches: a turn
//! starts once someone has spoken for a moment, and ends after a pause. Where the
//! platform cancels PR3's echo, talking over an answer stops it; elsewhere PR3 listens
//! while a reply is still silent and once playback finishes.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::pack::{Gate, MAX_GAIN, TAIL, level_speech, silent};
use crate::{Microphone, SAMPLE_RATE, SpeechError};

/// PR3's voice in a call: 24 kHz mono.
pub const SPOKEN_RATE: usize = 24_000;

/// Plays PR3's voice in a call.
pub trait Speaker: Send + Sync {
    /// Queues `samples`, 24 kHz mono, behind what is still to be played.
    fn play(&self, samples: &[f32]) -> Result<(), SpeechError>;
    /// Whether any of it is still playing or waits to be.
    fn playing(&self) -> bool;
    /// Stops at once, dropping what waits.
    fn stop(&self);
    /// Sends the call to the loudspeaker, or back to the earpiece; false where the
    /// device has no choice.
    fn loudspeaker(&self, _on: bool) -> bool {
        false
    }
}

/// A piece of an answer, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// What the user said, as the model heard it; empty when it heard no words.
    Heard(String),
    /// Text of the answer as it is written.
    Text(String),
    /// Speech, 24 kHz mono.
    Audio(Vec<f32>),
    /// The answer ended; `stopped` when it was stopped.
    Done { stopped: bool },
}

/// An answer under way.
pub trait Reply: Send {
    /// The next piece, waiting up to `timeout`; `None` when none came yet.
    fn next(&mut self, timeout: Duration) -> Result<Option<Said>, SpeechError>;
    /// Stops the answer; it still ends with [`Said::Done`].
    fn stop(&self);
}

/// The model on the other end of a call.
pub trait Talker: Send + Sync {
    /// Adds the user's speech, 16 kHz mono, to the turn they are taking.
    fn hear(&self, samples: Vec<f32>) -> Result<(), SpeechError>;
    /// An optional head start during a pause. Do not publish, answer or act on
    /// the transcript until `answer`. Further audio can still extend this turn.
    fn prepare_transcript(&self) -> Result<(), SpeechError> {
        Ok(())
    }
    /// Drop any audio or pending transcript for the unfinished turn.
    fn discard_turn(&self) -> Result<(), SpeechError> {
        Ok(())
    }
    /// Ends the user's turn and answers it.
    fn answer(&self) -> Result<Box<dyn Reply>, SpeechError>;
    /// A model may skip synthesizing speech while the caller reads the captions.
    /// The call also gates playback for models that always generate audio.
    fn mute_output(&self, _muted: bool) {}
    /// Says `text` as the call begins, before the user says anything, as an answer
    /// with no [`Said::Heard`]; `None` from a talker that does not greet.
    fn greet(&self, _text: &str) -> Result<Option<Box<dyn Reply>>, SpeechError> {
        Ok(None)
    }
}

/// What a call reports, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum CallEvent {
    /// Waiting for the user to talk.
    Listening,
    /// The user is talking.
    Hearing,
    /// The user stopped; PR3 is working out what they said and its answer.
    Thinking,
    /// The user's turn as PR3 heard it; empty when it heard no words, as in a noise.
    Heard(String),
    /// Text of PR3's answer, as it is written; pieces join with nothing in between.
    Text(String),
    /// PR3's voice started.
    Speaking,
    /// PR3's answer ended, `stopped` when the user talked over it.
    Answered { stopped: bool },
    /// The call failed and is over.
    Failed(String),
}

pub type OnCall = Box<dyn Fn(CallEvent) + Send + Sync>;

/// Audio is judged in frames of 20 ms.
const FRAME: usize = SAMPLE_RATE / 50;
/// The window, in frames, over which talking is judged: 300 ms.
const WINDOW: usize = 15;
/// Voiced frames in the window that start a turn: 160 ms of speech.
const START: usize = 8;
/// Voiced frames in the window that cut into an answer: 240 ms, more than a cough or
/// what is left of PR3's own voice after echo cancellation.
const CUT_IN: usize = 12;
/// While waiting silently the gate is more sensitive. Require 400 ms of speech
/// in half a second before cancelling work for another turn.
const WAIT_WINDOW: usize = 25;
const WAIT_CUT_IN: usize = 20;
/// Allow a breath between clauses before committing the question.
const PAUSE: usize = SAMPLE_RATE;
/// A caller interrupting playback may pause to check that it stopped before
/// finishing a correction. Give that turn extra time without delaying normal turns.
const AFTER_CUT_IN: usize = SAMPLE_RATE * 8 / 5;
/// And at this length regardless: the model takes 30 seconds at once.
const LONGEST_TURN: usize = SAMPLE_RATE * 30;
/// Audio kept from before a turn starts, whose first sounds are quiet.
const LEAD: usize = (WAIT_WINDOW + 5) * FRAME;
/// After PR3 speaks without echo cancellation, the microphone is ignored this long, so
/// the room's echo of its last words is not heard as the user.
const SETTLE: Duration = Duration::from_millis(300);
/// The longest a read waits, so pieces of an answer are played soon after they come.
const READ: Duration = Duration::from_millis(20);
/// Pieces of an answer passed on between two reads of the microphone.
const PIECES_A_PASS: usize = 64;

struct Control {
    ended: AtomicBool,
    /// Whether the turn or answer under way is to be dropped.
    interrupted: AtomicBool,
    muted: AtomicBool,
    output_muted: AtomicBool,
}

/// A call under way; it ends when dropped.
pub struct Call {
    control: Arc<Control>,
    speaker: Arc<dyn Speaker>,
    duplex: bool,
    worker: Option<JoinHandle<()>>,
}

impl Call {
    /// Opens the microphone for a call and starts it on its own thread; the first time,
    /// the system asks for the microphone, so this is never called on the main thread.
    pub fn start(
        microphone: Arc<dyn Microphone>,
        speaker: Arc<dyn Speaker>,
        talker: Arc<dyn Talker>,
        on_event: OnCall,
    ) -> Result<Self, SpeechError> {
        Self::open(microphone, speaker, talker, None, on_event)
    }

    /// Starts a call as [`Call::start`] does, where PR3 speaks first: it says
    /// `greeting`, then listens.
    pub fn start_greeting(
        microphone: Arc<dyn Microphone>,
        speaker: Arc<dyn Speaker>,
        talker: Arc<dyn Talker>,
        greeting: &str,
        on_event: OnCall,
    ) -> Result<Self, SpeechError> {
        Self::open(
            microphone,
            speaker,
            talker,
            Some(greeting.to_string()),
            on_event,
        )
    }

    fn open(
        microphone: Arc<dyn Microphone>,
        speaker: Arc<dyn Speaker>,
        talker: Arc<dyn Talker>,
        greeting: Option<String>,
        on_event: OnCall,
    ) -> Result<Self, SpeechError> {
        let duplex = microphone
            .start_call()
            .inspect_err(|_| microphone.end_call())?;
        let control = Arc::new(Control {
            ended: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            output_muted: AtomicBool::new(false),
        });
        let (flags, played) = (Arc::clone(&control), Arc::clone(&speaker));
        let mic = Arc::clone(&microphone);
        let worker = std::thread::Builder::new()
            .name("pr3-call".to_string())
            .spawn(move || {
                let mut turns = Turns::new(duplex, &*mic, &*played, &*talker, &on_event, &flags);
                if let Err(e) = turns.run(greeting.as_deref()) {
                    on_event(CallEvent::Failed(e.to_string()));
                }
                turns.hang_up();
                mic.stop();
                mic.end_call();
            });
        match worker {
            Ok(worker) => Ok(Self {
                control,
                speaker,
                duplex,
                worker: Some(worker),
            }),
            Err(e) => {
                microphone.stop();
                microphone.end_call();
                Err(SpeechError::Platform(e.to_string()))
            }
        }
    }

    /// Whether the user can talk over PR3: the platform cancels its echo.
    pub fn duplex(&self) -> bool {
        self.duplex
    }

    /// Whether the call is still under way: it ends on its own when it fails.
    pub fn live(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| !w.is_finished())
    }

    /// Mutes the microphone: PR3 hears nothing until it is unmuted, and keeps speaking.
    pub fn mute(&self, muted: bool) {
        self.control.muted.store(muted, Ordering::SeqCst);
    }

    /// Silence PR3 without muting the microphone or cancelling the answer.
    pub fn mute_output(&self, muted: bool) {
        self.control.output_muted.store(muted, Ordering::SeqCst);
    }

    /// Drops the answer or the user's turn under way, and listens again.
    pub fn interrupt(&self) {
        self.control.interrupted.store(true, Ordering::SeqCst);
    }

    /// See [`Speaker::loudspeaker`].
    pub fn loudspeaker(&self, on: bool) -> bool {
        self.speaker.loudspeaker(on)
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.control.ended.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

enum Phase {
    Listening,
    /// The user's turn: quiet since they last spoke, and its length, in samples.
    Turn {
        quiet: usize,
        length: usize,
        pause: usize,
        prepared: bool,
    },
    Answering {
        reply: Box<dyn Reply>,
        speaking: bool,
        // The first packet can arrive while the caller is already speaking.
        first: Option<(Instant, Vec<f32>)>,
        done: Option<bool>,
    },
}

struct Turns<'a> {
    duplex: bool,
    microphone: &'a dyn Microphone,
    speaker: &'a dyn Speaker,
    talker: &'a dyn Talker,
    on_event: &'a OnCall,
    control: &'a Control,
    gate: Gate,
    /// Whether each of the last frames was voiced.
    window: VecDeque<bool>,
    /// The audio just before now, while no turn is open.
    lead: VecDeque<f32>,
    /// The turn's audio not yet passed on.
    heard: Vec<f32>,
    /// Silence beyond the word ending, restored if the user resumes.
    trailing: Vec<f32>,
    gain: f32,
    phase: Phase,
    output_muted: bool,
    /// Until when the microphone is ignored.
    deaf_until: Instant,
}

impl<'a> Turns<'a> {
    fn new(
        duplex: bool,
        microphone: &'a dyn Microphone,
        speaker: &'a dyn Speaker,
        talker: &'a dyn Talker,
        on_event: &'a OnCall,
        control: &'a Control,
    ) -> Self {
        Self {
            duplex,
            microphone,
            speaker,
            talker,
            on_event,
            control,
            gate: Gate::default(),
            window: VecDeque::with_capacity(WINDOW),
            lead: VecDeque::with_capacity(LEAD),
            heard: Vec::new(),
            trailing: Vec::new(),
            gain: MAX_GAIN,
            phase: Phase::Listening,
            output_muted: false,
            deaf_until: Instant::now(),
        }
    }

    fn voiced_frames(&self) -> usize {
        self.window.iter().filter(|&&v| v).count()
    }

    fn run(&mut self, greeting: Option<&str>) -> Result<(), SpeechError> {
        (self.on_event)(CallEvent::Listening);
        if let Some(greeting) = greeting
            && let Some(reply) = self.talker.greet(greeting)?
        {
            self.phase = Phase::Answering {
                reply,
                speaking: false,
                first: None,
                done: None,
            };
        }
        let mut pending: Vec<f32> = Vec::new();
        while !self.control.ended.load(Ordering::SeqCst) {
            // A read can span the unmute event. Never accept an audio buffer
            // that started muted or carry its trailing partial frame forward.
            let muted = self.control.muted.load(Ordering::SeqCst);
            let read = self.microphone.read(READ)?;
            if self.control.interrupted.swap(false, Ordering::SeqCst) {
                pending.clear();
                self.interrupt()?;
                continue;
            }
            let deaf = muted
                || self.control.muted.load(Ordering::SeqCst)
                || Instant::now() < self.deaf_until
                || (!self.duplex && matches!(self.phase, Phase::Answering { speaking: true, .. }));
            pending.extend(read);
            if deaf {
                pending.fill(0.0);
            }
            let (frames, _) = pending.as_chunks::<FRAME>();
            for frame in frames {
                // What is not listened to does not teach the gate the room: learned
                // as its floor, the silence put in while PR3 spoke made the room's own
                // hiss sound like speech for half a minute after.
                // Echo is a risk only during playback. Between replies a phone
                // with an echo canceler should hear quiet speech as well.
                let playing = matches!(self.phase, Phase::Answering { speaking: true, .. });
                let voiced = !deaf && self.gate.call_voiced(frame, playing);
                self.listen(frame, voiced)?;
            }
            let whole = frames.len() * FRAME;
            pending.drain(..whole);
            self.send_audio()?;
            self.prepare_transcript()?;
            self.follow_answer()?;
        }
        Ok(())
    }

    /// The turn or answer under way is dropped, and the user is listened to afresh.
    fn interrupt(&mut self) -> Result<(), SpeechError> {
        match &mut self.phase {
            Phase::Listening => {}
            Phase::Turn { .. } => self.talker.discard_turn()?,
            Phase::Answering {
                reply,
                speaking,
                done,
                ..
            } => {
                self.speaker.stop();
                if done.is_none() {
                    reply.stop();
                }
                if *speaking && !self.duplex {
                    self.deaf_until = Instant::now() + SETTLE;
                }
                (self.on_event)(CallEvent::Answered { stopped: true });
            }
        }
        self.window.clear();
        self.lead.clear();
        self.heard.clear();
        self.trailing.clear();
        if !matches!(self.phase, Phase::Listening) {
            self.phase = Phase::Listening;
            (self.on_event)(CallEvent::Listening);
        }
        Ok(())
    }

    fn listen(&mut self, frame: &[f32], voiced: bool) -> Result<(), SpeechError> {
        let waiting = matches!(
            self.phase,
            Phase::Answering {
                speaking: false,
                first: None,
                ..
            }
        );
        let limit = if waiting { WAIT_WINDOW } else { WINDOW };
        while self.window.len() >= limit {
            self.window.pop_front();
        }
        self.window.push_back(voiced);
        match &mut self.phase {
            Phase::Listening => {
                self.keep_lead(frame);
                if self.voiced_frames() >= START {
                    self.open_turn(PAUSE);
                }
            }
            Phase::Turn {
                quiet,
                length,
                pause,
                ..
            } => {
                if !voiced && *quiet >= TAIL && silent(frame) {
                    self.trailing.extend_from_slice(frame);
                } else {
                    self.heard.append(&mut self.trailing);
                    self.heard.extend_from_slice(frame);
                }
                *length += frame.len();
                *quiet = if voiced { 0 } else { *quiet + frame.len() };
                if *quiet >= *pause || *length >= LONGEST_TURN {
                    self.trailing.clear();
                    self.send_audio()?;
                    let reply = self.talker.answer()?;
                    self.window.clear();
                    self.phase = Phase::Answering {
                        reply,
                        speaking: false,
                        first: None,
                        done: None,
                    };
                    (self.on_event)(CallEvent::Thinking);
                }
            }
            Phase::Answering { speaking, .. } => {
                // Even without echo cancellation a quiet search or muted answer
                // can be interrupted. Discard playback frames on those devices.
                let listening = self.duplex || !*speaking;
                self.keep_lead(frame);
                let threshold = if waiting { WAIT_CUT_IN } else { CUT_IN };
                if listening && voiced && self.voiced_frames() >= threshold {
                    self.cut_in();
                }
            }
        }
        Ok(())
    }

    fn send_audio(&mut self) -> Result<(), SpeechError> {
        if self.heard.is_empty() {
            return Ok(());
        }
        self.gain = level_speech(&mut self.heard, self.gain);
        self.talker.hear(std::mem::take(&mut self.heard))
    }

    /// Wait for a sustained quiet interval after the word ending. The model
    /// can use the rest of the pause without advancing the turn boundary.
    fn prepare_transcript(&mut self) -> Result<(), SpeechError> {
        if let Phase::Turn {
            quiet, prepared, ..
        } = &mut self.phase
            && !*prepared
            && *quiet >= PAUSE / 2
            && self.trailing.len() >= PAUSE / 2 - TAIL
        {
            self.talker.prepare_transcript()?;
            *prepared = true;
        }
        Ok(())
    }

    fn keep_lead(&mut self, frame: &[f32]) {
        self.lead.extend(frame);
        let extra = self.lead.len().saturating_sub(LEAD);
        self.lead.drain(..extra);
    }

    /// The user started talking: their turn opens with what came just before.
    fn open_turn(&mut self, pause: usize) {
        self.gain = MAX_GAIN;
        self.heard = self.lead.drain(..).collect();
        let length = self.heard.len();
        self.phase = Phase::Turn {
            quiet: 0,
            length,
            pause,
            prepared: false,
        };
        (self.on_event)(CallEvent::Hearing);
    }

    /// The user talked over PR3: the answer stops, and their turn opens.
    fn cut_in(&mut self) {
        let Phase::Answering { reply, done, .. } = &mut self.phase else {
            return;
        };
        // Flush the hardware queue even if generation has already finished.
        // The model serializes its jobs. Drop the old reply channel instead of
        // waiting for the writer or synthesizer while the caller is talking.
        self.speaker.stop();
        if done.is_none() {
            reply.stop();
        }
        (self.on_event)(CallEvent::Answered { stopped: true });
        self.open_turn(AFTER_CUT_IN);
    }

    /// Keep stop and play on the same worker. A platform audio queue can outlive
    /// the model's final packet, so also flush it while waiting for playback to end.
    fn update_output(&mut self) {
        let muted = self.control.output_muted.load(Ordering::SeqCst);
        if self.output_muted != muted {
            self.output_muted = muted;
            if muted {
                self.speaker.stop();
                if let Phase::Answering {
                    speaking, first, ..
                } = &mut self.phase
                {
                    *first = None;
                    if *speaking && !self.duplex {
                        self.deaf_until = Instant::now() + SETTLE;
                    }
                    *speaking = false;
                }
            }
            self.talker.mute_output(muted);
        }
    }

    /// Passes on what the answer has made so far, and listens again once it is over.
    fn follow_answer(&mut self) -> Result<(), SpeechError> {
        self.update_output();
        let Phase::Answering {
            reply,
            speaking,
            first,
            done,
        } = &mut self.phase
        else {
            return Ok(());
        };
        // A bounded number of pieces a pass, so the microphone is read in between.
        for _ in 0..PIECES_A_PASS {
            if done.is_some() {
                break;
            }
            let (piece, held_since) = match first.take() {
                Some((since, audio)) => (Some(Said::Audio(audio)), Some(since)),
                None => (reply.next(Duration::ZERO)?, None),
            };
            match piece {
                Some(Said::Heard(text)) => (self.on_event)(CallEvent::Heard(text)),
                Some(Said::Text(text)) => (self.on_event)(CallEvent::Text(text)),
                Some(Said::Audio(audio)) => {
                    if self.output_muted {
                        continue;
                    }
                    if self.control.output_muted.load(Ordering::SeqCst) {
                        self.update_output();
                        return Ok(());
                    }
                    // On a duplex Mac, let an interruption span the first
                    // packet. Wait at most one window even if capture stalls.
                    if cfg!(target_os = "macos")
                        && self.duplex
                        && !*speaking
                        && self
                            .window
                            .iter()
                            .rev()
                            .take(WINDOW - CUT_IN + 1)
                            .any(|&v| v)
                    {
                        let active = self
                            .window
                            .iter()
                            .rev()
                            .take(WINDOW)
                            .filter(|&&v| v)
                            .count();
                        if active >= CUT_IN {
                            self.cut_in();
                            return Ok(());
                        }
                        let since = held_since.unwrap_or_else(Instant::now);
                        if active >= START && since.elapsed() < READ * WINDOW as u32 {
                            *first = Some((since, audio));
                            return Ok(());
                        }
                    }
                    self.speaker.play(&audio)?;
                    if !*speaking {
                        // Quiet-room detections must not become an instant barge-in.
                        self.window.clear();
                        *speaking = true;
                        (self.on_event)(CallEvent::Speaking);
                    }
                }
                Some(Said::Done { stopped }) => *done = Some(stopped),
                None => break,
            }
        }
        if let Some(stopped) = *done
            && !self.speaker.playing()
        {
            let spoke = *speaking;
            (self.on_event)(CallEvent::Answered { stopped });
            self.phase = Phase::Listening;
            if spoke && !self.duplex {
                self.window.clear();
                self.lead.clear();
                self.deaf_until = Instant::now() + SETTLE;
            }
            (self.on_event)(CallEvent::Listening);
        }
        Ok(())
    }

    /// The call ends: an answer under way stops, and so does PR3's voice.
    fn hang_up(&mut self) {
        if let Phase::Answering { reply, done, .. } = &mut self.phase
            && done.is_none()
        {
            reply.stop();
        }
        self.speaker.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Plays a script of loud and quiet stretches, then quiet, 40 ms a read.
    struct Played {
        script: Mutex<VecDeque<Vec<f32>>>,
        call_echo: bool,
        reads: Mutex<usize>,
    }

    fn speech(ms: usize) -> Vec<f32> {
        (0..SAMPLE_RATE * ms / 1000)
            .map(|i| 0.3 * (i as f32 * 0.07).sin())
            .collect()
    }

    fn quiet(ms: usize) -> Vec<f32> {
        vec![0.0; SAMPLE_RATE * ms / 1000]
    }

    impl Played {
        fn new(stretches: Vec<Vec<f32>>, call_echo: bool) -> Arc<Self> {
            let mut script = VecDeque::new();
            for stretch in stretches {
                for chunk in stretch.chunks(SAMPLE_RATE / 50 * 2) {
                    script.push_back(chunk.to_vec());
                }
            }
            Arc::new(Self {
                script: Mutex::new(script),
                call_echo,
                reads: Mutex::new(0),
            })
        }
    }

    impl Microphone for Played {
        fn start(&self) -> Result<(), SpeechError> {
            Ok(())
        }
        fn read(&self, _timeout: Duration) -> Result<Vec<f32>, SpeechError> {
            *self.reads.lock().unwrap() += 1;
            std::thread::sleep(Duration::from_millis(2));
            Ok(self
                .script
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| quiet(40)))
        }
        fn stop(&self) {}
        fn begin_call(&self) -> bool {
            self.call_echo
        }
    }

    #[derive(Default)]
    struct Heard {
        played: Mutex<Vec<f32>>,
        playing_until: Mutex<Option<Instant>>,
        stops: Mutex<usize>,
    }

    impl Speaker for Heard {
        fn play(&self, samples: &[f32]) -> Result<(), SpeechError> {
            self.played.lock().unwrap().extend_from_slice(samples);
            // Plays for 200 ms from the first piece.
            self.playing_until
                .lock()
                .unwrap()
                .get_or_insert(Instant::now() + Duration::from_millis(200));
            Ok(())
        }
        fn playing(&self) -> bool {
            self.playing_until
                .lock()
                .unwrap()
                .is_some_and(|until| Instant::now() < until)
        }
        fn stop(&self) {
            *self.stops.lock().unwrap() += 1;
            *self.playing_until.lock().unwrap() = None;
        }
    }

    /// Hears everything; answers each turn with the script, or forever (until stopped)
    /// when `endless`.
    struct Model {
        heard: Mutex<Vec<usize>>,
        turn: Mutex<usize>,
        prepared: Mutex<Vec<usize>>,
        answers: Mutex<usize>,
        endless: bool,
        stopped: Arc<AtomicBool>,
    }

    impl Model {
        fn new(endless: bool) -> Arc<Self> {
            Arc::new(Self {
                heard: Mutex::new(Vec::new()),
                turn: Mutex::new(0),
                prepared: Mutex::default(),
                answers: Mutex::new(0),
                endless,
                stopped: Arc::new(AtomicBool::new(false)),
            })
        }
    }

    struct Scripted {
        pieces: VecDeque<Said>,
        endless: bool,
        stopped: Arc<AtomicBool>,
    }

    impl Reply for Scripted {
        fn next(&mut self, _timeout: Duration) -> Result<Option<Said>, SpeechError> {
            if self.stopped.load(Ordering::SeqCst) {
                self.pieces.clear();
                return Ok(Some(Said::Done { stopped: true }));
            }
            if let Some(piece) = self.pieces.pop_front() {
                return Ok(Some(piece));
            }
            Ok(if self.endless {
                Some(Said::Audio(vec![0.1; 240]))
            } else {
                None
            })
        }
        fn stop(&self) {
            self.stopped.store(true, Ordering::SeqCst);
        }
    }

    impl Talker for Model {
        fn hear(&self, samples: Vec<f32>) -> Result<(), SpeechError> {
            let mut turn = self.turn.lock().unwrap();
            *turn += samples.len();
            Ok(())
        }
        fn prepare_transcript(&self) -> Result<(), SpeechError> {
            self.prepared
                .lock()
                .unwrap()
                .push(*self.turn.lock().unwrap());
            Ok(())
        }
        fn discard_turn(&self) -> Result<(), SpeechError> {
            *self.turn.lock().unwrap() = 0;
            Ok(())
        }
        fn answer(&self) -> Result<Box<dyn Reply>, SpeechError> {
            let length = std::mem::take(&mut *self.turn.lock().unwrap());
            self.heard.lock().unwrap().push(length);
            *self.answers.lock().unwrap() += 1;
            self.stopped.store(false, Ordering::SeqCst);
            let mut pieces = VecDeque::from([
                Said::Heard("hello".to_string()),
                Said::Text("Hi".to_string()),
                Said::Audio(vec![0.1; 2400]),
            ]);
            if !self.endless {
                pieces.push_back(Said::Done { stopped: false });
            }
            Ok(Box::new(Scripted {
                pieces,
                endless: self.endless,
                stopped: Arc::clone(&self.stopped),
            }))
        }
    }

    /// Greets as it answers, with no words heard.
    impl Model {
        fn greeting(text: &str) -> Box<dyn Reply> {
            Box::new(Scripted {
                pieces: VecDeque::from([
                    Said::Text(text.to_string()),
                    Said::Audio(vec![0.1; 2400]),
                    Said::Done { stopped: false },
                ]),
                endless: false,
                stopped: Arc::new(AtomicBool::new(false)),
            })
        }
    }

    struct Greeter(Arc<Model>);

    impl Talker for Greeter {
        fn hear(&self, samples: Vec<f32>) -> Result<(), SpeechError> {
            self.0.hear(samples)
        }
        fn answer(&self) -> Result<Box<dyn Reply>, SpeechError> {
            self.0.answer()
        }
        fn greet(&self, text: &str) -> Result<Option<Box<dyn Reply>>, SpeechError> {
            Ok(Some(Model::greeting(text)))
        }
    }

    fn events() -> (Arc<Mutex<Vec<CallEvent>>>, OnCall) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        (seen, Box::new(move |e| log.lock().unwrap().push(e)))
    }

    fn wait_for(seen: &Mutex<Vec<CallEvent>>, what: impl Fn(&[CallEvent]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !what(&seen.lock().unwrap()) {
            assert!(Instant::now() < deadline, "{:?}", seen.lock().unwrap());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn answered(events: &[CallEvent]) -> usize {
        events
            .iter()
            .filter(|e| matches!(e, CallEvent::Answered { .. }))
            .count()
    }

    #[test]
    fn a_turn_is_heard_with_its_start_answered_and_played_then_listening_again() {
        let mic = Played::new(vec![quiet(400), speech(1000), quiet(1000)], true);
        let speaker = Arc::new(Heard::default());
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(mic, speaker.clone(), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| {
            answered(e) == 1 && e.last() == Some(&CallEvent::Listening)
        });
        drop(call);
        let events = seen.lock().unwrap().clone();
        assert_eq!(
            events,
            [
                CallEvent::Listening,
                CallEvent::Hearing,
                CallEvent::Thinking,
                CallEvent::Heard("hello".to_string()),
                CallEvent::Text("Hi".to_string()),
                CallEvent::Speaking,
                CallEvent::Answered { stopped: false },
                CallEvent::Listening,
            ]
        );
        // Keep the lead and the whole word ending, not the entire decision pause.
        let heard = model.heard.lock().unwrap()[0];
        assert_eq!(*model.prepared.lock().unwrap(), [heard]);
        assert!(heard >= SAMPLE_RATE + TAIL, "{heard}");
        assert!(heard <= SAMPLE_RATE + TAIL + LEAD, "{heard}");
        assert_eq!(speaker.played.lock().unwrap().len(), 2400);
    }

    #[test]
    fn between_answers_a_voice_far_from_the_phone_is_heard() {
        // About -53 dBFS, as a voice a metre from a phone's voice-call microphone.
        let far: Vec<f32> = speech(1000).iter().map(|s| s * 0.01).collect();
        let mic = Played::new(vec![quiet(400), far, quiet(1000)], false);
        let speaker = Arc::new(Heard::default());
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(mic, speaker, model, on_event).unwrap();
        wait_for(&seen, |e| {
            answered(e) == 1 && e.last() == Some(&CallEvent::Listening)
        });
        drop(call);
        assert_eq!(seen.lock().unwrap()[1], CallEvent::Hearing);
    }

    #[test]
    fn quiet_words_after_a_breath_stay_in_the_same_question_on_a_duplex_phone() {
        let quiet_word = speech(600).into_iter().map(|s| s * 0.01).collect();
        let mic = Played::new(
            vec![quiet(500), speech(800), quiet(840), quiet_word, quiet(1200)],
            true,
        );
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(mic, Arc::new(Heard::default()), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| answered(e) == 1);
        drop(call);
        let heard = model.heard.lock().unwrap();
        assert_eq!(heard.len(), 1);
        assert!(heard[0] >= SAMPLE_RATE * 224 / 100 + TAIL, "{heard:?}");
        let prepared = model.prepared.lock().unwrap();
        assert_eq!(prepared.len(), 1);
        assert!(prepared[0] < heard[0]);
    }

    #[test]
    fn interrupted_pause_drops_uncommitted_audio_and_next_turn_starts_clean() {
        let control = Control {
            muted: AtomicBool::new(false),
            output_muted: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
        };
        let mic = Played::new(vec![], true);
        let speaker = Heard::default();
        let model = Model::new(false);
        let (_, handler) = events();
        let mut turns = Turns::new(true, &*mic, &speaker, &*model, &handler, &control);
        for _ in 0..START {
            turns.listen(&[0.5; FRAME], true).unwrap();
        }
        for _ in 0..PAUSE / FRAME / 2 {
            turns.listen(&[0.0; FRAME], false).unwrap();
        }
        turns.send_audio().unwrap();
        turns.prepare_transcript().unwrap();
        assert_eq!(*model.prepared.lock().unwrap(), [START * FRAME + TAIL]);
        assert_eq!(*model.answers.lock().unwrap(), 0);
        turns.interrupt().unwrap();
        for _ in 0..START {
            turns.listen(&[0.4; FRAME], true).unwrap();
        }
        for _ in 0..PAUSE / FRAME {
            turns.listen(&[0.0; FRAME], false).unwrap();
        }
        assert_eq!(*model.heard.lock().unwrap(), [START * FRAME + TAIL]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn speech_spanning_first_audio_stops_the_reply_but_a_short_noise_releases_it_once() {
        for continues in [true, false] {
            let control = Control {
                muted: AtomicBool::new(false),
                output_muted: AtomicBool::new(false),
                ended: AtomicBool::new(false),
                interrupted: AtomicBool::new(false),
            };
            let mic = Played::new(vec![], true);
            let speaker = Heard::default();
            let model = Model::new(false);
            let (seen, handler) = events();
            let mut turns = Turns::new(true, &*mic, &speaker, &*model, &handler, &control);
            turns.phase = Phase::Answering {
                reply: model.answer().unwrap(),
                speaking: false,
                first: None,
                done: None,
            };
            for _ in 0..START {
                turns.listen(&[0.5; FRAME], true).unwrap();
            }
            turns.follow_answer().unwrap();
            assert!(speaker.played.lock().unwrap().is_empty());
            for _ in START..CUT_IN {
                let sample = if continues { 0.5 } else { 0.0 };
                turns.listen(&[sample; FRAME], continues).unwrap();
                turns.follow_answer().unwrap();
            }
            if continues {
                assert!(model.stopped.load(Ordering::SeqCst));
                assert!(speaker.played.lock().unwrap().is_empty());
                assert!(turns.heard.ends_with(&[0.5; CUT_IN * FRAME]));
                assert!(
                    seen.lock()
                        .unwrap()
                        .ends_with(&[CallEvent::Answered { stopped: true }, CallEvent::Hearing,])
                );
            } else {
                turns.follow_answer().unwrap();
                assert_eq!(speaker.played.lock().unwrap().len(), 2400);
                assert!(!model.stopped.load(Ordering::SeqCst));
            }
        }
    }

    #[test]
    fn a_brief_sound_does_not_cancel_silent_work_but_sustained_speech_does() {
        let control = Control {
            muted: AtomicBool::new(false),
            output_muted: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
        };
        let mic = Played::new(vec![], true);
        let speaker = Heard::default();
        let model = Model::new(true);
        let (_, handler) = events();
        let mut turns = Turns::new(true, &*mic, &speaker, &*model, &handler, &control);
        turns.phase = Phase::Answering {
            reply: model.answer().unwrap(),
            speaking: false,
            first: None,
            done: None,
        };
        for _ in 0..WINDOW {
            turns.listen(&[0.5; FRAME], true).unwrap();
        }
        for _ in 0..WAIT_WINDOW {
            turns.listen(&[0.0; FRAME], false).unwrap();
        }
        assert!(!model.stopped.load(Ordering::SeqCst));
        for _ in 0..WAIT_CUT_IN {
            turns.listen(&[0.8; FRAME], true).unwrap();
        }
        assert!(model.stopped.load(Ordering::SeqCst));
        assert!(turns.heard.ends_with(&[0.8; FRAME * WAIT_CUT_IN]));
    }

    #[test]
    fn talking_over_an_answer_stops_it_and_opens_the_next_turn() {
        let mic = Played::new(
            vec![
                speech(800),
                quiet(900),
                quiet(300),
                speech(800),
                quiet(1300),
            ],
            true,
        );
        let speaker = Arc::new(Heard::default());
        let model = Model::new(true);
        let (seen, on_event) = events();
        let call = Call::start(mic, speaker.clone(), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| {
            *model.answers.lock().unwrap() == 2 && answered(e) >= 1
        });
        drop(call);
        let events = seen.lock().unwrap().clone();
        let cut = events
            .iter()
            .position(|e| *e == CallEvent::Answered { stopped: true })
            .expect("the first answer is cut");
        assert_eq!(events[cut + 1], CallEvent::Hearing);
        assert!(*speaker.stops.lock().unwrap() >= 1);
    }

    #[test]
    fn an_interruption_waits_through_a_pause_and_discards_the_queued_voice() {
        let mic = Played::new(
            vec![
                speech(600),
                quiet(1200),
                speech(400),
                quiet(1400),
                speech(800),
                quiet(1800),
            ],
            true,
        );
        let model = Model::new(false);
        let speaker = Arc::new(Heard::default());
        let (seen, on_event) = events();
        let call = Call::start(mic, speaker.clone(), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| answered(e) == 2);
        let events = seen.lock().unwrap().clone();
        assert!(
            events
                .windows(2)
                .any(|pair| pair == [CallEvent::Answered { stopped: true }, CallEvent::Hearing])
        );
        assert_eq!(*speaker.stops.lock().unwrap(), 1);
        let heard = model.heard.lock().unwrap().clone();
        assert_eq!(heard.len(), 2, "{heard:?}");
        assert!(heard[1] >= SAMPLE_RATE * 26 / 10 + TAIL, "{heard:?}");
        drop(call);
    }

    #[test]
    fn without_echo_cancellation_talking_during_an_answer_is_not_heard() {
        let mic = Played::new(
            vec![speech(800), quiet(1200), speech(800), quiet(200)],
            false,
        );
        let speaker = Arc::new(Heard::default());
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(mic.clone(), speaker, model.clone(), on_event).unwrap();
        wait_for(&seen, |e| answered(e) == 1);
        // Let the rest of the script play out.
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mic.script.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        drop(call);
        assert!(
            !seen
                .lock()
                .unwrap()
                .contains(&CallEvent::Answered { stopped: true })
        );
    }

    #[test]
    fn a_call_that_greets_speaks_first_then_hears_the_user() {
        // The scripted microphone runs 20 times faster than real time: the user starts
        // once the greeting's 0.1 s has played.
        let mic = Played::new(vec![quiet(6000), speech(1000), quiet(1000)], true);
        let speaker = Arc::new(Heard::default());
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start_greeting(
            mic,
            speaker.clone(),
            Arc::new(Greeter(model.clone())),
            "Hello Ada, how can I help you?",
            on_event,
        )
        .unwrap();
        wait_for(&seen, |e| {
            answered(e) == 2 && e.last() == Some(&CallEvent::Listening)
        });
        drop(call);
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[..5],
            [
                CallEvent::Listening,
                CallEvent::Text("Hello Ada, how can I help you?".to_string()),
                CallEvent::Speaking,
                CallEvent::Answered { stopped: false },
                CallEvent::Listening,
            ]
        );
        assert_eq!(seen[5], CallEvent::Hearing);
        assert!(seen.contains(&CallEvent::Heard("hello".to_string())));
        assert_eq!(*model.answers.lock().unwrap(), 1);
    }

    #[test]
    fn muting_pr3_keeps_the_microphone_and_captions_live() {
        let mic = Played::new(vec![], false);
        let speaker = Arc::new(Heard::default());
        let (seen, on_event) = events();
        let call = Call::start(mic.clone(), speaker.clone(), Model::new(false), on_event).unwrap();
        let ask = || {
            let mut script = mic.script.lock().unwrap();
            script.extend([speech(800), quiet(1100)]);
        };
        call.mute_output(true);
        ask();
        wait_for(&seen, |e| answered(e) == 1);
        assert!(seen.lock().unwrap().contains(&CallEvent::Text("Hi".into())));
        assert!(!seen.lock().unwrap().contains(&CallEvent::Speaking));
        assert!(speaker.played.lock().unwrap().is_empty());

        call.mute_output(false);
        ask();
        wait_for(&seen, |e| answered(e) == 2);
        assert_eq!(speaker.played.lock().unwrap().len(), 2400);
        assert_eq!(
            seen.lock()
                .unwrap()
                .iter()
                .filter(|e| **e == CallEvent::Speaking)
                .count(),
            1
        );
    }

    #[test]
    fn interrupting_drops_the_answer_and_listens_again() {
        let mic = Played::new(vec![speech(800), quiet(900)], true);
        let speaker = Arc::new(Heard::default());
        let model = Model::new(true);
        let (seen, on_event) = events();
        let call = Call::start(mic.clone(), speaker.clone(), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| e.contains(&CallEvent::Speaking));
        call.interrupt();
        wait_for(&seen, |e| {
            e.ends_with(&[CallEvent::Answered { stopped: true }, CallEvent::Listening])
        });
        assert!(*speaker.stops.lock().unwrap() > 0);
        // While PR3 only listens there is nothing to drop, and the call goes on.
        let before = seen.lock().unwrap().len();
        call.interrupt();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(seen.lock().unwrap().len(), before);
        mic.script
            .lock()
            .unwrap()
            .extend([speech(800), quiet(1100)]);
        wait_for(&seen, |_| *model.answers.lock().unwrap() == 2);
    }

    #[test]
    fn interrupting_drops_the_users_turn_unanswered() {
        let mic = Played::new(vec![speech(1500)], true);
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(mic, Arc::new(Heard::default()), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| e.contains(&CallEvent::Hearing));
        call.interrupt();
        wait_for(&seen, |e| e.last() == Some(&CallEvent::Listening));
        assert_eq!(*model.answers.lock().unwrap(), 0);
    }

    #[test]
    fn muting_mid_reply_drops_queued_and_incoming_audio_without_cancelling() {
        let mic = Played::new(vec![speech(800), quiet(900)], true);
        let speaker = Arc::new(Heard::default());
        let model = Model::new(true);
        let (seen, on_event) = events();
        let call = Call::start(mic.clone(), speaker.clone(), model.clone(), on_event).unwrap();
        wait_for(&seen, |e| e.contains(&CallEvent::Speaking));
        call.mute_output(true);
        wait_for(&seen, |_| *speaker.stops.lock().unwrap() > 0);
        let played = speaker.played.lock().unwrap().len();
        let reads = *mic.reads.lock().unwrap();
        wait_for(&seen, |_| *mic.reads.lock().unwrap() > reads + 3);
        assert_eq!(speaker.played.lock().unwrap().len(), played);
        assert!(!speaker.playing());
        assert!(!model.stopped.load(Ordering::SeqCst));
        call.mute_output(false);
        wait_for(&seen, |_| speaker.played.lock().unwrap().len() > played);
    }

    #[test]
    fn a_partial_frame_captured_on_mute_never_enters_the_next_turn() {
        struct Unmute<'a>(&'a Control);
        impl Microphone for Unmute<'_> {
            fn start(&self) -> Result<(), SpeechError> {
                Ok(())
            }
            fn stop(&self) {}
            fn read(&self, _: Duration) -> Result<Vec<f32>, SpeechError> {
                if self.0.muted.swap(false, Ordering::SeqCst) {
                    Ok(vec![0.8; FRAME + FRAME / 2])
                } else {
                    self.0.ended.store(true, Ordering::SeqCst);
                    Ok(vec![0.0; FRAME / 2])
                }
            }
        }
        let control = Control {
            muted: AtomicBool::new(true),
            output_muted: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            interrupted: AtomicBool::new(false),
        };
        let mic = Unmute(&control);
        let speaker = Heard::default();
        let model = Model::new(false);
        let (_, handler) = events();
        let mut turns = Turns::new(true, &mic, &speaker, &*model, &handler, &control);
        turns.run(None).unwrap();
        assert_eq!(turns.lead.len(), FRAME * 2);
        assert!(turns.lead.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn a_click_or_a_muted_microphone_opens_no_turn() {
        let mic = Played::new(vec![quiet(200), speech(100), quiet(1000)], true);
        let model = Model::new(false);
        let (seen, on_event) = events();
        let call = Call::start(
            mic.clone(),
            Arc::new(Heard::default()),
            model.clone(),
            on_event,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mic.script.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(call);
        assert_eq!(*seen.lock().unwrap(), [CallEvent::Listening]);

        let mic = Played::new(vec![speech(1000), quiet(1000)], true);
        let (seen, on_event) = events();
        let call = Call::start(
            mic.clone(),
            Arc::new(Heard::default()),
            model.clone(),
            on_event,
        )
        .unwrap();
        call.mute(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mic.script.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(call);
        // Muted from the start: the first read may come before `mute`, no more.
        assert!(
            !seen.lock().unwrap().contains(&CallEvent::Thinking),
            "{:?}",
            seen.lock().unwrap()
        );
    }
}
