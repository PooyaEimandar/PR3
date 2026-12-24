//! Apple platforms, through the Swift half in `swift/`: the Speech framework with
//! on-device recognition required, and the system's voices.
//!
//! This is the crate's one audited `unsafe` boundary (docs Sec. 4.2): plain C calls into
//! Swift, with strings in and JSON strings out. No callback crosses it: a thread here
//! reads the session's events, waiting in Swift for each.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;

use serde_json::Value;

use crate::{Heard, Microphone, OnHeard, Recognizer, SAMPLE_RATE, Speaker, SpeechError, Voice};

unsafe extern "C" {
    fn pr3_speech_free(text: *mut c_char);
    fn pr3_speech_open(locale: *const c_char) -> *mut c_char;
    fn pr3_speech_languages() -> *mut c_char;
    fn pr3_speech_voices() -> *mut c_char;
    fn pr3_speech_authorize() -> *mut c_char;
    fn pr3_speech_start() -> *mut c_char;
    fn pr3_speech_next(timeout_ms: isize) -> *mut c_char;
    fn pr3_speech_stop();
    fn pr3_speech_cancel();
    fn pr3_speech_speak(text: *const c_char, locale: *const c_char, queue: i32) -> *mut c_char;
    fn pr3_speech_speaking() -> i32;
    fn pr3_speech_stop_speaking();
    fn pr3_speech_call_begin() -> *mut c_char;
    fn pr3_speech_call_end();
    fn pr3_speech_microphone() -> *mut c_char;
    fn pr3_speech_capture_start() -> *mut c_char;
    fn pr3_speech_capture_read(timeout_ms: isize, into: *mut f32, capacity: isize) -> isize;
    fn pr3_speech_capture_stop();
    fn pr3_speech_call_play(samples: *const f32, count: isize) -> i32;
    fn pr3_speech_call_loudspeaker(on: i32) -> i32;
}

/// How long one wait for the next event lasts.
const POLL_MS: isize = 250;

