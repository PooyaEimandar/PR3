//! A speech model that comes as two files, the model and its audio projector, downloaded
//! only when the user asks in Settings, under Voice: PR3's speech pack (`speech_pack`)
//! and its call model (`voice_call`). Like a model, each file comes from its pinned
//! repository and revision, is kept only if its size and SHA-256 match, resumes when
//! interrupted, and on a phone downloads only on Wi-Fi unless the user allows mobile
//! data. Both live beside the models in the data folder's `model/`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::config::{ModelEntry, SpeechPack as Files};
use crate::models::{self, DownloadError, Models};
use crate::network;

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A download in progress, or one that failed.
#[derive(Default)]
struct Download {
    bytes: u64,
    running: bool,
    waiting: bool,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
}

/// The two files, and their download.
pub struct ModelFiles {
    /// What they are, in messages: "the speech pack".
    name: &'static str,
    /// The event the UI follows a download by.
    event: &'static str,
    /// Debug builds also find them in the repository's `model/<folder>/`.
    #[cfg(debug_assertions)]
    folder: &'static str,
    /// The data folder's `model/`.
    dir: Option<PathBuf>,
    files: Option<Files>,
    download: Arc<Mutex<Option<Download>>>,
    #[cfg(feature = "e2e")]
    scripted: Option<Scripted>,
}

/// The e2e build's stand-in: files of `size` that "download" at once.
#[cfg(feature = "e2e")]
struct Scripted {
    partial: Arc<std::sync::atomic::AtomicU64>,
    size: u64,
    installed: Arc<AtomicBool>,
}

/// The files, for Settings.
#[derive(Serialize)]
pub struct FilesStatus {
    /// The configuration names them, so they can be had here.
    pub offered: bool,
    pub installed: bool,
    /// Both files together, in bytes.
    pub size: u64,
    /// Downloading, and whether it waits for Wi-Fi; the bytes here so far, of a
    /// download under way or one stopped, which resumes.
    pub downloading: bool,
    pub bytes: u64,
    pub waiting: bool,
    pub error: Option<String>,
}

#[derive(Clone, Serialize)]
struct Progress {
    bytes: u64,
    size: u64,
    done: bool,
    waiting: bool,
    error: Option<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ModelFiles {
    pub fn new(
        name: &'static str,
        event: &'static str,
        folder: &'static str,
        data_dir: Option<&Path>,
        files: Option<Files>,
    ) -> Self {
        #[cfg(not(debug_assertions))]
        let _ = folder;
        Self {
            name,
            event,
            #[cfg(debug_assertions)]
            folder,
            dir: data_dir.map(|d| d.join("model")),
            files,
            download: Arc::default(),
            #[cfg(feature = "e2e")]
            scripted: None,
        }
    }

    /// Files of `size` that are here once `installed` is set, and "download" at once.
    #[cfg(feature = "e2e")]
    pub fn scripted(
        name: &'static str,
        event: &'static str,
        size: u64,
        installed: Arc<AtomicBool>,
    ) -> Self {
        Self {
            scripted: Some(Scripted {
                size,
                installed,
                partial: Arc::default(),
            }),
            ..Self::new(name, event, "", None, None)
        }
    }

    fn size(&self) -> u64 {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return scripted.size;
        }
        self.files
            .as_ref()
            .map_or(0, |f| f.model.size + f.projector.size)
    }

    /// Where a file is, downloaded or, in debug builds, in the repository's `model/`.
    fn locate(&self, entry: &ModelEntry) -> Option<PathBuf> {
        let downloaded = self.dir.as_ref().map(|d| d.join(&entry.file));
        if let Some(path) = downloaded.filter(|p| p.is_file()) {
            return Some(path);
        }
        #[cfg(debug_assertions)]
        {
            let path = crate::llama::repo_models()
                .join(self.folder)
                .join(&entry.file);
            if path.is_file() {
                return Some(path);
            }
        }
        None
    }

