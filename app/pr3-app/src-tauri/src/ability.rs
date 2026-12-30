//! Abilities (docs RFC-004): one kind of work the user adds to PR3, such as programming.
//!
//! What an ability is allowed is written in its manifest, which ships inside PR3
//! (`[ability.<id>]` in config/pr3.toml), so the user reads it before downloading
//! anything. Its tools ship inside PR3 too and stay off (`pr3_core::Ability`). Only its
//! guide, the instructions for the model, is downloaded: from PR3's own repository at a
//! fixed commit, over HTTPS, and kept only if its size and SHA-256 match.
//!
//! Each ability lives in a folder of its own, `ability/<id>/` in the app's data folder:
//!
//! - `<sha256>.md`, the guide;
//! - `installed.json`, the manifest the user agreed to. The ability is installed once
//!   this file is there, and is updated by replacing it, in one step. An interruption
//!   before that step leaves what was there before; one after it leaves the new version.
//!
//! Nothing else in the data folder is written or deleted here, so adding, updating or
//! removing an ability cannot touch PR3's base.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use pr3_core::{Config as CoreLimits, Permissions, covers};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager};

use crate::config::Device;
use crate::host::{Host, Room};
use crate::models::{self, DownloadError, Models};
use crate::network;

/// Event the UI listens to: something about an ability changed, so it reads the list again.
const CHANGED: &str = "ability-changed";
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
const INSTALLED: &str = "installed.json";
/// PR3's own repository. A manifest names a file in its `ability/` folder at a fixed
/// commit and has no way to name another place, so no ability comes from another author.
const HOME: &str = "https://raw.githubusercontent.com/PooyaEimandar/PR3";

/// A guide is read before every step, so it stays short: about 8,000 tokens at most.
const MAX_GUIDE_BYTES: u64 = 32 * 1024;
/// The most a manifest may ask for, whatever it says.
const MAX_ROUNDS: u32 = 64;
const MAX_CALLS: usize = 256;
const MAX_CONTEXT: u32 = 262_144;

/// The chat's record of an ability's use and of what PR3 saw of its check. No tool may
/// have this name, so the model cannot write one.
pub const RECORD: &str = "ability";
/// How the source label of an ability's own results begins.
pub const LABEL: &str = "ability:";

/// How a guide begins in the prompt (`shaping.rs` joins it to PR3's own instructions).
pub const GUIDE_OPENING: &str = "For this message the user chose an ability of yours: ";

/// What an ability is, needs and may touch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    /// What it does, in one line for its card.
    pub about: String,
    pub version: u32,
    #[serde(default)]
    pub needs: Needs,
    /// What it may touch, by name (`pr3_core::Permissions`).
    pub permissions: Vec<String>,
    /// Every tool the model has while it is used.
    pub tools: Vec<String>,
    /// The one of them that checks the work. PR3 says after each answer whether it ran.
    pub check: String,
    /// More steps and time than an ordinary message has, as deep work. Needs a model
    /// that offers it.
    #[serde(default)]
    pub limits: Option<Limits>,
    pub guide: Guide,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Needs {
    pub device: Kind,
    pub memory_gb: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Any,
    Desktop,
    /// It runs a project's programs, and PR3's box for them is macOS's own (docs RFC-004,
    /// Sec. 5).
    Mac,
}

/// Tokens, but for `rounds` and `calls`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub context: u32,
    pub answer: u32,
    pub thinking: u32,
    /// Times the model may call tools in one message.
    pub rounds: u32,
    pub calls: usize,
}

impl Limits {
    pub fn core(&self) -> CoreLimits {
        CoreLimits {
            max_tool_rounds: self.rounds,
            max_tool_calls_per_turn: self.calls,
            ..CoreLimits::deep_work()
        }
    }

    pub fn room(&self) -> Room {
        Room {
            context: self.context,
            answer: self.answer,
            thinking: self.thinking,
        }
    }
}

/// A text file in the `ability/` folder of PR3's repository, at one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guide {
    pub revision: String,
    pub file: String,
    pub sha256: String,
    pub size: u64,
}

impl Guide {
    fn url(&self, home: &str) -> String {
        format!("{home}/{}/ability/{}", self.revision, self.file)
    }
}

