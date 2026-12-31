//! A microphone hold records one message. Release flushes the transcript to
//! chat. Playback of chat replies is optional. Hands-free conversations use
//! `voice_call`. Both modes recognize audio on the device and discard it.
//!
//! Both speak the system's language unless the user picks another; changing it swaps
//! the engines, which commands borrow without holding the lock while they wait. Where
//! the device does not hear the language picked, PR3's speech pack does, once the user
//! has it (`speech_pack`); the device's voice still speaks.

use std::sync::{Arc, Mutex, PoisonError};

use pr3_speech::{Engines, Heard, Recognizer, SpeechError, Voice};

use crate::speech_pack::SpeechPack;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager};

pub struct Speech {
    current: Mutex<Arc<Language>>,
    /// The e2e build's scripted engines, which stand in for the platform's.
    #[cfg(feature = "e2e")]
    scripted: Option<Scripted>,
}

/// Opens scripted engines for a language, or the system's with `None`.
#[cfg(feature = "e2e")]
pub type OpenScripted = Box<dyn Fn(Option<&str>) -> Engines + Send + Sync>;

/// Scripted engines for the e2e build: opened for a language the way the platform's
/// are, and listed the way the platform lists its languages and voices.
#[cfg(feature = "e2e")]
pub struct Scripted {
    pub open: OpenScripted,
    pub languages: Box<dyn Fn() -> Result<DeviceLanguages, String> + Send + Sync>,
    pub understood: Vec<String>,
}

/// The engines for one language.
struct Language {
    /// What the user picked; `None` follows the system.
    chosen: Option<String>,
    recognizer: Result<Box<dyn Recognizer>, SpeechError>,
    voice: Result<Box<dyn Voice>, SpeechError>,
    /// The speech pack hears it, not the device.
    pack: bool,
}

impl Speech {
    fn quiet(&self) {
        let current = self.current();
        if let Ok(recognizer) = current.recognizer() {
            recognizer.cancel();
            recognizer.end_call();
        }
        if let Ok(voice) = current.voice() {
            voice.stop();
        }
    }

    /// This device's engines, in the system's language. Opening asks for nothing: the
    /// permission prompts come with the first voice note.
    pub fn open(app: &AppHandle) -> Self {
        Self {
            current: Mutex::new(Arc::new(Language::open(app, None))),
            #[cfg(feature = "e2e")]
            scripted: None,
        }
    }

    /// Speech with scripted engines, for the e2e build.
    #[cfg(feature = "e2e")]
    pub fn scripted(scripted: Scripted) -> Self {
        let Engines { recognizer, voice } = (scripted.open)(None);
        Self {
            current: Mutex::new(Arc::new(Language {
                chosen: None,
                recognizer,
                voice,
                pack: false,
            })),
            scripted: Some(scripted),
        }
    }