/// Takes ownership of a reply from the Swift side and frees it.
fn take(reply: *mut c_char) -> Value {
    if reply.is_null() {
        return Value::Null;
    }
    // SAFETY: every Swift function returns a NUL-terminated string from strdup, which
    // is read here and then freed exactly once, by the side that allocated it.
    let text = unsafe { CStr::from_ptr(reply) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: as above; `reply` is not used after this.
    unsafe { pr3_speech_free(reply) };
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

/// The `ok` payload of a reply, or the error it reports.
fn ok(reply: *mut c_char) -> Result<String, SpeechError> {
    let value = take(reply);
    let field = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_string);
    if let Some(ok) = field("ok") {
        return Ok(ok);
    }
    if let Some(what) = field("denied") {
        return Err(SpeechError::Denied(what));
    }
    if let Some(why) = field("unavailable") {
        return Err(SpeechError::Unavailable(why));
    }
    Err(SpeechError::Platform(field("error").unwrap_or_else(|| {
        "no answer from the Swift side".to_string()
    })))
}

fn c_string(text: &str) -> CString {
    // Interior NULs cannot be spoken or recognized; drop any, never fail.
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

/// The languages with an on-device model here, as BCP 47 tags.
pub(crate) fn languages() -> Vec<String> {
    // SAFETY: takes nothing and returns a reply that `take` frees.
    tags(&take(unsafe { pr3_speech_languages() }))
}

/// The languages of the on-device voices, as BCP 47 tags; needs no permission.
pub(crate) fn voices() -> Vec<String> {
    // SAFETY: takes nothing and returns a reply that `take` frees.
    tags(&take(unsafe { pr3_speech_voices() }))
}

/// The `ok` list of tags in a reply.
fn tags(reply: &Value) -> Vec<String> {
    reply
        .get("ok")
        .and_then(Value::as_array)
        .map(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Opens a call's shared engine: true where the system takes PR3's voice out of what the
/// microphone hears. Without it a call still runs, listening only while nothing is said,
/// so why is logged: the user sees only that talking over PR3 does nothing.
fn call_begin() -> bool {
    // SAFETY: takes nothing and returns a reply that `take` frees.
    let reply = take(unsafe { pr3_speech_call_begin() });
    let cancels = reply.get("ok").and_then(Value::as_bool);
    if cancels != Some(true) {
        let why = reply
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the system offers no voice processing here");
        eprintln!("PR3: a call without echo cancellation: {why}");
    }
    cancels.unwrap_or(false)
}

pub(crate) struct AppleRecognizer {
    locale: String,
    /// The thread reading the running session's events; it ends with the transcript.
    session: Mutex<Option<JoinHandle<Result<String, SpeechError>>>>,
}

impl AppleRecognizer {
    /// Needs no permission: it only checks that the language has an on-device model.
    pub(crate) fn open(locale: Option<&str>) -> Result<Self, SpeechError> {
        let wanted = c_string(locale.unwrap_or(""));
        // SAFETY: `wanted` is a valid C string for the duration of the call.
        let locale = ok(unsafe { pr3_speech_open(wanted.as_ptr()) })?;
        Ok(Self {
            locale,
            session: Mutex::new(None),
        })
    }
}

/// Reads one session's events until it ends.
fn read_events(on_heard: &OnHeard) -> Result<String, SpeechError> {
    loop {
        // SAFETY: takes a number and returns a reply that `take` frees.
        let event = take(unsafe { pr3_speech_next(POLL_MS) });
        let text = |name: &str| event.get(name).and_then(Value::as_str);
        if let Some(partial) = text("partial") {
            on_heard(Heard::Partial(partial));
        } else if let Some(heard) = text("final") {
            return Ok(heard.trim().to_string());
        } else if event.get("cancelled").is_some() {
            return Ok(String::new());
        } else if event.get("timeout").is_none() {
            let failure = SpeechError::Platform(
                text("error")
                    .unwrap_or("the recognizer stopped")
                    .to_string(),
            );
            on_heard(Heard::Failed(&failure));
            return Err(failure);
        }
    }
}

impl Recognizer for AppleRecognizer {
    fn start(&self, on_heard: OnHeard) -> Result<(), SpeechError> {
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if session.as_ref().is_some_and(|s| !s.is_finished()) {
            return Err(SpeechError::Busy);
        }
        // SAFETY: takes nothing; blocks on the system's prompts, never on this thread's
        // own work.
        ok(unsafe { pr3_speech_authorize() })?;
        // SAFETY: takes nothing and returns a reply that `ok` frees.
        ok(unsafe { pr3_speech_start() })?;
        *session = Some(std::thread::spawn(move || read_events(&on_heard)));
        Ok(())
    }

    fn stop(&self) -> Result<String, SpeechError> {
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .ok_or(SpeechError::NotListening)?;
        // SAFETY: takes nothing; the session then ends within two seconds.
        unsafe { pr3_speech_stop() };
        session
            .join()
            .unwrap_or_else(|_| Err(SpeechError::Platform("the listener failed".to_string())))
    }

    fn cancel(&self) {
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(session) = session {
            // SAFETY: takes nothing; the session ends at once.
            unsafe { pr3_speech_cancel() };
            let _ = session.join();
        }
    }

    fn locale(&self) -> &str {
        &self.locale
    }

    fn begin_call(&self) -> bool {
        // SAFETY: takes nothing; blocks on the system's prompts, never on this thread's
        // own work.
        if ok(unsafe { pr3_speech_authorize() }).is_err() {
            return false;
        }
        call_begin()
    }

    fn end_call(&self) {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_call_end() };
    }
}

/// The microphone, raw, for the speech pack.
pub(crate) struct AppleMicrophone;

impl Microphone for AppleMicrophone {
    fn start(&self) -> Result<(), SpeechError> {
        // SAFETY: takes nothing; blocks on the system's prompt, never on this thread's
        // own work, and returns a reply that `ok` frees.
        ok(unsafe { pr3_speech_capture_start() }).map(drop)
    }

    fn read(&self, timeout: std::time::Duration) -> Result<Vec<f32>, SpeechError> {
        // A zero-time read drains the capture buffer at release. A preview
        // may have taken longer than one second while the user kept talking.
        let seconds = if timeout.is_zero() { 60 } else { 1 };
        let mut samples = vec![0.0_f32; SAMPLE_RATE * seconds];
        let wait = isize::try_from(timeout.as_millis()).unwrap_or(isize::MAX);
        let capacity = isize::try_from(samples.len()).unwrap_or(0);
        // SAFETY: `samples` has room for `capacity` floats, and Swift writes at most that
        // many before it returns; nothing keeps the pointer.
        let read = unsafe { pr3_speech_capture_read(wait, samples.as_mut_ptr(), capacity) };
        let Ok(read) = usize::try_from(read) else {
            return Err(SpeechError::Platform("the microphone stopped".to_string()));
        };
        samples.truncate(read);
        Ok(samples)
    }

    fn stop(&self) {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_capture_stop() };
    }

    fn begin_call(&self) -> bool {
        // SAFETY: takes nothing; blocks on the system's prompt as `start` does.
        if ok(unsafe { pr3_speech_microphone() }).is_err() {
            return false;
        }
        call_begin()
    }

    fn end_call(&self) {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_call_end() };
    }
}

/// A call's own voice, played by the call's engine so its echo is cancelled.
pub(crate) struct AppleSpeaker;

impl Speaker for AppleSpeaker {
    fn play(&self, samples: &[f32]) -> Result<(), SpeechError> {
        let count = isize::try_from(samples.len()).unwrap_or(0);
        // SAFETY: Swift copies `count` floats from `samples` before it returns and keeps
        // no pointer.
        if unsafe { pr3_speech_call_play(samples.as_ptr(), count) } == 0 {
            return Err(SpeechError::Unavailable("no call is under way".to_string()));
        }
        Ok(())
    }

    fn playing(&self) -> bool {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_speaking() != 0 }
    }

    fn stop(&self) {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_stop_speaking() };
    }

    fn loudspeaker(&self, on: bool) -> bool {
        // SAFETY: takes a plain integer.
        unsafe { pr3_speech_call_loudspeaker(i32::from(on)) != 0 }
    }
}