    /// The bytes downloaded so far: whole files and partial ones.
    fn held(&self) -> u64 {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return scripted.partial.load(Ordering::Relaxed);
        }
        let (Some(files), Some(dir)) = (&self.files, &self.dir) else {
            return 0;
        };
        [&files.model, &files.projector]
            .into_iter()
            .map(|entry| {
                let dest = dir.join(&entry.file);
                if dest.is_file() {
                    entry.size
                } else {
                    std::fs::metadata(models::partial_path(&dest, &entry.sha256))
                        .map_or(0, |m| m.len())
                }
            })
            .sum()
    }

    /// The model and its projector, when both are here.
    pub fn paths(&self) -> Option<(PathBuf, PathBuf)> {
        let files = self.files.as_ref()?;
        Some((self.locate(&files.model)?, self.locate(&files.projector)?))
    }

    pub fn installed(&self) -> bool {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return scripted.installed.load(Ordering::SeqCst);
        }
        self.paths().is_some()
    }

    pub fn status(&self) -> FilesStatus {
        let size = self.size();
        let installed = self.installed();
        let download = lock(&self.download);
        let downloading = download.as_ref().is_some_and(|d| d.running);
        FilesStatus {
            offered: size > 0,
            installed,
            size,
            downloading,
            bytes: match download.as_ref() {
                Some(d) if downloading => d.bytes,
                _ if installed => size,
                _ => self.held(),
            },
            waiting: download.as_ref().is_some_and(|d| d.waiting),
            error: download.as_ref().and_then(|d| d.error.clone()),
        }
    }

    /// Starts downloading in the background, the model and then its projector, and
    /// calls `arrived` once both are here.
    pub fn download(
        &self,
        app: &AppHandle,
        arrived: impl FnOnce(&AppHandle) + Send + 'static,
    ) -> Result<(), String> {
        let name = self.name;
        if self.installed() {
            return Err(format!("{name} is already here"));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut download = lock(&self.download);
            if download.as_ref().is_some_and(|d| d.running) {
                return Err(format!("{name} is already downloading"));
            }
            *download = Some(Download {
                running: true,
                cancel: Arc::clone(&cancel),
                ..Download::default()
            });
        }
        let ended = Ended {
            name,
            event: self.event,
            size: self.size(),
            download: Arc::clone(&self.download),
        };
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            let (handle, installed) = (app.clone(), Arc::clone(&scripted.installed));
            let partial = Arc::clone(&scripted.partial);
            std::thread::spawn(move || {
                let result = scripted_download(&handle, &ended, &cancel, &installed, &partial);
                if ended.finish(&handle, result) {
                    arrived(&handle);
                }
            });
            return Ok(());
        }
        let Some(files) = self.files.clone() else {
            *lock(&self.download) = None;
            return Err(format!(
                "this configuration has no {}",
                name.trim_start_matches("the ")
            ));
        };
        let Some(dir) = self.dir.clone() else {
            *lock(&self.download) = None;
            return Err("this device has no data folder".to_string());
        };
        let handle = app.clone();
        std::thread::spawn(move || {
            let result = fetch(&handle, &ended, &dir, &files, &cancel);
            if ended.finish(&handle, result) {
                arrived(&handle);
            }
        });
        Ok(())
    }

    /// Stops the download; what arrived stays, so it resumes later.
    pub fn cancel(&self) {
        if let Some(d) = lock(&self.download).as_ref() {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Deletes both files, and any unfinished download of them. Whatever holds the
    /// model lets go of it first.
    pub fn remove(&self) -> Result<(), String> {
        self.cancel();
        *lock(&self.download) = None;
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            scripted.installed.store(false, Ordering::SeqCst);
            scripted.partial.store(0, Ordering::Relaxed);
            return Ok(());
        }
        let (Some(files), Some(dir)) = (&self.files, &self.dir) else {
            return Ok(());
        };
        let mut problem = None;
        for entry in [&files.model, &files.projector] {
            let path = dir.join(&entry.file);
            for path in [models::partial_path(&path, &entry.sha256), path] {
                match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        problem = Some(format!("could not delete {}: {e}", path.display()));
                    }
                    _ => {}
                }
            }
        }
        problem.map_or(Ok(()), Err)
    }
}

/// What a download's thread reports to.
struct Ended {
    name: &'static str,
    event: &'static str,
    size: u64,
    download: Arc<Mutex<Option<Download>>>,
}

impl Ended {
    fn emit(&self, app: &AppHandle, progress: Progress) {
        let _ = app.emit(self.event, progress);
    }