    /// The engines for `chosen`, a BCP 47 tag, or the system's language.
    fn open_language(&self, app: &AppHandle, chosen: Option<String>) -> Language {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            let Engines { recognizer, voice } = (scripted.open)(chosen.as_deref());
            let hears = recognizer.is_ok();
            return Language::with_pack(app, chosen, recognizer, voice, hears);
        }
        Language::open(app, chosen)
    }

    /// Ends what the engines in use are hearing or saying, then opens `chosen`'s.
    fn switch(&self, app: &AppHandle, chosen: Option<String>) -> SpeechStatus {
        let old = self.current();
        if let Ok(recognizer) = old.recognizer() {
            recognizer.cancel();
        }
        if let Ok(voice) = old.voice() {
            voice.stop();
        }
        let language = self.open_language(app, chosen);
        let status = language.status();
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(language);
        status
    }

    /// The languages heard here and the languages of the voices here. Always an answer:
    /// what the models understand and what the pack hears do not hang on the device's.
    fn languages(&self, app: &AppHandle) -> SpeechLanguages {
        let pack = app.try_state::<SpeechPack>();
        let understood = app
            .try_state::<crate::models::Models>()
            .map_or_else(Vec::new, |models| models.languages().to_vec());
        #[cfg(feature = "e2e")]
        let understood = self
            .scripted
            .as_ref()
            .map_or(understood, |scripted| scripted.understood.clone());
        #[cfg_attr(
            not(target_os = "android"),
            expect(unused_mut, reason = "only Android names them")
        )]
        let mut languages = SpeechLanguages::new(
            self.current().chosen.clone(),
            self.device_languages(app),
            pack.as_ref().map_or_else(Vec::new, |pack| pack.hears()),
            understood,
        );
        #[cfg(target_os = "android")]
        if let Some(plugin) = app.try_state::<crate::android_speech::SpeechHandle>() {
            let mut tags = pack.map_or_else(Vec::new, |pack| pack.known());
            tags.extend_from_slice(&languages.installed);
            tags.extend_from_slice(&languages.available);
            tags.extend_from_slice(&languages.voices);
            tags.extend(languages.chosen.clone());
            languages.names = crate::android_speech::language_names(&plugin.0, &tags);
        }
        languages
    }

    /// What this device's own engines hear and say.
    fn device_languages(&self, app: &AppHandle) -> Result<DeviceLanguages, String> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return (scripted.languages)();
        }
        #[cfg(target_os = "android")]
        {
            app.try_state::<crate::android_speech::SpeechHandle>()
                .map_or_else(
                    || Ok(DeviceLanguages::default()),
                    |plugin| crate::android_speech::languages(&plugin.0).map_err(|e| e.to_string()),
                )
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = app;
            Ok(DeviceLanguages {
                installed: pr3_speech::platform_languages(),
                available: Vec::new(),
                voices: pr3_speech::platform_voices(),
            })
        }
    }

    fn current(&self) -> Arc<Language> {
        Arc::clone(&self.current.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Language {
    fn open(app: &AppHandle, chosen: Option<String>) -> Self {
        #[cfg(target_os = "android")]
        let engines = match app.try_state::<crate::android_speech::SpeechHandle>() {
            Some(plugin) => crate::android_speech::open(&plugin.0, chosen.as_deref()),
            None => {
                let missing = || SpeechError::Platform("the speech plugin is not loaded".into());
                Engines {
                    recognizer: Err(missing()),
                    voice: Err(missing()),
                }
            }
        };
        #[cfg(not(target_os = "android"))]
        let engines = {
            let _ = app;
            pr3_speech::open_platform(chosen.as_deref())
        };
        let Engines { recognizer, voice } = engines;
        let hears = platform_hears(app, &recognizer, chosen.as_deref());
        let language = Self::with_pack(app, chosen, recognizer, voice, hears);
        match &language.recognizer {
            Ok(r) if language.pack => eprintln!(
                "PR3: listening in {}, heard by PR3's speech pack",
                r.locale()
            ),
            Ok(r) => eprintln!(
                "PR3: listening in {}, recognized on this device",
                r.locale()
            ),
            Err(e) => eprintln!("PR3: cannot listen: {e}"),
        }
        language
    }

    /// The speech pack's recognizer in place of the device's, where only the pack hears
    /// `chosen`.
    fn with_pack(
        app: &AppHandle,
        chosen: Option<String>,
        recognizer: Result<Box<dyn Recognizer>, SpeechError>,
        voice: Result<Box<dyn Voice>, SpeechError>,
        platform_hears: bool,
    ) -> Self {
        let pack = (!platform_hears)
            .then_some(chosen.as_deref())
            .flatten()
            .and_then(|tag| app.try_state::<SpeechPack>()?.recognizer(app, tag));
        match pack {
            Some(pack) => Self {
                chosen,
                recognizer: Ok(pack),
                voice,
                pack: true,
            },
            None => Self {
                chosen,
                recognizer,
                voice,
                pack: false,
            },
        }
    }

    fn recognizer(&self) -> Result<&dyn Recognizer, String> {
        self.recognizer.as_deref().map_err(ToString::to_string)
    }

    fn voice(&self) -> Result<&dyn Voice, String> {
        self.voice.as_deref().map_err(ToString::to_string)
    }

    fn status(&self) -> SpeechStatus {
        SpeechStatus {
            listen: self.recognizer.is_ok(),
            why_not: self.recognizer.as_ref().err().map(ToString::to_string),
            speak: self.voice.is_ok(),
            locale: self
                .recognizer
                .as_ref()
                .ok()
                .map(|r| r.locale().to_string()),
            chosen: self.chosen.clone(),
            pack: self.pack,
        }
    }
}

/// Whether the device's own recognizer hears `chosen`. Android opens a recognizer for
/// any language and fails only when listening starts, so its lists decide there, where
/// it has them (Android 13 and later).
fn platform_hears(
    app: &AppHandle,
    recognizer: &Result<Box<dyn Recognizer>, SpeechError>,
    chosen: Option<&str>,
) -> bool {
    if recognizer.is_err() {
        return false;
    }
    #[cfg(target_os = "android")]
    if let Some(tag) = chosen
        && let Some(plugin) = app.try_state::<crate::android_speech::SpeechHandle>()
        && let Ok(found) = crate::android_speech::languages(&plugin.0)
        && !(found.installed.is_empty() && found.available.is_empty())
    {
        let base = |t: &str| t.split(['-', '_']).next().unwrap_or(t).to_ascii_lowercase();
        return found
            .installed
            .iter()
            .chain(&found.available)
            .any(|known| base(known) == base(tag));
    }
    let _ = (app, chosen);
    true
}

/// Opens the language in use afresh where the speech pack's coming or going changes who
/// hears it: one the device does not hear. A voice note in it ends.
pub fn reopen(app: &AppHandle) {
    let Some(speech) = app.try_state::<Speech>() else {
        return;
    };
    let current = speech.current();
    if current.pack || current.recognizer.is_err() {
        speech.switch(app, current.chosen.clone());
    }
}

/// What the UI hears while a voice note runs.
#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Hearing {
    /// The transcript so far.
    Partial { text: String },
    /// The voice note ended on its own; nothing will be sent.
    Failed { error: String },
}

#[derive(Serialize)]
pub struct SpeechStatus {
    /// Voice notes work here; otherwise `why_not` says why.
    listen: bool,
    why_not: Option<String>,
    /// Replies can be spoken.
    speak: bool,
    /// The language being recognized, which may differ from the one picked: another
    /// region of the same language when only that one is on the device.
    locale: Option<String>,
    /// What the user picked; `None` follows the system.
    chosen: Option<String>,
    /// PR3's speech pack hears it, not the device.
    pack: bool,
}

/// What a device's own engines hear and say, as BCP 47 tags.
#[derive(Default)]
#[cfg_attr(target_os = "android", derive(serde::Deserialize))]
pub struct DeviceLanguages {
    /// Recognized now.
    pub installed: Vec<String>,
    /// Recognized after a download on first use.
    pub available: Vec<String>,
    /// The languages of the voices.
    pub voices: Vec<String>,
}

#[derive(Serialize)]
pub struct SpeechLanguages {
    /// What the user picked; `None` follows the system.
    chosen: Option<String>,
    /// Recognized on the device now, as BCP 47 tags.
    installed: Vec<String>,
    /// Recognized on the device after a download on first use (Android).
    available: Vec<String>,
    /// The languages of the on-device voices: the ones replies can be spoken in.
    voices: Vec<String>,
    /// Heard by PR3's speech pack, which is here, where the device does not hear them.
    pack: Vec<String>,
    /// Those the chat models understand ([`crate::config::ModelChoice::languages`]).
    understood: Vec<String>,
    /// What the device calls its languages and the pack's, for those the web view has no
    /// name for: Android's knows only the common ones.
    names: std::collections::BTreeMap<String, String>,
}

impl SpeechLanguages {
    /// A device that could not list its languages counts as one that has none.
    fn new(
        chosen: Option<String>,
        device: Result<DeviceLanguages, String>,
        pack: Vec<String>,
        understood: Vec<String>,
    ) -> Self {
        let DeviceLanguages {
            installed,
            available,
            voices,
        } = device.unwrap_or_else(|e| {
            eprintln!("PR3: this device did not list its languages: {e}");
            DeviceLanguages::default()
        });
        Self {
            chosen,
            installed,
            available,
            voices,
            pack,
            understood,
            names: std::collections::BTreeMap::new(),
        }
    }
}

#[tauri::command]
pub fn speech_status(speech: tauri::State<'_, Speech>) -> SpeechStatus {
    speech.current().status()
}

/// The languages voice notes can use on this device.
#[tauri::command]
pub async fn speech_languages(app: AppHandle) -> Result<SpeechLanguages, String> {
    let handle = app.clone();
    blocking(app, move |speech| Ok(speech.languages(&handle))).await
}

/// Whether `tag` looks like a BCP 47 language tag, such as `fa-IR`.
fn is_language_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 35
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Switches voice notes and spoken replies to `language`, a BCP 47 tag such as `de-DE`,
/// or back to the system's language with `None`. A voice note or reply in progress ends.
#[tauri::command]
pub async fn set_speech_language(
    app: AppHandle,
    language: Option<String>,
) -> Result<SpeechStatus, String> {
    if let Some(tag) = &language
        && !is_language_tag(tag)
    {
        return Err(format!("{tag:?} is not a language tag"));
    }
    let handle = app.clone();
    blocking(app, move |speech| Ok(speech.switch(&handle, language))).await
}

/// Starts a voice note: the transcript so far, or a failure, streams through
/// `on_event`. The first time, the system asks for the microphone and speech
/// recognition, and this waits for the answer. Release sends only the final text.
#[tauri::command]
pub async fn start_listening(app: AppHandle, on_event: Channel<Hearing>) -> Result<(), String> {
    blocking(app, move |speech| {
        let current = speech.current();
        if let Ok(voice) = current.voice() {
            voice.stop();
        }
        crate::event_log::record(crate::event_log::Event::ListeningBegan);
        current
            .recognizer()?
            .start(Box::new(move |heard| {
                let event = match heard {
                    Heard::Partial(text) => Hearing::Partial {
                        text: text.to_string(),
                    },
                    Heard::Failed(e) => Hearing::Failed {
                        error: e.to_string(),
                    },
                };
                // A closed channel only means the window went away.
                let _ = on_event.send(event);
            }))
            .map_err(|e| e.to_string())
    })
    .await
}

/// Ends the voice note and returns what was heard, empty if nothing.
#[tauri::command]
pub async fn stop_listening(app: AppHandle) -> Result<String, String> {
    blocking(app, |speech| {
        speech
            .current()
            .recognizer()?
            .stop()
            .map_err(|e| e.to_string())
    })
    .await
}

/// Ends the voice note and drops what was heard.
#[tauri::command]
pub async fn cancel_listening(app: AppHandle) -> Result<(), String> {
    blocking(app, |speech| {
        speech.current().recognizer()?.cancel();
        Ok(())
    })
    .await
}

/// Speaks a reply, read as plain sentences: interrupting what is being spoken, or
/// after it with `queue`, as the next sentence of a reply still being written. A
/// `language` (a BCP 47 tag) other than the voice's own is for a reply written in
/// another of the user's languages.
#[tauri::command]
pub async fn speak(
    app: AppHandle,
    text: String,
    queue: Option<bool>,
    language: Option<String>,
) -> Result<(), String> {
    if let Some(tag) = &language
        && !is_language_tag(tag)
    {
        return Err(format!("{tag:?} is not a language tag"));
    }
    blocking(app, move |speech| {
        let spoken = pr3_speech::speakable(&text);
        if spoken.is_empty() {
            return Ok(());
        }
        let current = speech.current();
        current
            .voice()?
            .say(&spoken, language.as_deref(), queue.unwrap_or(false))
            .map_err(|e| e.to_string())
    })
    .await
}

/// Stop pending dictation and playback before giving audio to a call.
pub fn quiet(app: &AppHandle) {
    if let Some(speech) = app.try_state::<Speech>() {
        speech.quiet();
    }
}

#[tauri::command]
pub async fn is_speaking(app: AppHandle) -> Result<bool, String> {
    blocking(app, |speech| Ok(speech.current().voice()?.speaking())).await
}

#[tauri::command]
pub async fn stop_speaking(app: AppHandle) -> Result<(), String> {
    blocking(app, |speech| {
        speech.current().voice()?.stop();
        Ok(())
    })
    .await
}

/// Engines block (on permission prompts, on the recognizer's last words), so they run
/// off the main thread and off the async runtime's workers.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Speech) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<Speech>()))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_models_understand_does_not_hang_on_the_device() {
        let tags = |tags: &[&str]| tags.iter().map(ToString::to_string).collect::<Vec<_>>();
        let of = |device| SpeechLanguages::new(None, device, tags(&["ar"]), tags(&["ar", "en"]));
        let listed = of(Ok(DeviceLanguages {
            installed: tags(&["en-US"]),
            available: tags(&["de-DE"]),
            voices: tags(&["fr-FR"]),
        }));
        assert_eq!(listed.installed, ["en-US"]);
        assert_eq!(listed.available, ["de-DE"]);
        assert_eq!(listed.voices, ["fr-FR"]);
        let failed = of(Err("error 5".into()));
        assert!(failed.installed.is_empty() && failed.voices.is_empty());
        for languages in [listed, failed] {
            assert_eq!(languages.pack, ["ar"]);
            assert_eq!(languages.understood, ["ar", "en"]);
        }
    }
}
