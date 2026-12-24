//! PR3's speech pack (docs Sec. 4.3, "Speech, voice first"): Qwen3-ASR and its audio
//! projector, so PR3 can listen in languages this device's own recognizer
//! does not hear, such as Persian and Arabic. It is downloaded only when the user asks,
//! in Settings under Voice, like a model: from its pinned repository and revision, kept
//! only if its size and SHA-256 match, resumed when interrupted, and on a phone only on
//! Wi-Fi unless the user allows mobile data. It lives beside the models in the data
//! folder's `model/`.
//!
//! Dictation prefers the device's recognizer. Calls can share the installed
//! recognizer for supported languages. Audio stays on the device and is not saved.

use std::path::{Path, PathBuf};
#[cfg(feature = "e2e")]
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use pr3_speech::{Microphone, PackRecognizer, Recognizer, SpeechError, Transcribe};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::config::SpeechPack as Files;
use crate::model_files::{FilesStatus, ModelFiles};

/// Event the UI listens to while the pack downloads.
const SPEECH_PACK: &str = "speech-pack";

/// Whether `tag`, a BCP 47 tag, is a language the pack hears.
pub fn hears(tag: &str) -> bool {
    let base = tag
        .split(['-', '_'])
        .next()
        .unwrap_or(tag)
        .to_ascii_lowercase();
    pr3_llamacpp::LANGUAGES
        .iter()
        .any(|(known, _)| *known == base)
}

/// The languages the pack hears, as BCP 47 tags.
fn languages() -> Vec<String> {
    pr3_llamacpp::LANGUAGES
        .iter()
        .map(|(tag, _)| (*tag).to_string())
        .collect()
}

/// The pack's model, loaded on first use and kept while the pack is in use.
struct Engine {
    model: PathBuf,
    projector: PathBuf,
    loaded: Mutex<Option<Arc<pr3_llamacpp::Transcriber>>>,
}