/// Whether `id` can name an ability, and so a folder.
fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Manifest {
    pub fn check(&self, id: &str) -> Result<(), String> {
        let wrong = |why: &str| Err(format!("[ability.{id}] {why}"));
        let line = |s: &str, most: usize| {
            !s.trim().is_empty() && s.chars().count() <= most && !s.contains(char::is_control)
        };
        let hex = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit());
        if !valid_id(id) {
            return wrong("needs an id of lowercase letters, digits and '_'");
        }
        if !line(&self.name, 40) || !line(&self.about, 200) || self.version == 0 {
            return wrong("needs a name, one line about it and a version from 1");
        }
        if !(0.0..=4096.0).contains(&self.needs.memory_gb) {
            return wrong("needs memory_gb in gigabytes");
        }
        if let Err(unknown) = Permissions::parse(&self.permissions) {
            return wrong(&format!("asks for an unknown permission '{unknown}'"));
        }
        if self.tools.is_empty() || !self.tools.contains(&self.check) {
            return wrong("needs its tools, and one of them as its check");
        }
        if let Some(l) = &self.limits {
            let fine = (4096..=MAX_CONTEXT).contains(&l.context)
                && l.answer >= 256
                && l.thinking >= 256
                // At least half the window stays for the conversation and the files read.
                && l.answer <= l.context / 4
                && l.thinking <= l.context / 4
                && (1..=MAX_ROUNDS).contains(&l.rounds)
                && (1..=MAX_CALLS).contains(&l.calls);
            if !fine {
                return wrong("has limits PR3 does not allow");
            }
        }
        let g = &self.guide;
        let plain = g.file.strip_suffix(".md").is_some_and(|stem| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
        if !plain
            || !hex(&g.revision, 40)
            || !hex(&g.sha256, 64)
            || !(1..=MAX_GUIDE_BYTES).contains(&g.size)
        {
            return wrong(
                "needs a guide with a full commit as its revision, a .md file name, a SHA-256 \
                 and a size of at most 32 KiB",
            );
        }
        Ok(())
    }

    /// Whether it works on a folder the user chooses.
    pub fn uses_folder(&self) -> bool {
        let grants = self.grants();
        grants.workspace_read || grants.workspace_write
    }

    /// Empty if the manifest names one PR3 does not know, which [`Self::check`] refuses.
    pub fn grants(&self) -> Permissions {
        Permissions::parse(&self.permissions).unwrap_or_default()
    }

    /// Why this device cannot run it, if it cannot.
    fn unfit(&self, device: Device) -> Option<String> {
        let gb = self.needs.memory_gb;
        let enough = |memory: Option<u64>, unknown: bool| {
            gb <= 0.0 || memory.map_or(unknown, |m| m as f64 >= gb * 1024.0 * 1024.0 * 1024.0)
        };
        match (device, self.needs.device) {
            (Device::Mobile { .. }, Kind::Desktop | Kind::Mac) => {
                Some("It runs only on a computer.".into())
            }
            (_, Kind::Mac) if !cfg!(target_os = "macos") => {
                Some("It runs only on a Mac for now.".into())
            }
            (Device::Mobile { memory }, Kind::Any) if !enough(memory, false) => {
                Some(format!("It needs {gb} GB of memory."))
            }
            (Device::Desktop { memory }, _) if !enough(memory, true) => {
                Some(format!("It needs a computer with {gb} GB of memory."))
            }
            _ => None,
        }
    }
}

/// Why an ability's tools cannot run here, if they cannot: the host asks its core.
pub type Problem<'a> = &'a dyn Fn(&Manifest, Permissions) -> Option<String>;

/// One ability as its card shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    pub id: String,
    pub name: String,
    pub about: String,
    /// The version on this device.
    pub installed: Option<u32>,
    /// The version to download, if there is one this device does not have.
    pub offered: Option<u32>,
    /// Bytes to download for it.
    pub size: u64,
    /// What the version to download may touch or, with none, the one here.
    pub permissions: Vec<String>,
    /// Of these, the ones the version here does not have.
    pub added: Vec<String>,
    pub device: Kind,
    pub memory_gb: f64,
    /// It needs a model that offers deep work.
    pub deep: bool,
    /// It can be chosen for a message now.
    pub usable: bool,
    /// Why it cannot be used or downloaded.
    pub problem: Option<String>,
    /// Its files here are not what was installed; downloading it again mends that.
    pub damaged: bool,
    pub downloading: bool,
    pub waiting: bool,
    /// Bytes here so far of a download under way, or of one that stopped.
    pub bytes: u64,
    pub error: Option<String>,
}

