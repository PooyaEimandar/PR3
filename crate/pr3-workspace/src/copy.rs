//! The copy PR3 works on, and the way its changes get back into the user's folder.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};

use crate::diff::{self, Hunk};

pub(crate) const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// A larger file is left out of the copy.
const MAX_FILE: u64 = 32 * 1024 * 1024;
/// Largest text a tool reads or writes.
pub(crate) const MAX_TEXT: u64 = 2 * 1024 * 1024;
const MAX_DEPTH: usize = 40;
/// Lines of one file's changes that are shown.
const MAX_SHOWN: usize = 3_000;

const RECORD: &str = "project.json";
/// The folder as it was copied, or as it was last applied.
const BASE: &str = "base";
/// What the tools read and change.
const WORK: &str = "work";
/// The base before the last apply, for undo.
const BEFORE: &str = "before";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    source: PathBuf,
    /// The folder's device and file number, so that another folder put in its place is
    /// never written to.
    identity: (u64, u64),
    session: Option<u64>,
    left_out: Vec<String>,
    /// Folders of installed packages, which programs may read where they are.
    linked: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Added,
    Changed,
    Removed,
}

/// One file that differs from the user's folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub path: String,
    pub kind: Kind,
    pub added: usize,
    pub removed: usize,
    /// It is an existing test, which PR3 should rarely need to change.
    pub test: bool,
    /// None for a file that is not text.
    pub hunks: Option<Vec<Hunk>>,
    /// Too long to show whole.
    pub cut: bool,
}

/// A copy of one folder the user chose.
#[derive(Debug)]
pub struct Project {
    /// PR3's own folder for it.
    dir: PathBuf,
    /// Where its programs run and keep what they build. Can be deleted at any time.
    cache: PathBuf,
    record: Mutex<Record>,
    /// One check at a time, as they share the build folder.
    pub(crate) checking: Mutex<()>,
}

fn text(e: io::Error) -> String {
    e.to_string()
}

/// `path` as the tools name files: relative, inside the project, with `/` between names.
pub(crate) fn inside(path: &str) -> Result<String, String> {
    let path = path.trim().trim_end_matches('/');
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => parts.push(name.to_str().unwrap_or_default()),
            _ => return Err("The path must stay inside the project.".into()),
        }
    }
    if parts
        .iter()
        .any(|p| p.is_empty() || p.chars().any(char::is_control))
    {
        return Err("The path must stay inside the project.".into());
    }
    Ok(parts.join("/"))
}

/// Files that often hold passwords or keys. The model has no need of them.
fn secret(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let example = [".example", ".sample", ".template", ".dist"]
        .iter()
        .any(|e| n.ends_with(e));
    let ending = n.rsplit_once('.').map_or("", |(_, e)| e);
    (n == ".env" || n.starts_with(".env.") || n == ".envrc") && !example
        || matches!(
            n.as_str(),
            ".npmrc"
                | ".pypirc"
                | ".netrc"
                | ".git-credentials"
                | ".htpasswd"
                | ".pgpass"
                | "credentials"
                | "credentials.json"
                | "credentials.toml"
                | "service-account.json"
                | "secrets.json"
                | "secrets.toml"
                | "secrets.yaml"
                | "secrets.yml"
        )
        || n.starts_with("id_rsa")
        || n.starts_with("id_ed25519")
        || n.starts_with("id_ecdsa")
        || matches!(
            ending,
            "pem" | "key" | "p8" | "p12" | "pfx" | "jks" | "keystore" | "kdbx"
        )
        || matches!(n.as_str(), ".ssh" | ".aws" | ".gnupg" | ".kube" | ".docker")
}

/// Folders that are history, caches or build results, never part of the work.
fn ignored(name: &str, rust: bool) -> bool {
    matches!(
        name,
        ".git"
            | ".hg"
            | ".svn"
            | ".jj"
            | "__pycache__"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".tox"
            | ".next"
            | ".turbo"
            | ".idea"
    ) || rust && name == "target"
}

