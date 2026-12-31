//! Speech files downloaded only when the user asks in Settings, under Language & Voice: PR3's speech
//! pack (`speech_pack`), of which a device has only the files its languages need, and its
//! call model (`voice_call`), a model and its audio projector. Like a model, each file
//! comes from its pinned repository and revision, is kept only if its size and SHA-256
//! match, resumes when interrupted, and on a phone downloads only on Wi-Fi unless the user
//! allows mobile data. They live beside the models in the data folder's `model/`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::config::Pinned;
use crate::models::{self, DownloadError, Models};
use crate::network;

const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A download in progress, or one that failed.
#[derive(Default)]
struct Download {
    /// All the files asked for, in bytes, and how much of them is here.
    size: u64,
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

/// The files, and their download.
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
    /// Every file there can be; which of them a device needs is up to the caller.
    files: Vec<Pinned>,
    state: Arc<Mutex<State>>,
    #[cfg(feature = "e2e")]
    scripted: Option<Scripted>,
}

/// The e2e build's stand-in: files that "download" at once, by name with the bytes of
/// each that are here.
#[cfg(feature = "e2e")]
type Scripted = Arc<Mutex<std::collections::BTreeMap<String, u64>>>;

/// The files, for Settings.
#[derive(Serialize)]
pub struct FilesStatus {
    /// The configuration names some, so they can be had here.
    pub offered: bool,
    /// Those needed are all here.
    pub installed: bool,
    /// Those needed together, in bytes.
    pub size: u64,
    /// All whole files on this device, in bytes, needed or not.
    pub stored: u64,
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
        files: Vec<Pinned>,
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

    /// Files that are not here and "download" at once.
    #[cfg(feature = "e2e")]
    pub fn scripted(name: &'static str, event: &'static str, files: Vec<Pinned>) -> Self {
        Self {
            scripted: Some(Scripted::default()),
            ..Self::new(name, event, "", None, files)
        }
    }

    /// Every file there can be.
    pub fn all(&self) -> &[Pinned] {
        &self.files
    }

