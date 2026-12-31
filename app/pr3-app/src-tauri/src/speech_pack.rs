//! PR3's speech pack (docs Sec. 4.3, "Speech, voice first"): small recognizers of a few
//! languages each (`pr3_speech::Transcriber`), so PR3 can listen in languages this
//! device's own recognizer does not hear, such as Persian and Arabic. A device has only
//! the files its user's languages need. They are downloaded only when the user asks, in
//! Settings under Language & Voice, like a model: from their pinned repository and revision, kept
//! only if their size and SHA-256 match, resumed when interrupted, and on a phone only on
//! Wi-Fi unless the user allows mobile data. They live beside the models in the data
//! folder's `model/`.
//!
//! Dictation prefers the device's recognizer. Calls hear with the pack in the languages
//! the configuration names, and otherwise with the call model. Audio stays on the device
//! and is not saved.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use pr3_speech::{Microphone, PackRecognizer, Recognizer, SpeechError, Transcribe, Transcriber};
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::config::{Pinned, SpeechPack as Pack};
use crate::model_files::{FilesStatus, ModelFiles, delete};

/// Event the UI listens to while the pack downloads.
const SPEECH_PACK: &str = "speech-pack";

/// The files of the pack before this one, 0.70 GB that nothing reads any more, by name
/// and SHA-256.
const RETIRED: [(&str, &str); 2] = [
    (
        "Qwen3-ASR-0.6B.Q4_K_M.gguf",
        "40d27969c614b4492f330baa41fcc8d00e25264aebbe3f16eaf5e4bd5af35cd5",
    ),
    (
        "Qwen3-ASR-0.6B.mmproj-Q8_0.gguf",
        "0138afe958883431cffc177cbb24b2ec2f2f56c2766d2cf7f02157d707b684ad",
    ),
];

/// The pack's model for one language, loaded on first use and kept while in use.
struct Engine {
    model: PathBuf,
    detector: PathBuf,
    /// The code the model's file knows the language by.
    language: String,
    loaded: Mutex<Option<Arc<Transcriber>>>,
}

impl Engine {
    fn transcriber(&self) -> Result<Arc<Transcriber>, SpeechError> {
        let mut loaded = lock(&self.loaded);
        if let Some(transcriber) = &*loaded {
            return Ok(Arc::clone(transcriber));
        }
        let started = Instant::now();
        let opened = Arc::new(Transcriber::open(
            &self.model,
            &self.detector,
            &self.language,
        )?);
        eprintln!(
            "PR3: speech pack loaded in {:.1} s",
            started.elapsed().as_secs_f64()
        );
        *loaded = Some(Arc::clone(&opened));
        Ok(opened)
    }
}

/// The pack's model, as a call hears with it.
struct CallEars(Arc<Transcriber>);

impl pr3_llamacpp::voice::Recognizer for CallEars {
    fn transcribe(&self, audio: &[f32]) -> Result<String, String> {
        self.0.transcribe(audio).map_err(|e| e.to_string())
    }
}

/// Stand-ins for the e2e build: a pack that "downloads" at once, a microphone that
/// plays a few seconds of sound, and a model that hears what the e2e folder says.
#[cfg(feature = "e2e")]
pub struct Scripted {
    pub microphone: Arc<dyn Microphone>,
    pub transcribe: Transcribe,
}

pub struct SpeechPack {
    pack: Option<Pack>,
    files: ModelFiles,
    engine: Mutex<Option<Arc<Engine>>>,
    #[cfg(feature = "e2e")]
    scripted: Option<Scripted>,
}

