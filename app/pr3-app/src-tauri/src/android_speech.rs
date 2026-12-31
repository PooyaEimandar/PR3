//! Android's speech engines: the on-device `SpeechRecognizer` and `TextToSpeech`,
//! through `SpeechPlugin.kt` in the app's Android project. They live in the app rather
//! than in `pr3-speech` because both need the app's activity. The plugin also captures
//! the microphone raw for PR3's own speech pack ([`AndroidMicrophone`]) and plays the
//! call model's voice ([`AndroidSpeaker`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use pr3_speech::{Engines, Heard, Microphone, OnHeard, Recognizer, Speaker, SpeechError, Voice};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::mobile::PluginInvokeError;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{Manager, Wry};

use crate::speech::DeviceLanguages;
use crate::voice_call::{CallUpdate, PlaybackClock};

/// The Kotlin plugin, registered at startup.
pub struct SpeechHandle(pub PluginHandle<Wry>);

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("pr3-speech")
        .setup(|app, api| {
            let handle = api.register_android_plugin("ai.pooya.pr3", "SpeechPlugin")?;
            app.manage(SpeechHandle(handle));
            Ok(())
        })
        .build()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    on_device: bool,
    locale: String,
}

/// The languages this phone recognizes on the device, none before Android 13, which cannot
/// tell, and the languages of its on-device voices.
pub fn languages(handle: &PluginHandle<Wry>) -> Result<DeviceLanguages, SpeechError> {
    handle
        .run_mobile_plugin("languages", ())
        .map_err(|e| speech_error(&e))
}

/// What the phone calls the languages `tags`, in its own language; empty when it does not
/// say.
pub fn language_names(handle: &PluginHandle<Wry>, tags: &[String]) -> BTreeMap<String, String> {
    handle
        .run_mobile_plugin("languageNames", json!({ "tags": tags }))
        .unwrap_or_default()
}

#[derive(Deserialize)]
struct Transcript {
    text: String,
}

type Listener = Arc<Mutex<Option<OnHeard>>>;

pub struct AndroidRecognizer {
    handle: PluginHandle<Wry>,
    locale: String,
    /// Where the running session's events go.
    listener: Listener,
    /// One channel for every session; the plugin sends its events through it.
    events: Channel<Value>,
}

/// The phone's recognizer and voice, both in `locale` (a BCP 47 tag; `None` for the
/// phone's language). The recognizer is missing where the phone has no on-device one.
pub fn open(handle: &PluginHandle<Wry>, locale: Option<&str>) -> Engines {
    let status: Status = match handle.run_mobile_plugin("status", ()) {
        Ok(status) => status,
        Err(e) => {
            return Engines {
                recognizer: Err(speech_error(&e)),
                voice: Err(speech_error(&e)),
            };
        }
    };
    let locale = locale.map_or(status.locale, str::to_string);
    let voice: Box<dyn Voice> = Box::new(AndroidVoice {
        handle: handle.clone(),
        locale: locale.clone(),
    });
    if !status.on_device {
        let none = SpeechError::Unavailable(
            "no on-device speech recognition on this phone (Android 12 or later)".to_string(),
        );
        return Engines {
            recognizer: Err(none),
            voice: Ok(voice),
        };
    }
    let listener: Listener = Arc::new(Mutex::new(None));
    let sink = Arc::clone(&listener);
    let events = Channel::new(move |body| {
        let InvokeResponseBody::Json(json) = body else {
            return Ok(());
        };
        let Ok(event) = serde_json::from_str::<Value>(&json) else {
            return Ok(());
        };
        let guard = sink.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(on_heard) = guard.as_ref() else {
            return Ok(());
        };
        let text = |name: &str| event.get(name).and_then(Value::as_str);
        if let Some(partial) = text("partial") {
            on_heard(Heard::Partial(partial));
        } else if let Some(why) = text("error") {
            on_heard(Heard::Failed(&error_from(text("code"), why.to_string())));
        }
        Ok(())
    });
    Engines {
        recognizer: Ok(Box::new(AndroidRecognizer {
            handle: handle.clone(),
            locale,
            listener,
            events,
        })),
        voice: Ok(voice),
    }
}

impl Recognizer for AndroidRecognizer {
    fn start(&self, on_heard: OnHeard) -> Result<(), SpeechError> {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(on_heard);
        self.handle
            .run_mobile_plugin::<Value>(
                "start",
                json!({ "onEvent": self.events, "locale": self.locale }),
            )
            .map(drop)
            .map_err(|e| speech_error(&e))
    }