/// An ability's files on this device.
enum Found {
    Nothing,
    Ready(Box<Manifest>, String),
    /// Something is there that is not what was installed.
    Damaged,
}

#[derive(Default)]
struct State {
    download: Option<Download>,
    /// Messages being answered with it now.
    uses: usize,
}

struct Download {
    running: bool,
    waiting: bool,
    bytes: u64,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    /// The user removed the ability meanwhile: its thread deletes what it wrote.
    discard: bool,
}

pub struct Abilities {
    /// `ability/` in the app's data folder.
    dir: Option<PathBuf>,
    /// What this version of PR3 offers, by id.
    offered: BTreeMap<String, Manifest>,
    device: Device,
    home: String,
    agent: ureq::Agent,
    state: Mutex<BTreeMap<String, State>>,
}

/// An ability while a message is answered with it. It cannot be removed meanwhile, and an
/// update leaves this message on the version it began with.
pub struct Use {
    pub manifest: Manifest,
    pub guide: String,
    pub allowed: Permissions,
    id: String,
    owner: Arc<Abilities>,
}

impl Drop for Use {
    fn drop(&mut self) {
        if let Some(state) = self.owner.lock().get_mut(&self.id) {
            state.uses = state.uses.saturating_sub(1);
        }
    }
}

impl Abilities {
    pub fn new(
        data_dir: Option<&Path>,
        offered: BTreeMap<String, Manifest>,
        device: Device,
    ) -> Self {
        Self::from(HOME.to_string(), models::agent(), data_dir, offered, device)
    }

    /// For tests: guides come from a server on this computer.
    #[cfg(any(test, feature = "e2e"))]
    pub fn from_local(
        home: String,
        data_dir: Option<&Path>,
        offered: BTreeMap<String, Manifest>,
        device: Device,
    ) -> Self {
        Self::from(home, models::agent_for(false), data_dir, offered, device)
    }