fn packages(name: &str) -> bool {
    ["node_modules", ".venv", "venv"]
        .iter()
        .any(|p| name.eq_ignore_ascii_case(p))
}

#[cfg(unix)]
fn identity(dir: &Dir) -> io::Result<(u64, u64)> {
    use cap_std::fs::MetadataExt as _;
    let m = dir.dir_metadata()?;
    Ok((m.dev(), m.ino()))
}
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn identity(_: &Dir) -> io::Result<(u64, u64)> {
    Ok((0, 0))
}

/// Copies one file with its permissions and time, which build tools compare. On APFS the
/// two share their space until one changes.
fn copy_file(from: &Path, to: &Path) -> io::Result<()> {
    let at = fs::metadata(from)?.modified()?;
    fs::copy(from, to)?;
    let set = |file: fs::File| file.set_modified(at);
    match fs::OpenOptions::new().write(true).open(to) {
        Ok(file) => set(file),
        // A read-only file keeps the time the copy gave it.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(e) => Err(e),
    }
}

/// Duplicates a folder PR3 made itself: only files and folders are in it. `to` must not be
/// there yet.
fn duplicate(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            duplicate(&entry.path(), &target)?;
        } else if kind.is_file() {
            copy_file(&entry.path(), &target)?;
        }
    }
    Ok(())
}

pub(crate) fn remove_folder(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The files below `root`, with their sizes.
fn listed(root: &Path) -> io::Result<BTreeMap<String, u64>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![(root.to_path_buf(), String::new())];
    while let Some((folder, prefix)) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                folders.push((entry.path(), format!("{name}/")));
            } else if kind.is_file() {
                files.insert(name, entry.metadata()?.len());
            }
        }
    }
    Ok(files)
}

/// The file at `path`, or none if there is no file: nothing at all, or a folder.
fn read(root: &Path, path: &str) -> io::Result<Option<Vec<u8>>> {
    use io::ErrorKind::{NotADirectory, NotFound};
    let full = root.join(path);
    match fs::read(&full) {
        Ok(bytes) => Ok(Some(bytes)),
        // Systems differ in what they say of a folder: Windows says "access denied".
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) || full.is_dir() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Removes a folder that holds no files, only more such folders.
fn remove_empty(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            remove_empty(&entry.path())?;
        }
    }
    fs::remove_dir(dir)
}

/// Whether a file or folder is hidden, also on older Mac disks (HFS+), which ignore these
/// invisible characters in names.
fn hidden(name: &str) -> bool {
    name.trim_start_matches(|c| {
        matches!(c, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}')
    })
    .starts_with('.')
}

/// Text, or none for anything else.
fn as_text(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes)
        .ok()
        .filter(|t| !t.contains('\0'))
}

/// What the copying found.
#[derive(Default)]
struct Found {
    files: usize,
    bytes: u64,
    left_out: Vec<String>,
    linked: Vec<String>,
}

fn take(
    source: &Dir,
    root: &Path,
    at: &Path,
    to: &Path,
    depth: usize,
    found: &mut Found,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("The folder is nested too deeply. Choose the project's own folder.".into());
    }
    let here = if at.as_os_str().is_empty() {
        source.entries()
    } else {
        source.read_dir(at)
    };
    let mut entries = here
        .map_err(text)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(text)?;
    entries.sort_by_key(cap_std::fs::DirEntry::file_name);
    let rust = entries.iter().any(|e| e.file_name() == "Cargo.toml");
    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else {
            found.left_out.push(format!(
                "{} (its name is not text)",
                at.join(entry.file_name()).display()
            ));
            continue;
        };
        let path = at.join(&name);
        let shown = path.to_string_lossy().replace('\\', "/");
        let kind = entry.file_type().map_err(text)?;
        if name == ".DS_Store" || kind.is_dir() && ignored(&name, rust) {
            continue;
        }
        if secret(&name) {
            found.left_out.push(format!("{shown} (may hold secrets)"));
        } else if kind.is_dir() && packages(&name) {
            found.linked.push(shown);
        } else if kind.is_dir() {
            fs::create_dir(to.join(&path)).map_err(text)?;
            take(source, root, &path, to, depth + 1, found)?;
        } else if kind.is_file() {
            let size = entry.metadata().map_err(text)?.len();
            if size > MAX_FILE {
                found.left_out.push(format!("{shown} (larger than 32 MB)"));
                continue;
            }
            found.files += 1;
            found.bytes += size;
            if found.files > MAX_FILES || found.bytes > MAX_BYTES {
                return Err(format!(
                    "This folder holds more than {MAX_FILES} files or 512 MB. Choose the project's own folder."
                ));
            }
            copy_file(&root.join(&path), &to.join(&path)).map_err(|e| format!("{shown}: {e}"))?;
        } else {
            found
                .left_out
                .push(format!("{shown} (a link or a special file)"));
        }
    }
    Ok(())
}