    fn stop(&self) -> Result<String, SpeechError> {
        let reply: Result<Transcript, _> = self.handle.run_mobile_plugin("stop", ());
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = None;
        Ok(reply.map_err(|e| speech_error(&e))?.text)
    }

    fn cancel(&self) {
        let _ = self.handle.run_mobile_plugin::<Value>("cancel", ());
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn locale(&self) -> &str {
        &self.locale
    }
}

pub struct AndroidVoice {
    handle: PluginHandle<Wry>,
    locale: String,
}

impl Voice for AndroidVoice {
    fn say(&self, text: &str, locale: Option<&str>, queue: bool) -> Result<(), SpeechError> {
        let locale = locale.unwrap_or(&self.locale);
        self.handle
            .run_mobile_plugin::<Value>(
                "speak",
                json!({ "text": text, "locale": locale, "queue": queue }),
            )
            .map(drop)
            .map_err(|e| speech_error(&e))
    }

    fn speaking(&self) -> bool {
        self.handle
            .run_mobile_plugin::<Value>("speaking", ())
            .ok()
            .and_then(|v| v.get("speaking").and_then(Value::as_bool))
            .unwrap_or(false)
    }

    fn stop(&self) {
        let _ = self.handle.run_mobile_plugin::<Value>("stopSpeaking", ());
    }
}

/// What one capture has sent and not yet been read.
#[derive(Default)]
struct Captured {
    samples: Vec<f32>,
    failed: Option<String>,
    over: bool,
}

type Capture = Arc<(Mutex<Captured>, Condvar)>;

/// The microphone, raw, through the plugin: 16-bit chunks it sends on a channel, made
/// afresh for each capture so a late chunk of the last one is never read. In a call it
/// records from the source meant for voice calls instead.
pub struct AndroidMicrophone {
    handle: PluginHandle<Wry>,
    current: Mutex<Option<Capture>>,
    call: AtomicBool,
}

impl AndroidMicrophone {
    pub fn new(handle: &PluginHandle<Wry>) -> Self {
        Self {
            handle: handle.clone(),
            current: Mutex::new(None),
            call: AtomicBool::new(false),
        }
    }

    fn current(&self) -> Option<Capture> {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// 16-bit little-endian samples as floats from -1 to 1.
fn samples(pcm: &[u8]) -> impl Iterator<Item = f32> + '_ {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|pair| f32::from(i16::from_le_bytes(*pair)) / 32768.0)
}

impl AndroidMicrophone {
    fn start_capture(&self, call: bool) -> Result<bool, SpeechError> {
        let capture: Capture = Arc::default();
        let sink = Arc::clone(&capture);
        let channel: Channel<Value> = Channel::new(move |body| {
            let InvokeResponseBody::Json(json) = body else {
                return Ok(());
            };
            let Ok(event) = serde_json::from_str::<Value>(&json) else {
                return Ok(());
            };
            let (state, arrived) = &*sink;
            let mut captured = state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(pcm) = event.get("pcm").and_then(Value::as_str) {
                if let Ok(pcm) = base64::engine::general_purpose::STANDARD.decode(pcm) {
                    captured.samples.extend(samples(&pcm));
                    // A minute at most waits; a reader that fell behind loses the oldest.
                    let most = 60 * pr3_speech::SAMPLE_RATE;
                    if captured.samples.len() > most {
                        let extra = captured.samples.len() - most;
                        captured.samples.drain(..extra);
                    }
                }
            } else if let Some(why) = event.get("error").and_then(Value::as_str) {
                captured.failed = Some(why.to_string());
            }
            arrived.notify_all();
            Ok(())
        });
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Some(capture);
        self.handle
            .run_mobile_plugin::<Value>("captureStart", json!({ "onAudio": channel, "call": call }))
            .map(|v| v.get("duplex").and_then(Value::as_bool).unwrap_or(false))
            .map_err(|e| speech_error(&e))
    }
}

impl Microphone for AndroidMicrophone {
    fn start(&self) -> Result<(), SpeechError> {
        self.start_capture(self.call.load(Ordering::SeqCst))
            .map(drop)
    }

    fn start_call(&self) -> Result<bool, SpeechError> {
        self.start_capture(true)
    }

    fn read(&self, timeout: Duration) -> Result<Vec<f32>, SpeechError> {
        let stopped = || SpeechError::Platform("the microphone stopped".to_string());
        let capture = self.current().ok_or_else(stopped)?;
        let (state, arrived) = &*capture;
        let captured = state.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut captured, _) = arrived
            .wait_timeout_while(captured, timeout, |c| {
                c.samples.is_empty() && c.failed.is_none() && !c.over
            })
            .unwrap_or_else(PoisonError::into_inner);
        // In particular, a release must not submit a truncated transcript
        // if recording failed while the speech model was busy.
        if let Some(why) = &captured.failed {
            return Err(SpeechError::Platform(why.clone()));
        }
        if !captured.samples.is_empty() {
            return Ok(std::mem::take(&mut captured.samples));
        }
        if captured.over {
            return Err(stopped());
        }
        Ok(Vec::new())
    }