    fn from(
        home: String,
        agent: ureq::Agent,
        data_dir: Option<&Path>,
        offered: BTreeMap<String, Manifest>,
        device: Device,
    ) -> Self {
        Self {
            dir: data_dir.map(|d| d.join("ability")),
            offered,
            device,
            home,
            agent,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, State>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder of ability `id`, which is checked, as it can come from the UI.
    fn folder(&self, id: &str) -> Result<PathBuf, String> {
        if !valid_id(id) {
            return Err("There is no such ability.".into());
        }
        self.dir
            .as_ref()
            .map(|d| d.join(id))
            .ok_or_else(|| "This device has no data folder.".into())
    }

    /// Reads what is installed, and checks it as strictly as when it arrived.
    fn found(&self, id: &str) -> Found {
        let Ok(folder) = self.folder(id) else {
            return Found::Nothing;
        };
        let text = match fs::read_to_string(folder.join(INSTALLED)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Found::Nothing,
            Err(_) => return Found::Damaged,
        };
        let ready = serde_json::from_str::<Manifest>(&text)
            .ok()
            .filter(|m| m.check(id).is_ok())
            .and_then(|m| read_guide(&folder, &m.guide).map(|guide| (m, guide)));
        match ready {
            Some((manifest, guide)) => Found::Ready(Box::new(manifest), guide),
            None => Found::Damaged,
        }
    }

    /// Every ability offered here or installed earlier.
    pub fn list(&self, problem: Problem<'_>) -> Vec<View> {
        let mut ids: Vec<String> = self.offered.keys().cloned().collect();
        let folders = self.dir.as_ref().and_then(|d| fs::read_dir(d).ok());
        for entry in folders.into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if valid_id(&id) && !ids.contains(&id) && entry.path().join(INSTALLED).exists() {
                ids.push(id);
            }
        }
        ids.sort();
        ids.iter().map(|id| self.view(id, problem)).collect()
    }

    fn view(&self, id: &str, problem: Problem<'_>) -> View {
        let offered = self.offered.get(id);
        let found = self.found(id);
        let here = match &found {
            Found::Ready(manifest, _) => Some(&**manifest),
            _ => None,
        };
        // A newer version, or this one again when its files are damaged.
        let next = offered.filter(|o| here.is_none_or(|h| newer(o, h)));
        let shown = next.or(here).or(offered);
        let held = here.map(Manifest::grants);
        let names = |p: Permissions| p.names().map(str::to_string).collect::<Vec<_>>();
        let asks = shown.map(Manifest::grants).unwrap_or_default();
        let added = held.map_or_else(Vec::new, |held| {
            names(asks)
                .into_iter()
                .filter(|name| !held.names().any(|h| h == name))
                .collect()
        });
        let unusable = match (&found, offered) {
            (Found::Damaged, Some(_)) => Some("Its files are damaged. Download it again.".into()),
            (Found::Damaged, None) => Some("Its files are damaged.".into()),
            (Found::Ready(here, _), offered) => self.unusable(here, offered, problem),
            (Found::Nothing, Some(o)) => o.unfit(self.device).or_else(|| problem(o, o.grants())),
            (Found::Nothing, None) => None,
        };
        let state = self.lock();
        let download = state.get(id).and_then(|s| s.download.as_ref());
        let running = download.filter(|d| d.running && !d.discard);
        View {
            id: id.to_string(),
            name: shown.map_or_else(|| id.to_string(), |m| m.name.clone()),
            about: shown.map(|m| m.about.clone()).unwrap_or_default(),
            installed: here.map(|m| m.version),
            offered: next.map(|m| m.version),
            size: next.map_or(0, |m| m.guide.size),
            permissions: names(asks),
            added,
            device: shown.map_or(Kind::Any, |m| m.needs.device),
            memory_gb: shown.map_or(0.0, |m| m.needs.memory_gb),
            deep: shown.is_some_and(|m| m.limits.is_some()),
            usable: here.is_some() && unusable.is_none(),
            problem: unusable,
            damaged: matches!(found, Found::Damaged),
            downloading: running.is_some(),
            waiting: running.is_some_and(|d| d.waiting),
            bytes: running.map_or_else(|| next.map_or(0, |m| self.held(id, m)), |d| d.bytes),
            error: download.and_then(|d| d.error.clone()),
        }
    }

    /// The limits of the installed ability `id`, if it has its own.
    pub fn limits(&self, id: &str) -> Option<Limits> {
        match self.found(id) {
            Found::Ready(manifest, _) => manifest.limits,
            _ => None,
        }
    }

    /// Why the installed `here` cannot be used, if it cannot.
    fn unusable(
        &self,
        here: &Manifest,
        offered: Option<&Manifest>,
        problem: Problem<'_>,
    ) -> Option<String> {
        let Some(offered) = offered else {
            return Some("This version of PR3 does not offer it any more.".into());
        };
        if !covers(offered.grants(), here.grants()) {
            return Some("This version of PR3 allows it less. Update it to go on.".into());
        }
        here.unfit(self.device)
            .or_else(|| problem(here, offered.grants()))
    }

    /// Bytes of `manifest`'s guide that an earlier download left here.
    fn held(&self, id: &str, manifest: &Manifest) -> u64 {
        let Ok(folder) = self.folder(id) else {
            return 0;
        };
        if read_guide(&folder, &manifest.guide).is_some() {
            return manifest.guide.size;
        }
        let guide = folder.join(guide_name(&manifest.guide));
        fs::metadata(models::partial_path(&guide, &manifest.guide.sha256))
            .map_or(0, |m| m.len().min(manifest.guide.size))
    }

    /// Adds ability `id`, updates it, or goes on with a download that stopped, in the
    /// background. The user agreed to what its card says it may touch. `costly` says
    /// whether to wait for a free network; `changed` hears of every change.
    pub fn download(
        self: &Arc<Self>,
        id: &str,
        problem: Problem<'_>,
        costly: impl Fn() -> bool + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Result<JoinHandle<()>, String> {
        let manifest = self
            .offered
            .get(id)
            .ok_or("This version of PR3 does not offer this ability.")?
            .clone();
        let folder = self.folder(id)?;
        if let Some(why) = manifest
            .unfit(self.device)
            .or_else(|| problem(&manifest, manifest.grants()))
        {
            return Err(why);
        }
        if let Found::Ready(here, _) = self.found(id)
            && !newer(&manifest, &here)
        {
            return Err(format!("{} is already here.", manifest.name));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut states = self.lock();
            let state = states.entry(id.to_string()).or_default();
            if let Some(d) = state.download.as_ref().filter(|d| d.running) {
                return Err(if d.discard {
                    format!("{} is still being removed. Try again.", manifest.name)
                } else {
                    format!("{} is already downloading.", manifest.name)
                });
            }
            state.download = Some(Download {
                running: true,
                waiting: false,
                bytes: self.held(id, &manifest),
                error: None,
                cancel: Arc::clone(&cancel),
                discard: false,
            });
        }
        let this = Arc::clone(self);
        let id = id.to_string();
        Ok(std::thread::spawn(move || {
            changed();
            // Settled even if it panics, or the ability would count as downloading for ever.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                this.fetch(&id, &folder, &manifest, &cancel, &costly, &changed)
            }))
            .unwrap_or_else(|_| Err(DownloadError::Http("the download stopped".into())));
            this.settle(&id, &folder, &manifest, result);
            changed();
        }))
    }

    fn fetch(
        &self,
        id: &str,
        folder: &Path,
        manifest: &Manifest,
        cancel: &AtomicBool,
        costly: &dyn Fn() -> bool,
        changed: &dyn Fn(),
    ) -> Result<(), DownloadError> {
        fs::create_dir_all(folder)?;
        let guide = &manifest.guide;
        let dest = folder.join(guide_name(guide));
        // Already here when only the manifest is new, or the last try ended before the
        // switch.
        if read_guide(folder, guide).is_some() {
            return Ok(());
        }
        let set = |change: &dyn Fn(&mut Download)| {
            if let Some(d) = self.lock().get_mut(id).and_then(|s| s.download.as_mut()) {
                change(d);
            }
        };
        let mut last = Instant::now();
        models::download_when_free(
            &self.agent,
            &guide.url(&self.home),
            &dest,
            guide.size,
            &guide.sha256,
            cancel,
            costly,
            &mut |waiting| {
                set(&|d| d.waiting = waiting);
                changed();
            },
            &mut |bytes| {
                set(&|d| d.bytes = bytes);
                if last.elapsed() >= PROGRESS_EVERY {
                    last = Instant::now();
                    changed();
                }
            },
        )?;
        if read_guide(folder, guide).is_none() {
            return Err(DownloadError::Mismatch);
        }
        Ok(())
    }

    /// Records how a download ended. The switch to the new version happens here, under the
    /// lock a removal takes, so a removed ability never comes back.
    fn settle(
        &self,
        id: &str,
        folder: &Path,
        manifest: &Manifest,
        result: Result<(), DownloadError>,
    ) {
        let mut states = self.lock();
        let Some(state) = states.get_mut(id) else {
            return;
        };
        let Some(download) = state.download.as_mut() else {
            return;
        };
        download.running = false;
        download.waiting = false;
        if download.discard {
            let deleted = delete(folder);
            state.download = deleted.err().map(Download::failed);
            return;
        }
        let stopped = download.cancel.load(Ordering::Relaxed);
        let result = match result {
            // However it ended after a Stop, such as with a connection that then closed.
            Ok(()) | Err(DownloadError::Http(_) | DownloadError::Io(_)) if stopped => {
                Err(DownloadError::Cancelled)
            }
            Ok(()) => switch(folder, manifest).map_err(DownloadError::Io),
            other => other,
        };
        match result {
            Ok(()) => {
                state.download = None;
                tidy(folder, &manifest.guide);
            }
            Err(DownloadError::Cancelled) => state.download = None,
            Err(e) => {
                eprintln!("PR3: downloading the ability {id}: {e}");
                download.error = Some(match e {
                    DownloadError::Mismatch => {
                        "The download was not the reviewed file and was removed.".into()
                    }
                    other => other.to_string(),
                });
            }
        }
    }

    /// Stops a download. What arrived stays, so it goes on from there later.
    pub fn cancel(&self, id: &str) {
        if let Some(d) = self.lock().get(id).and_then(|s| s.download.as_ref()) {
            d.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Deletes ability `id` from this device, with any unfinished download of it.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let folder = self.folder(id)?;
        let mut states = self.lock();
        let state = states.entry(id.to_string()).or_default();
        if state.uses > 0 {
            return Err("PR3 is answering with it now. Stop that answer first.".into());
        }
        if let Some(d) = state.download.as_mut().filter(|d| d.running) {
            // Its thread may still be writing, so it deletes the folder when it ends. The
            // ability itself is gone at once.
            d.discard = true;
            d.cancel.store(true, Ordering::Relaxed);
            return delete_file(&folder.join(INSTALLED));
        }
        state.download = None;
        delete(&folder)
    }

    /// Takes up ability `id` for one message, or says why it cannot be used.
    pub fn begin(self: &Arc<Self>, id: &str, problem: Problem<'_>) -> Result<Use, String> {
        // Held from here until the use counts, so no removal comes between.
        let mut states = self.lock();
        let offered = self.offered.get(id);
        let (manifest, guide) = match self.found(id) {
            Found::Ready(manifest, guide) => (*manifest, guide),
            Found::Nothing => {
                let name = offered.map_or("This ability", |m| m.name.as_str());
                return Err(format!(
                    "{name} is not on this device. Add it in Settings, under Abilities, or send \
                     the message without it."
                ));
            }
            Found::Damaged => {
                return Err(
                    "This ability's files are damaged. Download it again in Settings, \
                            under Abilities."
                        .into(),
                );
            }
        };
        if let Some(why) = self.unusable(&manifest, offered, problem) {
            return Err(format!("{} cannot be used now. {why}", manifest.name));
        }
        states.entry(id.to_string()).or_default().uses += 1;
        Ok(Use {
            allowed: offered.map(Manifest::grants).unwrap_or_default(),
            manifest,
            guide,
            id: id.to_string(),
            owner: Arc::clone(self),
        })
    }
}