impl Project {
    /// Copies `source` for a new piece of work. `home` holds PR3's copies and `caches` what
    /// their programs build.
    pub fn open(home: &Path, caches: &Path, source: &Path) -> Result<Self, String> {
        let source = source.canonicalize().map_err(text)?;
        fs::create_dir_all(home).map_err(text)?;
        let home = home.canonicalize().map_err(text)?;
        if home.starts_with(&source) || source.starts_with(&home) {
            return Err(
                "This folder holds PR3's own data. Choose the project's own folder.".into(),
            );
        }
        if source.parent().is_none() || std::env::home_dir().is_some_and(|h| h.starts_with(&source))
        {
            return Err("This is not one project. Choose the project's own folder.".into());
        }
        let root = Dir::open_ambient_dir(&source, ambient_authority()).map_err(text)?;
        let identity = identity(&root).map_err(text)?;
        let id = new_id();
        let dir = home.join(&id);
        fs::create_dir(&dir).map_err(text)?;
        private(&dir).map_err(text)?;
        let made = (|| {
            let base = dir.join(BASE);
            fs::create_dir(&base).map_err(text)?;
            let mut found = Found::default();
            take(&root, &source, Path::new(""), &base, 0, &mut found)?;
            duplicate(&base, &dir.join(WORK)).map_err(text)?;
            let project = Self {
                dir: dir.clone(),
                cache: caches.join(&id),
                record: Mutex::new(Record {
                    source,
                    identity,
                    session: None,
                    left_out: found.left_out,
                    linked: found.linked,
                }),
                checking: Mutex::new(()),
            };
            project.save(&project.state())?;
            Ok(project)
        })();
        if made.is_err() {
            let _ = remove_folder(&dir);
        }
        made
    }

    /// Opens a copy made earlier.
    pub(crate) fn load(dir: PathBuf, caches: &Path) -> Option<Self> {
        let record = serde_json::from_slice(&fs::read(dir.join(RECORD)).ok()?).ok()?;
        // An apply or a discard that was cut short.
        for (folder, spare) in [(BASE, WORK), (WORK, BASE)] {
            if !dir.join(folder).is_dir() {
                duplicate(&dir.join(spare), &dir.join(folder)).ok()?;
            }
        }
        Some(Self {
            cache: caches.join(dir.file_name()?),
            dir,
            record: Mutex::new(record),
            checking: Mutex::new(()),
        })
    }

    fn state(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, record: &Record) -> Result<(), String> {
        let json = serde_json::to_vec(record).map_err(|e| e.to_string())?;
        let fresh = self.dir.join("project.json.new");
        fs::write(&fresh, json)
            .and_then(|()| fs::rename(&fresh, self.dir.join(RECORD)))
            .map_err(text)
    }

    /// Names it, for as long as PR3 keeps it.
    pub fn id(&self) -> &str {
        self.dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
    }

    /// The chat that uses it.
    pub fn session(&self) -> Option<u64> {
        self.state().session
    }

    pub(crate) fn bind(&self, session: u64) -> Result<(), String> {
        let mut record = self.state();
        record.session = Some(session);
        self.save(&record)
    }