    /// Records how the download ended; true when both files are here.
    fn finish(&self, app: &AppHandle, result: Result<(), DownloadError>) -> bool {
        let error = match &result {
            Ok(()) | Err(DownloadError::Cancelled) => None,
            Err(e) => Some(e.to_string()),
        };
        {
            let mut download = lock(&self.download);
            match &error {
                Some(e) => {
                    eprintln!("PR3: downloading {}: {e}", self.name);
                    if let Some(d) = download.as_mut() {
                        d.running = false;
                        d.error = Some(e.clone());
                    }
                }
                None => *download = None,
            }
        }
        self.emit(
            app,
            Progress {
                bytes: 0,
                size: self.size,
                done: true,
                waiting: false,
                error,
            },
        );
        result.is_ok()
    }
}

/// Downloads both files in turn, reporting their bytes together.
fn fetch(
    app: &AppHandle,
    ended: &Ended,
    dir: &Path,
    files: &Files,
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    std::fs::create_dir_all(dir)?;
    let size = files.model.size + files.projector.size;
    let costly =
        || network::PHONE && !app.state::<Models>().mobile_data_allowed() && network::metered(app);
    let mut before = 0;
    for entry in [&files.model, &files.projector] {
        let dest = dir.join(&entry.file);
        if !dest.is_file() {
            let mut last = Instant::now() - PROGRESS_EVERY;
            models::download_when_free(
                &models::agent(),
                &entry.url(),
                &dest,
                entry.size,
                &entry.sha256,
                cancel,
                &costly,
                &mut |waiting| {
                    let bytes = lock(&ended.download).as_mut().map_or(0, |d| {
                        d.waiting = waiting;
                        d.bytes
                    });
                    ended.emit(
                        app,
                        Progress {
                            bytes,
                            size,
                            done: false,
                            waiting,
                            error: None,
                        },
                    );
                },
                &mut |bytes| {
                    let bytes = before + bytes;
                    if let Some(d) = lock(&ended.download).as_mut() {
                        d.bytes = bytes;
                    }
                    if last.elapsed() >= PROGRESS_EVERY {
                        last = Instant::now();
                        ended.emit(
                            app,
                            Progress {
                                bytes,
                                size,
                                done: false,
                                waiting: false,
                                error: None,
                            },
                        );
                    }
                },
            )?;
            eprintln!("PR3: downloaded and verified {}", dest.display());
        }
        before += entry.size;
    }
    Ok(())
}

#[cfg(feature = "e2e")]
fn scripted_download(
    app: &AppHandle,
    ended: &Ended,
    cancel: &AtomicBool,
    installed: &AtomicBool,
    partial: &std::sync::atomic::AtomicU64,
) -> Result<(), DownloadError> {
    let size = ended.size;
    for step in 1..=4 {
        let bytes = size * step / 4;
        if bytes <= partial.load(Ordering::Relaxed) {
            continue;
        }
        std::thread::sleep(Duration::from_millis(150));
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        partial.store(bytes, Ordering::Relaxed);
        if let Some(d) = lock(&ended.download).as_mut() {
            d.bytes = bytes;
        }
        ended.emit(
            app,
            Progress {
                bytes,
                size,
                done: false,
                waiting: false,
                error: None,
            },
        );
    }
    installed.store(true, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarding_a_stopped_download_releases_partial_and_completed_files() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-discard-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let first = model.join(&files.model.file);
        let partial =
            models::partial_path(&model.join(&files.projector.file), &files.projector.sha256);
        std::fs::write(&first, b"model").unwrap();
        std::fs::write(&partial, b"partial").unwrap();
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), Some(files));
        assert!(pack.status().bytes > 0 && !pack.installed());
        pack.remove().unwrap();
        assert_eq!(pack.status().bytes, 0);
        assert!(!first.exists() && !partial.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_not_here_are_offered_and_not_installed() {
        let config = crate::config::Config::built_in().unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-files-{}", std::process::id()));
        for (files, size) in [
            (config.speech, 484_216_288 + 214_392_608),
            (config.call, 1_099_630_080 + 506_842_528),
        ] {
            // A folder no debug build has, so nothing is found in the repository.
            let here = ModelFiles::new("the files", "files", "none", Some(&dir), files);
            let status = here.status();
            assert!(status.offered && !status.installed && !status.downloading);
            assert_eq!(status.size, size);
            assert_eq!(status.bytes, 0);
            assert!(here.paths().is_none());
        }
        let none = ModelFiles::new("the files", "files", "none", Some(&dir), None);
        assert!(!none.status().offered && !none.installed());
    }
}