/// The pack, for Settings.
#[derive(Serialize)]
pub struct PackStatus {
    /// Of the files the user's languages need.
    #[serde(flatten)]
    files: FilesStatus,
    /// The languages it can hear, as BCP 47 tags, and those it hears now, whose files are
    /// here.
    languages: Vec<String>,
    hears: Vec<String>,
    /// The languages calls hear with it.
    calls: Vec<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SpeechPack {
    /// The pack `pack` configures, in the data folder. The files of the pack before it
    /// are deleted from there.
    pub fn new(data_dir: Option<&Path>, pack: Option<Pack>) -> Self {
        if let Some(dir) = data_dir
            && let Err(e) = delete(&dir.join("model"), RETIRED)
        {
            eprintln!("PR3: removing the former speech pack: {e}");
        }
        let files = pack.as_ref().map_or_else(Vec::new, Pack::files);
        Self {
            pack,
            files: ModelFiles::new("the speech pack", SPEECH_PACK, "tinyasr", data_dir, files),
            engine: Mutex::default(),
            #[cfg(feature = "e2e")]
            scripted: None,
        }
    }

    #[cfg(feature = "e2e")]
    pub fn scripted(pack: Pack, scripted: Scripted) -> Self {
        Self {
            files: ModelFiles::scripted("the speech pack", SPEECH_PACK, pack.files()),
            pack: Some(pack),
            engine: Mutex::default(),
            scripted: Some(scripted),
        }
    }

    /// The files `languages`, BCP 47 tags, and calls in `calls` need; tags the pack does
    /// not know need none.
    fn needed(&self, languages: &[String], calls: &[String]) -> Vec<Pinned> {
        let Some(pack) = &self.pack else {
            return Vec::new();
        };
        let mut files = Vec::new();
        let calls = calls.iter().filter(|tag| pack.in_calls(tag));
        for tag in languages.iter().chain(calls) {
            if let Some((file, _)) = pack.recognizer(tag)
                && !files.contains(&file)
            {
                files.push(file);
            }
        }
        // Last, so an unfinished download has nothing of use yet and reads as one.
        if !files.is_empty() {
            files.push(pack.detector());
        }
        files
    }

    /// The languages whose recognizers `wanted` takes, without the regions that only
    /// choose a way of speaking or writing them.
    fn languages(&self, wanted: impl Fn(&str) -> bool) -> Vec<String> {
        let recognizers = self.pack.iter().flat_map(|pack| &pack.recognizer);
        let mut tags: Vec<String> = recognizers
            .filter(|r| wanted(&r.file))
            .flat_map(|r| r.languages.keys())
            .filter(|tag| !tag.contains('-'))
            .cloned()
            .collect();
        tags.sort_unstable();
        tags
    }

    /// The languages it can hear.
    pub fn known(&self) -> Vec<String> {
        self.languages(|_| true)
    }

    /// The languages heard now: those whose files are here.
    pub fn hears(&self) -> Vec<String> {
        let Some(pack) = &self.pack else {
            return Vec::new();
        };
        if self.files.path(&pack.detector()).is_none() {
            return Vec::new();
        }
        let here: Vec<&Pinned> = self
            .files
            .all()
            .iter()
            .filter(|file| self.files.path(file).is_some())
            .collect();
        self.languages(|name| here.iter().any(|file| file.file == name))
    }

    /// The pack as Settings shows it, for what `languages` and calls in `calls` need.
    pub fn status(&self, languages: &[String], calls: &[String]) -> PackStatus {
        PackStatus {
            files: self.files.status(&self.needed(languages, calls)),
            languages: self.known(),
            hears: self.hears(),
            calls: self
                .pack
                .as_ref()
                .map_or_else(Vec::new, |p| p.calls.clone()),
        }
    }

    /// The engine for `tag`, when its files are here. `keep` keeps it for the next time.
    fn engine(&self, tag: &str, keep: bool) -> Option<Arc<Engine>> {
        // Removal holds this lock until the files count as gone.
        let mut engine = lock(&self.engine);
        let pack = self.pack.as_ref()?;
        let (file, language) = pack.recognizer(tag)?;
        let model = self.files.path(&file)?;
        let detector = self.files.path(&pack.detector())?;
        if let Some(current) = &*engine
            && current.model == model
            && current.detector == detector
            && current.language == language
        {
            return Some(Arc::clone(current));
        }
        let new = Arc::new(Engine {
            model,
            detector,
            language: language.to_string(),
            loaded: Mutex::default(),
        });
        if keep {
            *engine = Some(Arc::clone(&new));
        }
        Some(new)
    }

    /// What turns audio in `tag` into text, when its files are here.
    fn transcribe(&self, tag: &str) -> Option<Transcribe> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            let needed = self.needed(&[tag.to_string()], &[]);
            return self
                .files
                .has(&needed)
                .then(|| Arc::clone(&scripted.transcribe));
        }
        let engine = self.engine(tag, true)?;
        Some(Arc::new(move |audio| {
            engine.transcriber()?.transcribe(&audio)
        }))
    }

    /// What a call in `tag` hears with, where the configuration has it hear with the pack
    /// and its files are here.
    pub(crate) fn call_recognizer(
        &self,
        tag: &str,
    ) -> Option<Arc<dyn pr3_llamacpp::voice::Recognizer>> {
        // The scripted talker supplies its own transcript, including after
        // a language switch. Its simulated downloads have no model files.
        #[cfg(feature = "e2e")]
        if self.scripted.is_some() {
            return None;
        }
        if !self.pack.as_ref()?.in_calls(tag) {
            return None;
        }
        // Reuse dictation's engine if present. Otherwise only the call holds the model,
        // so hanging up releases its memory.
        match self.engine(tag, false)?.transcriber() {
            Ok(transcriber) => Some(Arc::new(CallEars(transcriber))),
            Err(e) => {
                eprintln!("PR3: the call hears without the speech pack: {e}");
                None
            }
        }
    }

    fn microphone(&self, app: &AppHandle) -> Option<Arc<dyn Microphone>> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return Some(Arc::clone(&scripted.microphone));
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

    /// A recognizer for `locale`, a BCP 47 tag, when the pack hears it here.
    pub fn recognizer(&self, app: &AppHandle, locale: &str) -> Option<Box<dyn Recognizer>> {
        let transcribe = self.transcribe(locale)?;
        let microphone = self.microphone(app)?;
        Some(Box::new(PackRecognizer::new(
            locale, microphone, transcribe,
        )))
    }

    /// Starts downloading what `languages` and calls in `calls` need in the background.
    /// Once it is here, the language in use switches to the pack if only it hears it.
    pub fn download(
        &self,
        app: &AppHandle,
        languages: &[String],
        calls: &[String],
    ) -> Result<(), String> {
        let needed = self.needed(languages, calls);
        self.files.download(app, &needed, crate::speech::reopen)
    }

    /// Stops the download; what arrived stays, so it resumes later.
    pub fn cancel(&self) {
        self.files.cancel();
    }

    /// Removes the pack, every language of it, and any unfinished download of it. The
    /// language in use goes back to the device's recognizer, or to none.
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
pub fn speech_pack_status(
    pack: tauri::State<'_, SpeechPack>,
    languages: Vec<String>,
    calls: Vec<String>,
) -> PackStatus {
    pack.status(&languages, &calls)
}