    /// The folder's name, for the user.
    pub fn name(&self) -> String {
        let record = self.state();
        record
            .source
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    pub fn source(&self) -> PathBuf {
        self.state().source.clone()
    }

    /// What is not in the copy, with the reason.
    pub fn left_out(&self) -> Vec<String> {
        self.state().left_out.clone()
    }

    pub(crate) fn work(&self) -> PathBuf {
        self.dir.join(WORK)
    }

    pub(crate) fn files(&self) -> Result<BTreeMap<String, u64>, String> {
        let _held = self.state();
        listed(&self.work()).map_err(text)
    }

    /// The text of a file, with plain line ends.
    pub(crate) fn text(&self, path: &str) -> Result<String, String> {
        let _held = self.state();
        self.text_held(path).map(|t| t.replace("\r\n", "\n"))
    }

    fn text_held(&self, path: &str) -> Result<String, String> {
        let full = self.work().join(path);
        let size = fs::metadata(&full)
            .ok()
            .filter(fs::Metadata::is_file)
            .map(|m| m.len());
        match size {
            None => Err(format!(
                "There is no file {path}. list_files shows the files."
            )),
            Some(n) if n > MAX_TEXT => Err(format!("{path} is too large to read.")),
            Some(_) => as_text(&fs::read(&full).map_err(text)?)
                .map(str::to_string)
                .ok_or_else(|| format!("{path} is not a text file.")),
        }
    }

    /// Creates or replaces a text file. Hidden files stay as they are: several of them run
    /// programs as soon as a folder is opened.
    pub(crate) fn write(&self, path: &str, content: &str) -> Result<bool, String> {
        let _held = self.state();
        if path.is_empty() {
            return Err("A path is needed.".into());
        }
        if path.split('/').any(hidden) {
            return Err("Hidden files and folders cannot be changed.".into());
        }
        if path.split('/').any(|p| secret(p) || packages(p)) {
            return Err(format!(
                "{path} cannot be written: such files hold secrets or installed packages."
            ));
        }
        if content.len() as u64 > MAX_TEXT || content.contains('\0') {
            return Err("The content is too large or not text.".into());
        }
        let full = self.work().join(path);
        let old = match fs::metadata(&full) {
            Ok(m) if m.is_dir() => return Err(format!("{path} is a folder.")),
            Ok(_) => Some(self.text_held(path)?),
            Err(_) => None,
        };
        if old.is_none() && listed(&self.work()).map_err(text)?.len() >= MAX_FILES {
            return Err("The project has too many files.".into());
        }
        // The last line end is lost in the way some models write their calls.
        let ends = old
            .as_ref()
            .is_none_or(|t| t.is_empty() || t.ends_with('\n'));
        let missing = ends && !content.is_empty() && !content.ends_with('\n');
        let content = &format!("{content}{}", if missing { "\n" } else { "" });
        // The file keeps the line ends it had.
        let content = if old.as_ref().is_some_and(|t| t.contains("\r\n")) {
            content.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            content.to_string()
        };
        if let Some(folder) = full.parent() {
            fs::create_dir_all(folder).map_err(text)?;
        }
        fs::write(&full, content).map_err(text)?;
        Ok(old.is_some())
    }

    /// Deletes a file PR3 added itself.
    pub(crate) fn remove(&self, path: &str) -> Result<(), String> {
        let _held = self.state();
        if self.dir.join(BASE).join(path).exists() {
            return Err(format!(
                "{path} belongs to the project. Only a file you added can be deleted."
            ));
        }
        fs::remove_file(self.work().join(path)).map_err(|_| format!("There is no file {path}."))
    }

    fn differing(&self, old: &str, new: &str) -> io::Result<Vec<String>> {
        let (old, new) = (self.dir.join(old), self.dir.join(new));
        let (a, b) = (listed(&old)?, listed(&new)?);
        let mut paths = Vec::new();
        for path in a.keys().chain(b.keys().filter(|p| !a.contains_key(*p))) {
            if a.get(path) != b.get(path) || read(&old, path)? != read(&new, path)? {
                paths.push(path.clone());
            }
        }
        paths.sort();
        Ok(paths)
    }

    /// How many files differ from the user's folder.
    pub fn changed(&self) -> Result<usize, String> {
        let _held = self.state();
        self.differing(BASE, WORK).map(|p| p.len()).map_err(text)
    }

    /// The files that differ from the user's folder, for the review.
    pub fn changes(&self) -> Result<Vec<Change>, String> {
        let _held = self.state();
        let mut changes = Vec::new();
        for path in self.differing(BASE, WORK).map_err(text)? {
            let old = read(&self.dir.join(BASE), &path).map_err(text)?;
            let new = read(&self.work(), &path).map_err(text)?;
            let side = |bytes: &Option<Vec<u8>>| match bytes {
                None => Some(String::new()),
                Some(b) => as_text(b).map(str::to_string),
            };
            let compared = side(&old).zip(side(&new)).map(|(a, b)| diff::hunks(&a, &b));
            let (hunks, added, removed) = match compared {
                Some((h, a, r)) => (Some(h), a, r),
                None => (None, 0, 0),
            };
            let (hunks, cut) = shown(hunks);
            changes.push(Change {
                kind: match (&old, &new) {
                    (None, _) => Kind::Added,
                    (_, None) => Kind::Removed,
                    _ => Kind::Changed,
                },
                test: old.is_some() && is_test(&path),
                path,
                added,
                removed,
                hunks,
                cut,
            });
        }
        Ok(changes)
    }

    /// Writes the differences between the copies `old` and `new` into the user's folder. All
    /// of them or none: a file the user changed in the meantime stops it.
    fn put(&self, record: &Record, old: &str, new: &str) -> Result<usize, String> {
        let source = open_source(record)?;
        let mut steps = Vec::new();
        let mut conflicts = Vec::new();
        for path in self.differing(old, new).map_err(text)? {
            let before = read(&self.dir.join(old), &path).map_err(text)?;
            let after = read(&self.dir.join(new), &path).map_err(text)?;
            let now = match source.symlink_metadata(&path) {
                Ok(m) if m.is_file() => Some(source.read(&path).map_err(text)?),
                Ok(_) => {
                    conflicts.push(path);
                    continue;
                }
                Err(_) => None,
            };
            if now != before && now != after {
                conflicts.push(path);
            } else if now != after {
                steps.push((path, now, after));
            }
        }
        if !conflicts.is_empty() {
            return Err(format!(
                "These files changed in your folder in the meantime: {}. Nothing was written. Put \
                 them back as they were, or discard PR3's changes and ask again.",
                conflicts.join(", ")
            ));
        }
        for (done, (path, _, after)) in steps.iter().enumerate() {
            if let Err(e) = set(&source, path, after.as_deref()) {
                // Back to how it was, as far as the disk allows.
                let mut left = Vec::new();
                for (path, now, _) in steps.iter().take(done) {
                    if set(&source, path, now.as_deref()).is_err() {
                        left.push(path.as_str());
                    }
                }
                let state = if left.is_empty() {
                    "Nothing was changed.".to_string()
                } else {
                    format!("These files already have the change: {}.", left.join(", "))
                };
                return Err(format!("{path} could not be written: {e}. {state}"));
            }
        }
        Ok(steps.len())
    }

    fn replace(&self, folder: &str, by: &str) -> Result<(), String> {
        let fresh = self.dir.join("fresh");
        remove_folder(&fresh)
            .and_then(|()| duplicate(&self.dir.join(by), &fresh))
            .and_then(|()| remove_folder(&self.dir.join(folder)))
            .and_then(|()| fs::rename(&fresh, self.dir.join(folder)))
            .map_err(text)
    }

    /// Writes the changes into the user's folder. Only the user may ask for this.
    pub fn apply(&self) -> Result<usize, String> {
        let record = self.state();
        let written = self.put(&record, BASE, WORK)?;
        self.replace(BEFORE, BASE)?;
        self.replace(BASE, WORK)?;
        Ok(written)
    }

    pub fn can_undo(&self) -> bool {
        self.dir.join(BEFORE).is_dir()
    }

    /// Takes the last apply back. The changes stay in the copy.
    pub fn undo(&self) -> Result<usize, String> {
        let record = self.state();
        if !self.can_undo() {
            return Err("There is nothing to undo.".into());
        }
        let written = self.put(&record, BASE, BEFORE)?;
        self.replace(BASE, BEFORE)?;
        remove_folder(&self.dir.join(BEFORE)).map_err(text)?;
        Ok(written)
    }

    /// Drops every change that was not applied.
    pub fn discard(&self) -> Result<(), String> {
        let _held = self.state();
        let dropped = self.differing(BASE, WORK).map_err(text)?;
        self.replace(WORK, BASE)?;
        for path in dropped {
            touch(&self.work().join(path)).map_err(text)?;
        }
        Ok(())
    }

    /// Takes over what the user changed in their folder since it was copied. A file that
    /// PR3 changed as well stays as PR3 has it, and [`Self::apply`] names it.
    pub fn refresh(&self) -> Result<(), String> {
        let mut record = self.state();
        let source = open_source(&record)?;
        let fresh = self.dir.join("fresh");
        remove_folder(&fresh)
            .and_then(|()| fs::create_dir(&fresh))
            .map_err(text)?;
        let mut found = Found::default();
        take(
            &source,
            &record.source,
            Path::new(""),
            &fresh,
            0,
            &mut found,
        )?;
        let mut paths = self.differing(BASE, "fresh").map_err(text)?;
        let moved = !paths.is_empty();
        // Deleted files first: a folder may be a file now, or a file a folder.
        paths.sort_by_key(|p| fresh.join(p).is_file());
        for path in paths {
            let old = read(&self.dir.join(BASE), &path).map_err(text)?;
            let new = read(&fresh, &path).map_err(text)?;
            let mine = read(&self.work(), &path).map_err(text)?;
            if mine != old && mine != new {
                continue;
            }
            // The base comes last: cut short, this leaves the user's change looking like
            // one of PR3's, and applying it changes nothing.
            for folder in [WORK, BASE] {
                let to = self.dir.join(folder).join(&path);
                if new.is_none() {
                    let _ = fs::remove_file(&to);
                    continue;
                }
                let emptied = if to.is_dir() {
                    remove_empty(&to)
                } else {
                    Ok(())
                };
                emptied
                    .and_then(|()| to.parent().map_or(Ok(()), fs::create_dir_all))
                    .and_then(|()| copy_file(&fresh.join(&path), &to))
                    .map_err(|e| {
                        format!(
                            "{path} in your folder does not fit PR3's changes any more ({e}). Discard them and ask again."
                        )
                    })?;
                if folder == WORK && mine != new {
                    touch(&to).map_err(text)?;
                }
            }
        }
        if moved {
            // Going back now would also undo what the user did since.
            remove_folder(&self.dir.join(BEFORE)).map_err(text)?;
        }
        record.left_out = found.left_out;
        record.linked = found.linked;
        self.save(&record)?;
        remove_folder(&fresh).map_err(text)
    }

    /// Deletes the copy with everything PR3 keeps of it. The user's folder stays as it is.
    pub(crate) fn delete(&self) -> io::Result<()> {
        let _held = self.state();
        clear(&self.cache)?;
        remove_folder(&self.dir)
    }

    /// Makes a fresh duplicate of the copy for programs to run in, beside the folder that
    /// keeps what they build.
    pub(crate) fn stage(&self) -> io::Result<Stage> {
        let record = self.state();
        fs::create_dir_all(&self.cache)?;
        let cache = self.cache.canonicalize()?;
        let run = cache.join("run");
        clear(&run)?;
        duplicate(&self.work(), &run)?;
        // Programs fill this one themselves, and PR3 puts nothing in it: they could have
        // left a link there that leads elsewhere.
        let home = cache.join("home");
        if !fs::symlink_metadata(&home).is_ok_and(|m| m.is_dir()) {
            clear(&home)?;
            fs::create_dir(&home)?;
        }
        let mut packages = Vec::new();
        for path in &record.linked {
            let from = record.source.join(path);
            // Only a real folder inside the project, not a link to somewhere else.
            if fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir())
                && let Ok(from) = from.canonicalize()
                && from.starts_with(&record.source)
                && link(&from, &run.join(path)).is_ok()
            {
                packages.push((path.clone(), from));
            }
        }
        Ok(Stage {
            run,
            home,
            output: cache.join("output.txt"),
            packages,
        })
    }