impl Engine {
    fn recognizer(&self) -> Result<Arc<pr3_llamacpp::Transcriber>, SpeechError> {
        let mut loaded = lock(&self.loaded);
        if let Some(transcriber) = &*loaded {
            return Ok(Arc::clone(transcriber));
        }
        let started = Instant::now();
        // Metal on Macs and iPhones, the CPU on Android and in the iOS simulator.
        let gpu = !cfg!(any(target_os = "android", target_abi = "sim"));
        let opened = pr3_llamacpp::Transcriber::open(&self.model, &self.projector, gpu)
            .map_err(|e| SpeechError::Unavailable(format!("the speech pack: {e}")))?;
        eprintln!(
            "PR3: speech pack loaded in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        let opened = Arc::new(opened);
        *loaded = Some(Arc::clone(&opened));
        Ok(opened)
    }

    fn transcribe(&self, audio: Vec<f32>) -> Result<String, SpeechError> {
        self.recognizer()?
            .transcribe(audio)
            .map(|heard| heard.text)
            .map_err(|e| SpeechError::Platform(format!("the speech pack: {e}")))
    }
}

/// Stand-ins for the e2e build: a pack that "downloads" at once, a microphone that
/// plays a few seconds of sound, and a model that hears what the e2e folder says.
#[cfg(feature = "e2e")]
pub struct Scripted {
    pub microphone: Arc<dyn Microphone>,
    pub transcribe: Transcribe,
    pub installed: AtomicBool,
}

pub struct SpeechPack {
    files: ModelFiles,
    engine: Mutex<Option<Arc<Engine>>>,
    #[cfg(feature = "e2e")]
    scripted: Option<(Arc<dyn Microphone>, Transcribe)>,
}

/// The pack, for Settings.
#[derive(Serialize)]
pub struct PackStatus {
    #[serde(flatten)]
    files: FilesStatus,
    /// The languages it hears, as BCP 47 tags.
    languages: Vec<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SpeechPack {
    pub fn new(data_dir: Option<&Path>, files: Option<Files>) -> Self {
        Self {
            files: ModelFiles::new("the speech pack", SPEECH_PACK, "qwen3-asr", data_dir, files),
            engine: Mutex::default(),
            #[cfg(feature = "e2e")]
            scripted: None,
        }
    }

    #[cfg(feature = "e2e")]
    pub fn scripted(scripted: Scripted) -> Self {
        let installed = Arc::new(scripted.installed);
        Self {
            files: ModelFiles::scripted("the speech pack", SPEECH_PACK, 700_000_000, installed),
            engine: Mutex::default(),
            scripted: Some((scripted.microphone, scripted.transcribe)),
        }
    }

    pub fn installed(&self) -> bool {
        self.files.installed()
    }

    pub fn status(&self) -> PackStatus {
        PackStatus {
            files: self.files.status(),
            languages: languages(),
        }
    }

    /// What turns audio into text, when the pack is here.
    fn transcribe(&self) -> Option<Transcribe> {
        #[cfg(feature = "e2e")]
        if let Some((_, transcribe)) = &self.scripted {
            return self.installed().then(|| Arc::clone(transcribe));
        }
        let engine = self.engine(true)?;
        Some(Arc::new(move |audio| engine.transcribe(audio)))
    }

    pub(crate) fn call_recognizer(&self, language: &str) -> Option<Arc<pr3_llamacpp::Transcriber>> {
        if !hears(language) {
            return None;
        }
        // Reuse dictation's engine if present. Otherwise only the call holds
        // the extra model, so hanging up releases its weights.
        self.engine(false)?.recognizer().ok()
    }

    fn engine(&self, cache: bool) -> Option<Arc<Engine>> {
        // Removal holds this lock until the files count as gone.
        let mut engine = lock(&self.engine);
        let (model, projector) = self.files.paths()?;
        if let Some(current) = &*engine
            && current.model == model
            && current.projector == projector
        {
            return Some(Arc::clone(current));
        }
        let new = Arc::new(Engine {
            model,
            projector,
            loaded: Mutex::default(),
        });
        if cache {
            *engine = Some(Arc::clone(&new));
        }
        Some(new)
    }

    fn microphone(&self, app: &AppHandle) -> Option<Arc<dyn Microphone>> {
        #[cfg(feature = "e2e")]
        if let Some((microphone, _)) = &self.scripted {
            return Some(Arc::clone(microphone));
        }
        #[cfg(target_os = "android")]
        {
            let plugin = app.try_state::<crate::android_speech::SpeechHandle>()?;
            Some(Arc::new(crate::android_speech::AndroidMicrophone::new(
                &plugin.0,
            )))
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = app;
            pr3_speech::platform_microphone()
        }
    }

    /// A recognizer for `locale`, a BCP 47 tag, when the pack is here and hears it.
    pub fn recognizer(&self, app: &AppHandle, locale: &str) -> Option<Box<dyn Recognizer>> {
        if !hears(locale) {
            return None;
        }
        let transcribe = self.transcribe()?;
        let microphone = self.microphone(app)?;
        Some(Box::new(PackRecognizer::new(
            locale, microphone, transcribe,
        )))
    }

    /// Starts downloading the pack in the background, the model and then its projector.
    /// When both are here, the language in use switches to the pack if only it hears it.
    pub fn download(&self, app: &AppHandle) -> Result<(), String> {
        self.files.download(app, crate::speech::reopen)
    }

    /// Stops the download; what arrived stays, so it resumes later.
    pub fn cancel(&self) {
        self.files.cancel();
    }

    /// Removes the pack, and any unfinished download of it. The language in use goes
    /// back to the device's recognizer, or to none.
    pub fn remove(&self, app: &AppHandle) -> Result<(), String> {
        // The engine is let go first, as a file still open cannot be deleted on Windows,
        // and its lock held until the files count as gone, even while a download being
        // stopped still holds them, so nothing loads them meanwhile; the language is then
        // opened again without the pack. A model a recognizer still holds keeps its
        // memory until it lets go.
        let result = {
            let mut engine = lock(&self.engine);
            *engine = None;
            self.files.remove()
        };
        crate::speech::reopen(app);
        result
    }
}

#[tauri::command]
pub fn speech_pack_status(pack: tauri::State<'_, SpeechPack>) -> PackStatus {
    pack.status()
}

#[tauri::command]
pub fn download_speech_pack(
    app: AppHandle,
    pack: tauri::State<'_, SpeechPack>,
) -> Result<(), String> {
    pack.download(&app)
}

#[tauri::command]
pub fn cancel_speech_pack(pack: tauri::State<'_, SpeechPack>) {
    pack.cancel();
}

/// Removes the pack; it waits for a voice note that uses it to end, so it runs off the
/// main thread.
#[tauri::command]
pub async fn remove_speech_pack(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<SpeechPack>().remove(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use std::time::Duration;

    #[test]
    fn the_pack_hears_persian_and_arabic_in_any_region() {
        for tag in ["fa", "fa-IR", "ar", "ar-SA", "ar_EG", "en-US", "FA-AF"] {
            assert!(hears(tag), "{tag}");
        }
        for tag in ["he-IL", "ur", "sw", ""] {
            assert!(!hears(tag), "{tag}");
        }
    }

    #[test]
    fn the_pack_lists_the_languages_it_hears() {
        let files = crate::config::Config::built_in().unwrap().speech;
        let dir = std::env::temp_dir().join(format!("pr3-pack-{}", std::process::id()));
        let status = SpeechPack::new(Some(&dir), files).status();
        assert!(status.files.offered);
        assert!(status.languages.iter().any(|t| t == "fa"));
    }

    /// Plays `audio` in 100 ms chunks as fast as it is read, then quiet.
    #[cfg(target_os = "macos")]
    struct Played(Mutex<std::collections::VecDeque<Vec<f32>>>);

    #[cfg(target_os = "macos")]
    impl Microphone for Played {
        fn start(&self) -> Result<(), SpeechError> {
            Ok(())
        }
        fn read(&self, _timeout: Duration) -> Result<Vec<f32>, SpeechError> {
            let next = lock(&self.0).pop_front();
            Ok(next.unwrap_or_else(|| {
                std::thread::sleep(Duration::from_millis(5));
                vec![0.0; 1600]
            }))
        }
        fn stop(&self) {}
    }

    /// The pack's model behind its recognizer: two sentences the Mac's Arabic voice says,
    /// a pause between them, come back as one transcript.
    /// cargo test -p pr3-app --release speech_pack -- --ignored --nocapture
    /// PR3_ASR_DIR names the folder with the two GGUFs (default model/qwen3-asr).
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "needs the speech pack in model/qwen3-asr and the Mac's Arabic voice"]
    fn the_model_hears_sentences_cut_at_a_pause() {
        let files = crate::config::Config::built_in().unwrap().speech.unwrap();
        let dir = std::env::var_os("PR3_ASR_DIR").map_or_else(
            || crate::llama::repo_models().join("qwen3-asr"),
            PathBuf::from,
        );
        let engine = Arc::new(Engine {
            model: dir.join(&files.model.file),
            projector: dir.join(&files.projector.file),
            loaded: Mutex::default(),
        });
        let said = |text: &str| {
            let path = std::env::temp_dir().join(format!("pr3-pack-{}.raw", std::process::id()));
            let status = std::process::Command::new("say")
                .args([
                    "-v",
                    "Majed",
                    "--file-format=WAVE",
                    "--data-format=LEF32@16000",
                    "-o",
                ])
                .arg(&path)
                .arg(text)
                .status()
                .unwrap();
            assert!(status.success());
            let wav = std::fs::read(&path).unwrap();
            let _ = std::fs::remove_file(&path);
            let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
            wav[data..]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect::<Vec<f32>>()
        };
        let mut audio = said("أريد أن أحجز موعدا مع الطبيب.");
        audio.extend(vec![0.0; 16_000]);
        audio.extend(said("شكرا جزيلا."));
        let chunks = audio.chunks(1600).map(<[f32]>::to_vec).collect();
        let transcribe: Transcribe = {
            let engine = Arc::clone(&engine);
            Arc::new(move |audio| engine.transcribe(audio))
        };
        let pack = PackRecognizer::new("ar", Arc::new(Played(Mutex::new(chunks))), transcribe);
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&heard);
        let started = Instant::now();
        pack.start(Box::new(move |event| {
            if let pr3_speech::Heard::Partial(text) = event {
                let mut heard = lock(&sink);
                if heard.last().is_none_or(|last| last != text) {
                    heard.push(text.to_string());
                }
            }
        }))
        .unwrap();
        while !lock(&heard).last().is_some_and(|t| t.contains("شكر")) {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "{:?}",
                lock(&heard)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let text = pack.stop().unwrap();
        println!(
            "in {:.1} s: {text}\npartials: {:?}",
            started.elapsed().as_secs_f64(),
            lock(&heard)
        );
        assert!(text.contains("موعد") && text.contains("شكر"), "{text}");
    }
}