impl Download {
    fn failed(error: String) -> Self {
        Self {
            running: false,
            waiting: false,
            bytes: 0,
            error: Some(error),
            cancel: Arc::default(),
            discard: false,
        }
    }
}

/// Whether `offered` replaces `here`. The same version with other pins does too, so a
/// corrected file reaches the user even if the version was forgotten; an older one, from
/// an older PR3, does not.
fn newer(offered: &Manifest, here: &Manifest) -> bool {
    offered.version > here.version || (offered.version == here.version && offered != here)
}

/// Named by its checksum, so a new version never overwrites the one in use.
fn guide_name(guide: &Guide) -> String {
    format!("{}.md", guide.sha256.to_ascii_lowercase())
}

/// The guide in `folder`, if it is exactly the pinned one.
fn read_guide(folder: &Path, guide: &Guide) -> Option<String> {
    let path = folder.join(guide_name(guide));
    // Never reads a file of another size, which may be very large.
    if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == guide.size) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let digest = models::hex_digest(&Sha256::digest(&bytes));
    if !digest.eq_ignore_ascii_case(&guide.sha256) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Makes `manifest` the installed one, in one step.
fn switch(folder: &Path, manifest: &Manifest) -> io::Result<()> {
    let text = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
    let pending = folder.join("installed.json.new");
    let mut file = fs::File::create(&pending)?;
    file.write_all(&text)?;
    file.sync_all()?;
    drop(file);
    fs::rename(pending, folder.join(INSTALLED))
}