#[tauri::command]
pub fn download_speech_pack(
    app: AppHandle,
    pack: tauri::State<'_, SpeechPack>,
    languages: Vec<String>,
    calls: Vec<String>,
) -> Result<(), String> {
    pack.download(&app, &languages, &calls)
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

    fn built_in(dir: &Path) -> SpeechPack {
        let pack = crate::config::Config::built_in().unwrap().speech_pack;
        SpeechPack::new(Some(dir), pack)
    }

    fn tags(tags: &[&str]) -> Vec<String> {
        tags.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_device_needs_only_its_languages_files() {
        let dir = std::env::temp_dir().join(format!("pr3-pack-{}", std::process::id()));
        let pack = built_in(&dir);
        let names = |languages: &[&str], calls: &[&str]| {
            let files = pack.needed(&tags(languages), &tags(calls));
            files.into_iter().map(|f| f.file).collect::<Vec<_>>()
        };
        let detector = "silero_vad.onnx.gz";
        assert_eq!(names(&["fa-IR"], &[]), ["fa.tzf.gz", detector]);
        // Two languages of one file, and a language no recognizer hears.
        assert_eq!(
            names(&["fr", "de-DE", "sw"], &[]),
            ["fr-de.tzf.gz", detector]
        );
        // Calls need a file only where they hear with the pack.
        assert_eq!(names(&[], &["ar", "en-GB"]), ["ar.tzf.gz", detector]);
        assert_eq!(names(&["ar"], &["ar-EG"]), ["ar.tzf.gz", detector]);
        assert!(names(&[], &["en-GB"]).is_empty() && names(&["sw"], &[]).is_empty());
        let status = pack.status(&tags(&["fa"]), &[]);
        assert!(status.calls.iter().any(|t| t == "ar") && !status.calls.iter().any(|t| t == "en"));
        assert!(status.files.offered);
        assert!(status.languages.iter().any(|t| t == "fa"));
        assert!(status.languages.iter().all(|t| !t.contains('-')));
        assert!(SpeechPack::new(Some(&dir), None).hears().is_empty());
    }

    #[test]
    fn the_former_pack_is_deleted_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("pr3-retired-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let (name, sha256) = RETIRED[1];
        let gone = [
            model.join(RETIRED[0].0),
            crate::models::partial_path(&model.join(name), sha256),
        ];
        let kept = model.join("Qwen3.5-4B-Q4_K_M.gguf");
        for file in gone.iter().chain([&kept]) {
            std::fs::write(file, b"model").unwrap();
        }
        let _ = built_in(&dir);
        assert!(gone.iter().all(|file| !file.exists()) && kept.exists());
        std::fs::remove_dir_all(dir).unwrap();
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
    /// script/fetch-model.sh speech ar
    /// cargo test -p pr3-app --release speech_pack -- --ignored --nocapture
    /// PR3_ASR_DIR names the folder with the files (default model/tinyasr).
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "needs the Arabic recognizer in model/tinyasr and the Mac's Arabic voice"]
    fn the_model_hears_sentences_cut_at_a_pause() {
        let pack = crate::config::Config::built_in().unwrap().speech_pack;
        let pack = pack.unwrap();
        let (file, language) = pack.recognizer("ar").unwrap();
        let dir = std::env::var_os("PR3_ASR_DIR").map_or_else(
            || crate::llama::repo_models().join("tinyasr"),
            PathBuf::from,
        );
        let engine = Arc::new(Engine {
            model: dir.join(&file.file),
            detector: dir.join(&pack.detector.file),
            language: language.to_string(),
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
            Arc::new(move |audio| engine.transcriber()?.transcribe(&audio))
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