    /// Where a file is, downloaded or, in debug builds, in the repository's `model/`.
    fn locate(&self, entry: &Pinned) -> Option<PathBuf> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            let whole = lock(scripted).get(&entry.file) == Some(&entry.size);
            return whole.then(|| PathBuf::from(&entry.file));
        }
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

    /// The bytes of `entry` downloaded so far, whole or partial.
    fn held(&self, entry: &Pinned) -> u64 {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return lock(scripted).get(&entry.file).copied().unwrap_or(0);
        }
        if self.locate(entry).is_some() {
            return entry.size;
        }
        self.dir.as_ref().map_or(0, |dir| {
            std::fs::metadata(models::partial_path(&dir.join(&entry.file), &entry.sha256))
                .map_or(0, |m| m.len())
        })
    }

    /// Where a file is, once it is here and no removal is under way.
    pub fn path(&self, file: &Pinned) -> Option<PathBuf> {
        let state = lock(&self.state);
        if state.removing {
            return None;
        }
        self.locate(file)
    }

    /// Whether all of `needed` are here.
    pub fn has(&self, needed: &[Pinned]) -> bool {
        self.here(&lock(&self.state), needed)
    }

    /// Whether all of `needed` are here, as `state` has it: one being removed is not.
    fn here(&self, state: &State, needed: &[Pinned]) -> bool {
        !state.removing && !needed.is_empty() && needed.iter().all(|f| self.locate(f).is_some())
    }

    /// How it stands with `needed`, some or all of the files.
    pub fn status(&self, needed: &[Pinned]) -> FilesStatus {
        let sum = |files: &mut dyn Iterator<Item = u64>| files.sum::<u64>();
        // Read together, under the lock a removal takes, so never installed and removing.
        let state = lock(&self.state);
        let installed = self.here(&state, needed);
        // Removed, as far as Settings is concerned, from the moment it is asked.
        let download = state.download.as_ref().filter(|_| !state.removing);
        let running = download.filter(|d| d.running);
        FilesStatus {
            offered: !self.files.is_empty(),
            installed,
            // A download under way goes on with what it was asked for.
            size: running.map_or_else(|| sum(&mut needed.iter().map(|f| f.size)), |d| d.size),
            stored: if state.removing {
                0
            } else {
                sum(&mut self
                    .files
                    .iter()
                    .filter(|f| self.locate(f).is_some())
                    .map(|f| f.size))
            },
            downloading: running.is_some(),
            bytes: match running {
                Some(d) => d.bytes,
                None if state.removing => 0,
                None => sum(&mut needed.iter().map(|f| self.held(f))),
            },
            waiting: download.is_some_and(|d| d.waiting),
            error: download.and_then(|d| d.error.clone()),
            removing: state.removing,
            remove_error: state.remove_error.clone(),
        }
    }

    /// Starts downloading those of `needed` not here yet in the background, one after the
    /// other, and calls `arrived` once all are here.
    pub fn download(
        &self,
        app: &AppHandle,
        needed: &[Pinned],
        arrived: impl FnOnce(&AppHandle) + Send + 'static,
    ) -> Result<(), String> {
        if self.has(needed) {
            return Err(format!("{} is already here", self.name));
        }
        let job = self.job(needed)?;
        let size = needed.iter().map(|f| f.size).sum();
        let cancel = self.claim(size)?;
        let ended = self.ended(size);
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

    /// Marks a download of `size` bytes as started, unless one is, or a removal waits for
    /// one to end; the flag that stops it.
    fn claim(&self, size: u64) -> Result<Arc<AtomicBool>, String> {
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
            size,
            running: true,
            cancel: Arc::clone(&cancel),
            ..Download::default()
        });
        Ok(cancel)
    }

    /// What a download's thread reports to.
    fn ended(&self, size: u64) -> Ended {
        Ended {
            name: self.name,
            event: self.event,
            size,
            state: Arc::clone(&self.state),
            stored: self.stored(),
        }
    }

    fn stored(&self) -> Stored {
        Stored {
            files: self.files.clone(),
            dir: self.dir.clone(),
            #[cfg(feature = "e2e")]
            scripted: self.scripted.clone(),
        }
    }

    /// What a download runs, or why there is none.
    fn job(&self, needed: &[Pinned]) -> Result<Job, String> {
        if needed.is_empty() {
            return Err(format!(
                "there is nothing of {} to download here",
                self.name
            ));
        }
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            return Ok(Job::Scripted(needed.to_vec(), Arc::clone(scripted)));
        }
        let Some(dir) = self.dir.clone() else {
            return Err("this device has no data folder".to_string());
        };
        Ok(Job::Fetch(dir, needed.to_vec()))
    }

    /// Stops the download; what arrived stays, so it resumes later.
    pub fn cancel(&self) {
        if let Some(d) = lock(&self.state).download.as_ref() {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Deletes every file, and any unfinished download of them; whatever holds the model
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
    Fetch(PathBuf, Vec<Pinned>),
    #[cfg(feature = "e2e")]
    Scripted(Vec<Pinned>, Scripted),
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
            Self::Scripted(files, scripted) => {
                scripted_download(app, ended, cancel, files, scripted)
            }
        }
    }
}

/// Where the files are kept, to delete them.
struct Stored {
    files: Vec<Pinned>,
    dir: Option<PathBuf>,
    #[cfg(feature = "e2e")]
    scripted: Option<Scripted>,
}

impl Stored {
    fn delete(&self) -> Result<(), String> {
        #[cfg(feature = "e2e")]
        if let Some(scripted) = &self.scripted {
            lock(scripted).clear();
            return Ok(());
        }
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        delete(
            dir,
            self.files.iter().map(|f| (f.file.as_str(), &*f.sha256)),
        )
    }
}