/// Deletes the guides of other versions. One that stays only takes a little space.
fn tidy(folder: &Path, keep: &Guide) {
    let keep = guide_name(keep);
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name != keep.as_str() && name != INSTALLED {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn delete_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(format!("Could not delete {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

/// Deletes an ability's folder, what makes it installed first.
fn delete(folder: &Path) -> Result<(), String> {
    delete_file(&folder.join(INSTALLED))?;
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            Err(format!("Could not delete {}: {e}", folder.display()))
        }
        _ => Ok(()),
    }
}

#[tauri::command]
pub async fn list_abilities(app: tauri::AppHandle) -> Result<Vec<View>, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Host>().ability_list())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn download_ability(app: tauri::AppHandle, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (network, events) = (app.clone(), app.clone());
        app.state::<Host>().download_ability(
            &id,
            move || {
                network::PHONE
                    && !network.state::<Models>().mobile_data_allowed()
                    && network::metered(&network)
            },
            move || {
                let _ = events.emit(CHANGED, ());
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cancel_ability(id: String, host: tauri::State<'_, Host>) {
    if let Some(abilities) = host.abilities() {
        abilities.cancel(&id);
    }
}

#[tauri::command]
pub async fn remove_ability(app: tauri::AppHandle, id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Host>()
            .abilities()
            .ok_or("Abilities are not available.")?
            .remove(&id)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The ability the current chat's last message used, so the composer keeps it.
#[tauri::command]
pub fn chat_ability(host: tauri::State<'_, Host>) -> Result<Option<String>, String> {
    host.chat_ability()
}

#[cfg(test)]
#[path = "ability/tests.rs"]
mod tests;
