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

/// The files' download and removal, under one lock.
#[derive(Default)]
struct State {
    download: Option<Download>,
    /// A download's thread is running. Stopped, it may still be hashing or writing, so
    /// it is the one to delete the files of a removal asked meanwhile, once it is done.
    worker: bool,
    /// A removal waits for that thread to end; until then the files count as gone and no
    /// download starts.
    removing: bool,
    /// Why the files a removal left to that thread could not all be deleted.
    remove_error: Option<String>,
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
    state: Arc<Mutex<State>>,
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
    /// A removal waits for the download it stopped to end.
    pub removing: bool,
    /// Why a removal left files behind; Remove tries again.
    pub remove_error: Option<String>,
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
            state: Arc::default(),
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
        if lock(&self.state).removing {
            return None;
        }
        self.found()
    }

    /// Where both files are, whether or not a removal is under way.
    fn found(&self) -> Option<(PathBuf, PathBuf)> {
        let files = self.files.as_ref()?;
        Some((self.locate(&files.model)?, self.locate(&files.projector)?))
    }

    pub fn installed(&self) -> bool {
        self.here(&lock(&self.state))
    }

    /// Whether both files are here, as `state` has it: one being removed is not.
    fn here(&self, state: &State) -> bool {
        if state.removing {
            return false;
        }
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return scripted.installed.load(Ordering::SeqCst);
        }
        self.found().is_some()
    }

    pub fn status(&self) -> FilesStatus {
        let size = self.size();
        // Read together, under the lock a removal takes, so never installed and removing.
        let state = lock(&self.state);
        let installed = self.here(&state);
        // Removed, as far as Settings is concerned, from the moment it is asked.
        let download = state.download.as_ref().filter(|_| !state.removing);
        let downloading = download.is_some_and(|d| d.running);
        FilesStatus {
            offered: size > 0,
            installed,
            size,
            downloading,
            bytes: match download {
                Some(d) if downloading => d.bytes,
                _ if state.removing => 0,
                _ if installed => size,
                _ => self.held(),
            },
            waiting: download.is_some_and(|d| d.waiting),
            error: download.and_then(|d| d.error.clone()),
            removing: state.removing,
            remove_error: state.remove_error.clone(),
        }
    }

    /// Starts downloading in the background, the model and then its projector, and
    /// calls `arrived` once both are here.
    pub fn download(
        &self,
        app: &AppHandle,
        arrived: impl FnOnce(&AppHandle) + Send + 'static,
    ) -> Result<(), String> {
        if self.installed() {
            return Err(format!("{} is already here", self.name));
        }
        let job = self.job()?;
        let cancel = self.claim()?;
        let ended = self.ended();
        let handle = app.clone();
        std::thread::spawn(move || {
            // Settled even if it panics, or a removal would wait for it for ever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run(&handle, &ended, &cancel)
            }))
            .unwrap_or_else(|_| Err(DownloadError::Http("the download stopped".into())));
            let settled = ended.settle(result);
            ended.emit(
                &handle,
                Progress {
                    bytes: 0,
                    size: ended.size,
                    done: true,
                    waiting: false,
                    error: settled.error,
                },
            );
            if settled.arrived {
                arrived(&handle);
            }
        });
        Ok(())
    }

    /// Marks a download as started, unless one is, or a removal waits for one to end;
    /// the flag that stops it.
    fn claim(&self) -> Result<Arc<AtomicBool>, String> {
        let mut state = lock(&self.state);
        if state.removing {
            return Err(format!(
                "{} is still being removed; try again in a moment",
                self.name
            ));
        }
        if state.worker {
            return Err(format!("{} is already downloading", self.name));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        state.worker = true;
        state.remove_error = None;
        state.download = Some(Download {
            running: true,
            cancel: Arc::clone(&cancel),
            ..Download::default()
        });
        Ok(cancel)
    }

    /// What a download's thread reports to.
    fn ended(&self) -> Ended {
        Ended {
            name: self.name,
            event: self.event,
            size: self.size(),
            state: Arc::clone(&self.state),
            stored: self.stored(),
        }
    }

    fn stored(&self) -> Stored {
        Stored {
            files: self.files.clone().zip(self.dir.clone()),
            #[cfg(feature = "e2e")]
            scripted: self
                .scripted
                .as_ref()
                .map(|s| (Arc::clone(&s.installed), Arc::clone(&s.partial))),
        }
    }

    /// What a download runs, or why there is none.
    fn job(&self) -> Result<Job, String> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return Ok(Job::Scripted(
                Arc::clone(&scripted.installed),
                Arc::clone(&scripted.partial),
            ));
        }
        let Some(files) = self.files.clone() else {
            return Err(format!(
                "this configuration has no {}",
                self.name.trim_start_matches("the ")
            ));
        };
        let Some(dir) = self.dir.clone() else {
            return Err("this device has no data folder".to_string());
        };
        Ok(Job::Fetch(dir, Box::new(files)))
    }

    /// Stops the download; what arrived stays, so it resumes later.
    pub fn cancel(&self) {
        if let Some(d) = lock(&self.state).download.as_ref() {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Deletes both files, and any unfinished download of them; whatever holds the model
    /// lets go of it first. A download under way is stopped; what can be deleted goes at
    /// once, so the app closing meanwhile keeps nothing, and as it may still be writing,
    /// its own thread deletes what is left once it ends and tells Settings, without
    /// anyone waiting on a stalled network. Until then the files count as gone, so what
    /// opens them again does without, and no download starts.
    pub fn remove(&self) -> Result<(), String> {
        let mut state = lock(&self.state);
        state.remove_error = None;
        if state.worker {
            state.removing = true;
            if let Some(d) = state.download.as_ref() {
                d.cancel.store(true, Ordering::Relaxed);
            }
            // A file still open may not go, as on Windows; it is deleted again, and any
            // failure reported, once the download ends.
            let _ = self.stored().delete();
            return Ok(());
        }
        state.download = None;
        let deleted = self.stored().delete();
        state.remove_error = deleted.as_ref().err().cloned();
        deleted
    }
}

/// What a download's thread runs.
enum Job {
    Fetch(PathBuf, Box<Files>),
    #[cfg(feature = "e2e")]
    Scripted(Arc<AtomicBool>, Arc<std::sync::atomic::AtomicU64>),
}

impl Job {
    fn run(
        &self,
        app: &AppHandle,
        ended: &Ended,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        match self {
            Self::Fetch(dir, files) => fetch(app, ended, dir, files, cancel),
            #[cfg(feature = "e2e")]
            Self::Scripted(installed, partial) => {
                scripted_download(app, ended, cancel, installed, partial)
            }
        }
    }
}

/// Where the files are kept, to delete them.
struct Stored {
    files: Option<(Files, PathBuf)>,
    #[cfg(feature = "e2e")]
    scripted: Option<(Arc<AtomicBool>, Arc<std::sync::atomic::AtomicU64>)>,
}

impl Stored {
    fn delete(&self) -> Result<(), String> {
        #[cfg(feature = "e2e")]
        if let Some((installed, partial)) = &self.scripted {
            installed.store(false, Ordering::SeqCst);
            partial.store(0, Ordering::Relaxed);
            return Ok(());
        }
        let Some((files, dir)) = &self.files else {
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

/// How a download's thread ended, and what it does next.
struct Settled {
    /// For Settings: why it failed, or why its files could not be removed.
    error: Option<String>,
    /// Both files are here, and no removal was asked.
    arrived: bool,
}

/// What a download's thread reports to.
struct Ended {
    name: &'static str,
    event: &'static str,
    size: u64,
    state: Arc<Mutex<State>>,
    stored: Stored,
}

impl Ended {
    /// Sends Settings how the download goes; once a removal is asked, only how it
    /// ended, so it is not shown as downloading again. Checked and sent under the lock
    /// a removal takes, so none slips in after it.
    fn emit(&self, app: &AppHandle, progress: Progress) {
        let state = lock(&self.state);
        if progress.done || !state.removing {
            let _ = app.emit(self.event, progress);
        }
    }

    /// Records how the download ended; with a removal asked meanwhile, deletes the files
    /// first, under the lock, so no new download can start before they are gone.
    fn settle(&self, result: Result<(), DownloadError>) -> Settled {
        let mut state = lock(&self.state);
        state.worker = false;
        if state.removing {
            let deleted = self.stored.delete();
            state.removing = false;
            state.download = None;
            state.remove_error = deleted.as_ref().err().cloned();
            if let Err(e) = &deleted {
                eprintln!("PR3: removing {}: {e}", self.name);
            }
            return Settled {
                error: deleted.err(),
                arrived: false,
            };
        }
        let error = match &result {
            Ok(()) | Err(DownloadError::Cancelled) => None,
            Err(e) => Some(e.to_string()),
        };
        match &error {
            Some(e) => {
                eprintln!("PR3: downloading {}: {e}", self.name);
                if let Some(d) = state.download.as_mut() {
                    d.running = false;
                    d.error = Some(e.clone());
                }
            }
            None => state.download = None,
        }
        Settled {
            error,
            arrived: result.is_ok(),
        }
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
        // Stopped as the model arrived: the projector is not started.
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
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
                    let bytes = lock(&ended.state).download.as_mut().map_or(0, |d| {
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
                    if let Some(d) = lock(&ended.state).download.as_mut() {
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
        if let Some(d) = lock(&ended.state).download.as_mut() {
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
    fn a_removal_during_a_download_deletes_at_once_and_again_when_it_ends() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-remove-busy-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let whole = model.join(&files.model.file);
        let partial =
            models::partial_path(&model.join(&files.projector.file), &files.projector.sha256);
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), Some(files));
        let cancel = pack.claim().unwrap();
        let ended = pack.ended();
        std::fs::write(&whole, b"model").unwrap();
        std::fs::write(&partial, b"partial").unwrap();

        // Removing returns at once and stops the download, whose thread deletes what it
        // still writes once it ends; meanwhile the files count as gone, and nothing starts,
        // however often it is asked.
        pack.remove().unwrap();
        pack.remove().unwrap();
        assert!(cancel.load(Ordering::Relaxed));
        // What can go goes at once, so the app closing meanwhile keeps nothing.
        assert!(!whole.exists() && !partial.exists());
        let status = pack.status();
        assert!(status.removing && !status.downloading && !status.installed);
        assert_eq!(status.bytes, 0);
        assert!(pack.paths().is_none());
        let refused = pack.claim().unwrap_err();
        assert!(refused.contains("still being removed"), "{refused}");

        // Stopped, it still writes, then it ends, even as a whole download: the files go,
        // and nothing reopens them.
        std::fs::write(&partial, b"partial and late").unwrap();
        let settled = ended.settle(Ok(()));
        assert!(!settled.arrived && settled.error.is_none());
        assert!(!whole.exists() && !partial.exists());
        let status = pack.status();
        assert!(!status.removing && status.remove_error.is_none());
        assert_eq!(status.bytes, 0);

        // Files it cannot delete are reported as left by the removal, not as a download
        // that stopped, and a new download or removal clears that.
        pack.claim().unwrap();
        std::fs::create_dir_all(&whole).unwrap();
        pack.remove().unwrap();
        let settled = pack.ended().settle(Err(DownloadError::Cancelled));
        assert!(settled.error.is_some());
        let status = pack.status();
        assert!(status.remove_error.is_some() && status.error.is_none());
        std::fs::remove_dir_all(&whole).unwrap();
        pack.remove().unwrap();
        assert!(pack.status().remove_error.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_download_that_ends_unasked_keeps_its_files() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-download-end-{}", std::process::id()));
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), Some(files));
        pack.claim().unwrap();
        assert!(pack.claim().unwrap_err().contains("already downloading"));
        let failed = pack.ended().settle(Err(DownloadError::Cancelled));
        assert!(!failed.arrived && failed.error.is_none());
        pack.claim().unwrap();
        assert!(pack.ended().settle(Ok(())).arrived);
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