    fn stop(&self) {
        if let Some(capture) = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let (state, arrived) = &*capture;
            let mut captured = state.lock().unwrap_or_else(PoisonError::into_inner);
            captured.over = true;
            captured.samples.clear();
            arrived.notify_all();
        }
        let _ = self.handle.run_mobile_plugin::<Value>("captureStop", ());
    }

    /// The separate speech-pack conversation starts capture later, so it
    /// cannot promise echo removal before the recorder opens.
    fn begin_call(&self) -> bool {
        self.call.store(true, Ordering::SeqCst);
        false
    }

    fn end_call(&self) {
        self.call.store(false, Ordering::SeqCst);
    }
}

/// PR3's voice in a call, through the plugin's `AudioTrack` on the call's audio path:
/// the hands-free device, handset or speaker. The track cannot be asked how much it
/// has left to play, so a clock reckons it from what was queued.
pub struct AndroidSpeaker {
    handle: PluginHandle<Wry>,
    clock: Mutex<PlaybackClock>,
}

impl AndroidSpeaker {
    /// Only the route type crosses the bridge. Use the current call's channel
    /// so a late callback cannot change the next call's controls.
    pub fn begin(
        handle: &PluginHandle<Wry>,
        updates: Channel<CallUpdate>,
    ) -> Result<Self, SpeechError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Route {
            private_route: String,
            speaker: bool,
        }
        let on_route: Channel<Value> = Channel::new(move |body| {
            if let InvokeResponseBody::Json(json) = body
                && let Ok(route) = serde_json::from_str::<Route>(&json)
            {
                let _ = updates.send(CallUpdate::AudioRoute {
                    private_route: route.private_route,
                    speaker: route.speaker,
                });
            }
            Ok(())
        });
        handle
            .run_mobile_plugin::<Value>("callAudioBegin", json!({ "onRoute": on_route }))
            .map_err(|e| speech_error(&e))?;
        Ok(Self {
            handle: handle.clone(),
            clock: Mutex::default(),
        })
    }

    fn clock(&self) -> std::sync::MutexGuard<'_, PlaybackClock> {
        self.clock.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Samples from -1 to 1 as 16-bit little-endian.
fn pcm(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect()
}

impl Speaker for AndroidSpeaker {
    fn play(&self, samples: &[f32]) -> Result<(), SpeechError> {
        if samples.is_empty() {
            return Ok(());
        }
        let pcm = base64::engine::general_purpose::STANDARD.encode(pcm(samples));
        self.handle
            .run_mobile_plugin::<Value>("callPlay", json!({ "pcm": pcm }))
            .map_err(|e| speech_error(&e))?;
        self.clock().queued(Instant::now(), samples.len());
        Ok(())
    }

    fn playing(&self) -> bool {
        self.clock().playing(Instant::now())
    }

    fn stop(&self) {
        self.clock().stopped();
        let _ = self
            .handle
            .run_mobile_plugin::<Value>("callStopPlaying", ());
    }
}

impl SpeechHandle {
    pub async fn loudspeaker(&self, on: bool) -> bool {
        self.0
            .run_mobile_plugin_async::<Value>("callLoudspeaker", json!({ "on": on }))
            .await
            .ok()
            .and_then(|v| v.get("on").and_then(Value::as_bool))
            .unwrap_or(false)
    }
}

impl Drop for AndroidSpeaker {
    fn drop(&mut self) {
        let _ = self.handle.run_mobile_plugin::<Value>("callAudioEnd", ());
    }
}

fn speech_error(error: &PluginInvokeError) -> SpeechError {
    let PluginInvokeError::InvokeRejected(e) = error else {
        return SpeechError::Platform(error.to_string());
    };
    let message = e
        .message
        .clone()
        .unwrap_or_else(|| "speech failed".to_string());
    error_from(e.code.as_deref(), message)
}

/// The plugin's error codes, as `SpeechError`s.
fn error_from(code: Option<&str>, message: String) -> SpeechError {
    match code {
        Some("denied") => SpeechError::Denied(message),
        Some("unavailable") => SpeechError::Unavailable(message),
        Some("busy") => SpeechError::Busy,
        Some("idle") => SpeechError::NotListening,
        _ => SpeechError::Platform(message),
    }
}