pub(crate) struct AppleVoice {
    locale: CString,
}

impl AppleVoice {
    pub(crate) fn new(locale: Option<&str>) -> Self {
        Self {
            locale: c_string(locale.unwrap_or("")),
        }
    }
}

impl Voice for AppleVoice {
    fn say(&self, text: &str, locale: Option<&str>, queue: bool) -> Result<(), SpeechError> {
        let text = c_string(text);
        let other = locale.map(c_string);
        let locale = other.as_deref().unwrap_or(self.locale.as_c_str());
        // SAFETY: both strings stay alive for the call; Swift copies them.
        ok(unsafe { pr3_speech_speak(text.as_ptr(), locale.as_ptr(), i32::from(queue)) }).map(drop)
    }

    fn speaking(&self) -> bool {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_speaking() != 0 }
    }

    fn stop(&self) {
        // SAFETY: takes nothing.
        unsafe { pr3_speech_stop_speaking() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_languages_listed_are_the_ones_that_open() {
        let tags = languages();
        if tags.is_empty() {
            eprintln!("no on-device languages here; skipped");
            return;
        }
        assert!(tags.windows(2).all(|w| w[0] < w[1]), "sorted and unique");
        for tag in tags.iter().take(3) {
            let recognizer = AppleRecognizer::open(Some(tag)).unwrap();
            assert_eq!(recognizer.locale(), tag);
        }
    }

    /// Opening needs no permission prompt; listening does, so it is tested in the app.
    /// Skipped where English has no on-device model (CI's VMs).
    #[test]
    fn english_opens_on_device_and_an_unknown_language_does_not() {
        match AppleRecognizer::open(Some("en-US")) {
            Ok(recognizer) => {
                assert!(
                    recognizer.locale().starts_with("en"),
                    "{}",
                    recognizer.locale()
                );
                assert_eq!(recognizer.stop(), Err(SpeechError::NotListening));
                recognizer.cancel();
            }
            Err(SpeechError::Unavailable(why)) => eprintln!("{why}; skipped"),
            Err(other) => panic!("{other}"),
        }
        assert!(matches!(
            AppleRecognizer::open(Some("xx-XX")),
            Err(SpeechError::Unavailable(_))
        ));
    }
}