/// Deletes `files`, each a name and its SHA-256, from `dir`, and any unfinished download
/// of them. Files that are not there are no problem.
pub fn delete<'a>(
    dir: &Path,
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<(), String> {
    let mut problem = None;
    for (file, sha256) in files {
        let path = dir.join(file);
        for path in [models::partial_path(&path, sha256), path] {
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

/// How a download's thread ended, and what it does next.
struct Settled {
    /// For Settings: why it failed, or why its files could not be removed.
    error: Option<String>,
    /// All it was asked for is here, and no removal was asked.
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

/// Downloads the files in turn, reporting their bytes together.
fn fetch(
    app: &AppHandle,
    ended: &Ended,
    dir: &Path,
    files: &[Pinned],
    cancel: &AtomicBool,
) -> Result<(), DownloadError> {
    std::fs::create_dir_all(dir)?;
    let size = ended.size;
    let costly =
        || network::PHONE && !app.state::<Models>().mobile_data_allowed() && network::metered(app);
    let mut before = 0;
    for entry in files {
        // Stopped as the last file arrived: the next is not started.
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let dest = dir.join(&entry.file);
        if !dest.is_file() {
            let mut last = Instant::now() - PROGRESS_EVERY;
            models::download_when_free(
                &models::agent(),
                &entry.url,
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
    files: &[Pinned],
    scripted: &Scripted,
) -> Result<(), DownloadError> {
    for file in files {
        for step in 1..=4 {
            let part = file.size * step / 4;
            if part <= lock(scripted).get(&file.file).copied().unwrap_or(0) {
                continue;
            }
            std::thread::sleep(Duration::from_millis(150));
            if cancel.load(Ordering::Relaxed) {
                return Err(DownloadError::Cancelled);
            }
            let bytes = {
                let mut here = lock(scripted);
                here.insert(file.file.clone(), part);
                files.iter().filter_map(|f| here.get(&f.file)).sum()
            };
            if let Some(d) = lock(&ended.state).download.as_mut() {
                d.bytes = bytes;
            }
            ended.emit(
                app,
                Progress {
                    bytes,
                    size: ended.size,
                    done: false,
                    waiting: false,
                    error: None,
                },
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discarding_a_stopped_download_releases_partial_and_completed_files() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap().files();
        let dir = std::env::temp_dir().join(format!("pr3-discard-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let first = model.join(&files[0].file);
        let partial = models::partial_path(&model.join(&files[1].file), &files[1].sha256);
        std::fs::write(&first, b"model").unwrap();
        std::fs::write(&partial, b"partial").unwrap();
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), files.to_vec());
        assert!(pack.status(pack.all()).bytes > 0 && !pack.has(pack.all()));
        pack.remove().unwrap();
        assert_eq!(pack.status(pack.all()).bytes, 0);
        assert!(!first.exists() && !partial.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_removal_during_a_download_deletes_at_once_and_again_when_it_ends() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap().files();
        let dir = std::env::temp_dir().join(format!("pr3-remove-busy-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let whole = model.join(&files[0].file);
        let partial = models::partial_path(&model.join(&files[1].file), &files[1].sha256);
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), files.to_vec());
        let cancel = pack.claim(1).unwrap();
        let ended = pack.ended(1);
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
        let status = pack.status(pack.all());
        assert!(status.removing && !status.downloading && !status.installed);
        assert_eq!(status.bytes, 0);
        assert!(pack.path(&pack.all()[0]).is_none());
        let refused = pack.claim(1).unwrap_err();
        assert!(refused.contains("still being removed"), "{refused}");

        // Stopped, it still writes, then it ends, even as a whole download: the files go,
        // and nothing reopens them.
        std::fs::write(&partial, b"partial and late").unwrap();
        let settled = ended.settle(Ok(()));
        assert!(!settled.arrived && settled.error.is_none());
        assert!(!whole.exists() && !partial.exists());
        let status = pack.status(pack.all());
        assert!(!status.removing && status.remove_error.is_none());
        assert_eq!(status.bytes, 0);

        // Files it cannot delete are reported as left by the removal, not as a download
        // that stopped, and a new download or removal clears that.
        pack.claim(1).unwrap();
        std::fs::create_dir_all(&whole).unwrap();
        pack.remove().unwrap();
        let settled = pack.ended(1).settle(Err(DownloadError::Cancelled));
        assert!(settled.error.is_some());
        let status = pack.status(pack.all());
        assert!(status.remove_error.is_some() && status.error.is_none());
        std::fs::remove_dir_all(&whole).unwrap();
        pack.remove().unwrap();
        assert!(pack.status(pack.all()).remove_error.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_download_that_ends_unasked_keeps_its_files() {
        let config = crate::config::Config::built_in().unwrap();
        let files = config.call.unwrap().files();
        let dir = std::env::temp_dir().join(format!("pr3-download-end-{}", std::process::id()));
        let pack = ModelFiles::new("test pack", "files", "none", Some(&dir), files.to_vec());
        pack.claim(1).unwrap();
        assert!(pack.claim(1).unwrap_err().contains("already downloading"));
        let failed = pack.ended(1).settle(Err(DownloadError::Cancelled));
        assert!(!failed.arrived && failed.error.is_none());
        pack.claim(1).unwrap();
        assert!(pack.ended(1).settle(Ok(())).arrived);
    }

    #[test]
    fn files_not_here_are_offered_and_not_installed() {
        let call = crate::config::Config::built_in().unwrap().call.unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-files-{}", std::process::id()));
        // A folder no debug build has, so nothing is found in the repository.
        let here = ModelFiles::new(
            "the files",
            "files",
            "none",
            Some(&dir),
            call.files().to_vec(),
        );
        let status = here.status(here.all());
        assert!(status.offered && !status.installed && !status.downloading);
        assert_eq!(status.size, 1_099_630_080 + 506_842_528);
        assert_eq!((status.bytes, status.stored), (0, 0));
        assert!(here.path(&here.all()[0]).is_none());
        let none = ModelFiles::new("the files", "files", "none", Some(&dir), Vec::new());
        assert!(!none.status(&[]).offered && !none.has(&[]));
    }

    #[test]
    fn only_the_files_asked_for_count() {
        let pack = crate::config::Config::built_in().unwrap().speech_pack;
        let pack = pack.unwrap();
        let dir = std::env::temp_dir().join(format!("pr3-part-{}", std::process::id()));
        let model = dir.join("model");
        std::fs::create_dir_all(&model).unwrap();
        let here = ModelFiles::new("the files", "files", "none", Some(&dir), pack.files());
        let need = |tag| [pack.detector(), pack.recognizer(tag).unwrap().0];
        let (persian, turkish) = (need("fa"), need("tr"));
        for file in &persian {
            std::fs::write(model.join(&file.file), b"whole").unwrap();
        }
        let size = |files: &[Pinned]| files.iter().map(|f| f.size).sum::<u64>();
        let status = here.status(&persian);
        assert!(status.installed && status.bytes == status.size);
        assert_eq!(
            (status.size, status.stored),
            (size(&persian), size(&persian))
        );
        // Turkish needs one more, and what is here counts towards it.
        let status = here.status(&turkish);
        assert!(!status.installed && !here.has(&turkish));
        assert_eq!(
            (status.size, status.bytes),
            (size(&turkish), persian[0].size)
        );
        assert_eq!(status.stored, size(&persian));
        // Nothing needed, what is here still shows, and can be removed.
        let status = here.status(&[]);
        assert!(status.offered && !status.installed && status.size == 0);
        assert_eq!(status.stored, size(&persian));
        here.remove().unwrap();
        assert_eq!(here.status(&persian).stored, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