    /// Deletes what the programs built and left behind.
    pub(crate) fn clear_builds(&self) -> io::Result<()> {
        let home = self.cache.join("home");
        clear(&home)?;
        fs::create_dir(home)
    }
}

/// Where one check runs.
#[derive(Debug)]
pub(crate) struct Stage {
    /// The duplicate of the project.
    pub run: PathBuf,
    /// The programs' own folder, kept between checks.
    pub home: PathBuf,
    pub output: PathBuf,
    /// Installed packages: where they are in the project, and the user's own folder.
    pub packages: Vec<(String, PathBuf)>,
}

/// Deletes a folder that programs could write to, whatever they did to its permissions.
fn clear(path: &Path) -> io::Result<()> {
    if remove_folder(path).is_ok() {
        return Ok(());
    }
    if fs::symlink_metadata(path)?.is_dir() {
        // `chmod -R` does not follow links.
        std::process::Command::new("/bin/chmod")
            .args(["-R", "u+rwx"])
            .arg(path)
            .stderr(std::process::Stdio::null())
            .status()?;
        remove_folder(path)
    } else {
        fs::remove_file(path)
    }
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}
#[cfg(not(unix))]
fn link(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(unix)]
fn private(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn private(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Gives `path` in the user's folder these bytes, or deletes it. A reader sees the old file
/// or the new one, never a half.
fn set(source: &Dir, path: &str, bytes: Option<&[u8]>) -> io::Result<()> {
    let Some(bytes) = bytes else {
        return source.remove_file(path);
    };
    let at = Path::new(path);
    if let Some(folder) = at.parent().filter(|p| !p.as_os_str().is_empty()) {
        source.create_dir_all(folder)?;
    }
    let fresh = at.with_file_name(format!(".pr3-{}.new", new_id()));
    let written = source.write(&fresh, bytes).and_then(|()| {
        if let Ok(old) = source.metadata(path) {
            source.set_permissions(&fresh, old.permissions())?;
        }
        source.rename(&fresh, source, path)
    });
    if written.is_err() {
        let _ = source.remove_file(&fresh);
    }
    written
}

/// The first lines of the changes, and whether there are more.
fn shown(hunks: Option<Vec<Hunk>>) -> (Option<Vec<Hunk>>, bool) {
    let Some(hunks) = hunks else {
        return (None, false);
    };
    let (mut left, mut cut, mut out) = (MAX_SHOWN, false, Vec::new());
    for mut hunk in hunks {
        if left == 0 {
            cut = true;
            break;
        }
        cut |= hunk.lines.len() > left;
        hunk.lines.truncate(left);
        left -= hunk.lines.len();
        out.push(hunk);
    }
    (Some(out), cut)
}

pub(crate) fn is_test(path: &str) -> bool {
    path.split(['/', '.', '_', '-'])
        .any(|p| matches!(p, "test" | "tests" | "spec" | "__tests__"))
}

/// The user's folder, if it is still the one they chose.
fn open_source(record: &Record) -> Result<Dir, String> {
    let shown = record.source.display();
    let source = Dir::open_ambient_dir(&record.source, ambient_authority())
        .map_err(|_| format!("The folder {shown} is not there any more."))?;
    if identity(&source).map_err(text)? != record.identity {
        return Err(format!(
            "Another folder is at {shown} now. Choose it again."
        ));
    }
    Ok(source)
}

/// Marks a file as changed now, for build tools that compare times.
fn touch(path: &Path) -> io::Result<()> {
    match fs::OpenOptions::new().append(true).open(path) {
        Ok(file) => file.set_modified(std::time::SystemTime::now()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(e) => Err(e),
    }
}

/// A name no other copy has.
fn new_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{now:x}-{:x}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests;
