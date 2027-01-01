//! A native picker grants one read-only scan. The resulting in-memory search
//! index belongs to the active chat and is never part of the saved library.
use super::{extract, library};
use pr3_memory_sqlite::{document_folders::DocumentFolder, documents::LIBRARY_FULL};
use pr3_tool::documents::Library;
use serde::Serialize;
use std::{
    collections::HashSet,
    io::Read,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, Manager, WebviewWindow};
#[cfg(target_os = "android")]
pub mod android;
#[cfg(not(target_os = "android"))]
mod filesystem;
#[cfg(target_os = "ios")]
mod ios;

const MAX_ENTRIES: usize = 100_000;
pub mod embeddings;
#[cfg(target_vendor = "apple")]
mod media;
mod search;
struct Entry {
    key: String,
    name: String,
    directory: bool,
    stamp: Option<String>,
    size: Option<u64>,
}
trait Tree {
    fn children(&self, parent: Option<&str>) -> Result<Vec<Entry>, String>;
    fn open(&self, key: &str) -> Result<std::fs::File, String>;
    #[cfg(target_os = "android")]
    fn frame(&self, key: &str, sample: u8) -> Result<android::Frame, String>;
}
#[derive(Clone, Default, Serialize)]
pub struct Progress {
    indexed: usize,
    skipped: usize,
    errors: usize,
    message: String,
}
#[derive(Serialize)]
pub struct FolderInfo {
    label: String,
    progress: Progress,
    embeddings: usize,
    fallback: bool,
}

const CLOSED: &str = "This folder is no longer attached. Select it again in chat.";

#[derive(Default)]
pub(crate) struct Folders(Mutex<Option<Selection>>);

struct Selection {
    key: String,
    thread: Option<u64>,
    cancel: Arc<AtomicBool>,
    index: Option<Arc<search::Index>>,
}
impl Drop for Selection {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Folders {
    pub(crate) fn clear(&self, key: Option<&str>) {
        if let Ok(mut slot) = self.0.lock()
            && slot
                .as_ref()
                .is_some_and(|s| key.is_none_or(|key| key == s.key))
        {
            *slot = None;
        }
    }

    pub(crate) fn clear_thread(&self, thread: u64) {
        if let Ok(mut slot) = self.0.lock()
            && slot.as_ref().is_some_and(|s| s.thread == Some(thread))
        {
            *slot = None;
        }
    }

    pub(crate) fn for_chat(&self, key: &str, thread: u64) -> Result<Arc<search::Index>, String> {
        let mut slot = self.0.lock().map_err(|_| CLOSED)?;
        let selection = slot.as_mut().filter(|s| s.key == key).ok_or(CLOSED)?;
        let index = selection
            .index
            .as_ref()
            .ok_or("Still preparing this folder.")?;
        if *selection.thread.get_or_insert(thread) != thread {
            return Err(CLOSED.into());
        }
        Ok(Arc::clone(index))
    }
}

/// Retire legacy grants with the same retention rules as the old Stop access
/// action. Users can still inspect or delete their previously saved copies.
pub fn start(app: &AppHandle) {
    let Ok(db) = library(app) else { return };
    if let Ok(mut store) = db.lock()
        && let Ok(grants) = store.document_folders()
    {
        for folder in grants {
            if store.forget_document_folder(folder.id).is_err() {
                continue;
            }
            #[cfg(target_os = "android")]
            {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = android::release(&app, &folder.grant).await;
                });
            }
        }
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = app.state::<crate::Host>().prune_documents(&db);
    });
}

impl Progress {
    fn problem(&mut self, what: &str) {
        self.errors += 1;
        if self.message.is_empty() {
            self.message = what.to_owned();
        }
    }
}
fn open_tree(_app: &AppHandle, grant: &str) -> Result<Box<dyn Tree>, String> {
    #[cfg(target_os = "android")]
    {
        android::tree(_app, grant)
    }
    #[cfg(not(target_os = "android"))]
    {
        filesystem::tree(grant)
    }
}
#[tauri::command]
pub async fn choose_document_folder(
    app: AppHandle,
    _window: WebviewWindow,
    key: String,
    embedding_peer: Option<String>,
) -> Result<Option<FolderInfo>, String> {
    crate::storage::require_ready(&app)?;
    if key.is_empty() || key.len() > 80 {
        return Err("Invalid folder selection".into());
    }
    let host = app.state::<crate::Host>();
    if !host.chat_scope()?.is_empty() {
        return Err("Start a new thread to search outside the saved websites.".into());
    }
    let provider = embeddings::Provider::select(&app, embedding_peer)?;
    let thread = host.current_task()?.map(|task| task.card.id);
    let cancel = Arc::new(AtomicBool::new(false));
    *host.folders.0.lock().map_err(|_| CLOSED)? = Some(Selection {
        key: key.clone(),
        thread,
        cancel: cancel.clone(),
        index: None,
    });
    let result = async {
        #[cfg(all(desktop, not(feature = "e2e")))]
        let picked = if let Some(dir) = rfd::AsyncFileDialog::new()
            .set_title("Select a folder for this chat")
            .set_parent(&_window)
            .pick_folder()
            .await
        {
            Some(filesystem::grant(dir.path())?)
        } else {
            None
        };
        // Only the isolated UI test runner substitutes the system dialog.
        #[cfg(all(desktop, feature = "e2e"))]
        let picked = std::env::var_os("PR3_E2E_DIR")
            .map(|root| std::path::PathBuf::from(root).join("selection"))
            .filter(|path| path.is_dir())
            .map(|path| filesystem::grant(&path))
            .transpose()?;
        #[cfg(target_os = "android")]
        let picked = android::pick(&app).await?;
        #[cfg(target_os = "ios")]
        let picked = ios::pick(&_window).await?;
        let Some((grant, label)) = picked else {
            return Ok(None);
        };
        if cancel.load(Ordering::Acquire) || host.current_task()?.map(|task| task.card.id) != thread
        {
            return Err(CLOSED.into());
        }
        let app = app.clone();
        let token = grant.clone();
        let stop = cancel.clone();
        let (index, progress) = tauri::async_runtime::spawn_blocking(move || {
            let tree = open_tree(&app, &token)?;
            search::Index::build(tree.as_ref(), stop, provider)
        })
        .await
        .map_err(|_| "Folder search stopped")??;
        let mut slot = host.folders.0.lock().map_err(|_| CLOSED)?;
        let selection = slot
            .as_mut()
            .filter(|s| Arc::ptr_eq(&s.cancel, &cancel))
            .ok_or(CLOSED)?;
        let (embeddings, fallback) = index.embedding_status();
        selection.index = Some(Arc::new(index));
        Ok(Some(FolderInfo {
            label,
            progress,
            embeddings,
            fallback,
        }))
    }
    .await;
    if !matches!(result, Ok(Some(_))) {
        host.folders.clear(Some(&key));
    }
    result
}

#[tauri::command]
pub fn forget_document_folder(host: tauri::State<'_, crate::Host>, key: String) {
    host.folders.clear(Some(&key));
}

fn skip(name: &str, dir: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    let n = lower.as_str();
    if n.is_empty()
        || n.starts_with('.')
        || n.contains(['/', '\\'])
        || n.chars().any(char::is_control)
    {
        return true;
    }
    if dir {
        return matches!(
            n,
            "__pycache__" | "__pypackages__" | "node_modules" | "venv" | "target" | "build"
        ) || n.ends_with(".egg-info");
    }
    let ext = n.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if embeddings::media(n).is_some() {
        return n.starts_with("credentials.");
    }
    n.starts_with("credentials.")
        || matches!(
            n,
            "credentials"
                | "shadow"
                | "gshadow"
                | "pass.txt"
                | "password.txt"
                | "passwords.txt"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | "id_dsa"
                | "id_ecdsa_sk"
                | "id_ed25519_sk"
        )
        || matches!(
            ext,
            "env"
                | "secrets"
                | "pem"
                | "key"
                | "p12"
                | "pfx"
                | "jks"
                | "kdbx"
                | "zip"
                | "gz"
                | "7z"
                | "tar"
                | "rar"
                | "gif"
                | "bmp"
                | "ico"
                | "mp3"
                | "mp4"
                | "wav"
                | "avi"
                | "mov"
                | "ttf"
                | "woff"
                | "woff2"
                | "exe"
                | "dll"
                | "so"
                | "dylib"
                | "pyc"
                | "class"
                | "o"
                | "a"
                | "doc"
                | "xls"
                | "ppt"
                | "pptx"
                | "sqlite"
                | "db"
        )
}
fn scan(
    tree: &dyn Tree,
    db: &Library,
    folder: &DocumentFolder,
    current: &dyn Fn() -> bool,
    // Tries to clear old copies out of a full library; false when none could go.
    room: &dyn Fn() -> bool,
    progress: &mut Progress,
    encoder: &mut embeddings::Encoder,
) -> Result<(), String> {
    let known = db
        .lock()
        .map_err(|_| "Library unavailable")?
        .folder_checkpoints(folder.id)
        .map_err(|e| e.to_string())?;
    let mut missing: HashSet<_> = known.keys().cloned().collect();
    let mut dirs = vec![(None, 0)];
    let mut visited = HashSet::new();
    let mut complete = true;
    let mut count = 0;
    let mut full = false;
    #[cfg(not(target_vendor = "apple"))]
    let scanner = std::cell::OnceCell::new();
    while let Some((parent, depth)) = dirs.pop() {
        if !current() {
            return Ok(());
        }
        let children = match tree.children(parent.as_deref()) {
            Ok(v) => v,
            Err(e) => {
                progress.problem(&e);
                complete = false;
                continue;
            }
        };
        count += children.len();
        if count > MAX_ENTRIES {
            return Err("Folder is too large for one scan. Choose a smaller folder.".into());
        }
        for entry in children {
            if !current() {
                return Ok(());
            }
            if skip(&entry.name, entry.directory) {
                continue;
            }
            if entry.directory {
                if depth >= 64 {
                    complete = false;
                    progress.problem("Folder nesting exceeds 64 levels");
                } else if visited.insert(entry.key.clone()) {
                    dirs.push((Some(entry.key), depth + 1));
                }
                continue;
            }
            #[cfg(not(target_vendor = "apple"))]
            if !encoder.available()
                && let Some((ext, video)) = embeddings::media(&entry.name.to_ascii_lowercase())
                && !(matches!(ext, "png" | "jpeg" | "jpg" | "webp")
                    || video && cfg!(target_os = "android"))
            {
                continue;
            }
            missing.remove(&entry.key);
            if entry.stamp.is_some() && entry.stamp.as_ref() == known.get(&entry.key) {
                continue;
            }
            if entry.size.is_some_and(|n| n > extract::MAX_FILE as u64) {
                if let Some(stamp) = &entry.stamp {
                    db.lock()
                        .map_err(|_| "Library unavailable")?
                        .skip_folder_file(folder.id, &entry.key, stamp)
                        .map_err(|e| e.to_string())?;
                }
                progress.skipped += 1;
                continue;
            }
            let result = (|| -> Result<bool, String> {
                let mut bytes = Vec::new();
                tree.open(&entry.key)?
                    .take(extract::MAX_FILE as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| e.to_string())?;
                if !current() {
                    return Ok(false);
                }
                let stamp = entry
                    .stamp
                    .clone()
                    .unwrap_or_else(|| pr3_core::trusted::Hash::of(&[&bytes]).to_hex());
                if known.get(&entry.key) == Some(&stamp) {
                    return Ok(false);
                }
                let visual = encoder.visual(tree, &entry, &bytes, current);
                if !current() {
                    return Ok(false);
                }
                let file = match search::extract_file(
                    &entry.name,
                    &bytes,
                    current,
                    #[cfg(not(target_vendor = "apple"))]
                    &scanner,
                    #[cfg(target_os = "android")]
                    |sample| tree.frame(&entry.key, sample),
                ) {
                    _ if !current() => return Ok(false),
                    Err(_) if visual.is_some() => extract::Extracted {
                        text: "Visual match only. No readable text.".into(),
                        notice: None,
                    },
                    // The same bytes fail the same way, and reading them can take a
                    // phone minutes: try again only once the file has changed.
                    Err(e) => {
                        db.lock()
                            .map_err(|_| "Library unavailable")?
                            .skip_folder_file(folder.id, &entry.key, &stamp)
                            .map_err(|e| e.to_string())?;
                        if e == "Unsupported binary file" || e == "No searchable text in this file"
                        {
                            progress.skipped += 1;
                            return Ok(false);
                        }
                        return Err(e);
                    }
                    Ok(file) => file,
                };
                let index = || -> Result<_, String> {
                    db.lock()
                        .map_err(|_| "Library unavailable")?
                        .index_file_snapshot(
                            &entry.name,
                            &file.text,
                            &bytes,
                            Some((folder.id, &entry.key, &stamp)),
                        )
                        .map_err(|e| e.to_string())
                };
                let document = match index() {
                    // The copies this scan just replaced may be what fills it.
                    Err(e) if e == LIBRARY_FULL && !full => {
                        full = !room();
                        if full {
                            return Err(e);
                        }
                        index()?
                    }
                    result => result?,
                };
                if let Some(v) = visual {
                    encoder.visuals.insert(document.id, v);
                }
                if let Some(notice) = &file.notice {
                    progress.problem(&format!("{}: {notice}", entry.name));
                }
                Ok(true)
            })();
            match result {
                Ok(true) => progress.indexed += 1,
                Ok(false) => {}
                Err(e) => progress.problem(&format!("{}: {e}", entry.name)),
            }
        }
    }
    if complete && current() {
        db.lock()
            .map_err(|_| "Library unavailable")?
            .finish_folder_scan(folder.id, &missing)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(all(test, desktop, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink, sync::Arc};
    /// Small files that all change on every `turn`.
    struct Changing {
        turn: std::cell::Cell<usize>,
        files: usize,
        dir: std::path::PathBuf,
    }
    impl Tree for Changing {
        fn children(&self, _: Option<&str>) -> Result<Vec<Entry>, String> {
            Ok((0..self.files)
                .map(|n| Entry {
                    key: format!("{n}.txt"),
                    name: format!("{n}.txt"),
                    directory: false,
                    stamp: Some(self.turn.get().to_string()),
                    size: None,
                })
                .collect())
        }
        fn open(&self, key: &str) -> Result<fs::File, String> {
            let path = self.dir.join(key);
            fs::write(&path, format!("copy{} of {key}", self.turn.get()))
                .and_then(|()| fs::File::open(path))
                .map_err(|e| e.to_string())
        }
    }
    #[test]
    fn a_file_that_cannot_be_read_is_tried_again_only_once_it_changed() {
        // Shows words nowhere, so every page of it goes through text recognition.
        const DRAWING: &[u8] = b"%PDF-1.5
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Count 1 /Kids [3 0 R] >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >> endobj
4 0 obj << /Length 22 >> stream
1 0 0 rg 9 9 80 80 re f
endstream endobj
trailer << /Size 5 /Root 1 0 R >>
";
        struct Counting {
            stamp: std::cell::Cell<&'static str>,
            opened: std::cell::Cell<usize>,
            path: std::path::PathBuf,
        }
        impl Tree for Counting {
            fn children(&self, _: Option<&str>) -> Result<Vec<Entry>, String> {
                Ok(vec![Entry {
                    key: "drawing.pdf".into(),
                    name: "drawing.pdf".into(),
                    directory: false,
                    stamp: Some(self.stamp.get().into()),
                    size: None,
                }])
            }
            fn open(&self, _: &str) -> Result<fs::File, String> {
                self.opened.set(self.opened.get() + 1);
                fs::File::open(&self.path).map_err(|e| e.to_string())
            }
        }
        let path = std::env::temp_dir().join(format!("pr3-drawing-{}.pdf", std::process::id()));
        fs::write(&path, DRAWING).unwrap();
        let db: Library = Arc::new(Mutex::new(
            pr3_memory_sqlite::SqliteMemory::open_in_memory().unwrap(),
        ));
        db.lock()
            .unwrap()
            .allow_document_folder("grant", "Drawings")
            .unwrap();
        let folder = db.lock().unwrap().document_folders().unwrap().remove(0);
        let tree = Counting {
            stamp: std::cell::Cell::new("one"),
            opened: std::cell::Cell::new(0),
            path: path.clone(),
        };
        let walk = |current: &dyn Fn() -> bool| {
            let mut progress = Progress::default();
            scan(
                &tree,
                &db,
                &folder,
                current,
                &|| false,
                &mut progress,
                &mut embeddings::Encoder::default(),
            )
            .unwrap();
            progress
        };
        // A scan that is stopped has learned nothing about the file.
        let left = std::cell::Cell::new(3);
        let stopping = || {
            left.set(left.get() - 1);
            left.get() >= 0
        };
        assert_eq!(walk(&stopping).errors, 0);
        assert_eq!(tree.opened.get(), 1);
        // The reason is given once, and the file is left alone from then on.
        let first = walk(&|| true);
        assert_eq!((first.errors, tree.opened.get()), (1, 2));
        assert!(
            first.message.starts_with("drawing.pdf: No readable text"),
            "{}",
            first.message
        );
        assert_eq!((walk(&|| true).errors, tree.opened.get()), (0, 2));
        tree.stamp.set("two");
        assert_eq!((walk(&|| true).errors, tree.opened.get()), (1, 3));
        fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_full_library_makes_room_by_clearing_replaced_copies() {
        let dir = std::env::temp_dir().join(format!("pr3-full-library-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db: Library = Arc::new(Mutex::new(
            pr3_memory_sqlite::SqliteMemory::open_in_memory().unwrap(),
        ));
        db.lock()
            .unwrap()
            .allow_document_folder("grant", "Changing")
            .unwrap();
        let folder = db.lock().unwrap().document_folders().unwrap().remove(0);
        // More than half the library: a full set of new copies does not fit beside the
        // set it replaces.
        const FILES: usize = 1200;
        let tree = Changing {
            turn: std::cell::Cell::new(1),
            files: FILES,
            dir: dir.clone(),
        };
        let walk = |room: &dyn Fn() -> bool| {
            let mut progress = Progress::default();
            scan(
                &tree,
                &db,
                &folder,
                &|| true,
                room,
                &mut progress,
                &mut embeddings::Encoder::default(),
            )
            .unwrap();
            progress
        };
        let asked = std::cell::Cell::new(0);
        let none = || {
            asked.set(asked.get() + 1);
            false
        };
        assert_eq!(walk(&none).indexed, FILES);
        tree.turn.set(2);
        let stuck = walk(&none);
        assert!(stuck.indexed < FILES && stuck.message.contains("library is full"));
        assert_eq!(asked.get(), 1, "once nothing can go, do not ask per file");

        let clear = || {
            let mut db = db.lock().unwrap();
            let old = db.archived_documents().unwrap();
            old.iter()
                .filter(|id| db.remove_archived_document(**id).unwrap())
                .count()
                > 0
        };
        let resumed = walk(&clear);
        assert_eq!(resumed.errors, 0, "{}", resumed.message);
        assert_eq!(stuck.indexed + resumed.indexed, FILES);
        clear();
        let db = db.lock().unwrap();
        assert_eq!(db.documents().unwrap().len(), FILES);
        assert!(db.search_documents("copy1").unwrap().is_empty());
        assert_eq!(db.search_documents("copy2").unwrap().len(), 5);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn changes_restart_deletion_and_revocation_preserve_citations_and_scope() {
        let base = std::env::temp_dir().join(format!("pr3-document-folder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("allowed");
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::create_dir_all(root.join("node_modules")).unwrap();
        fs::write(root.join("nested/notes.mdx"), "firstversion").unwrap();
        fs::write(root.join("password.txt"), "shouldneverindex").unwrap();
        fs::write(root.join("node_modules/library.js"), "shouldneverindex").unwrap();
        fs::write(base.join("outside.txt"), "shouldneverindex").unwrap();
        symlink(base.join("outside.txt"), root.join("alias.txt")).unwrap();
        let (token, label) = filesystem::grant(&root).unwrap();
        let store = || {
            Arc::new(Mutex::new(
                pr3_memory_sqlite::SqliteMemory::open(&base.join("db.sqlite")).unwrap(),
            ))
        };
        let db = store();
        db.lock()
            .unwrap()
            .allow_document_folder(&token, &label)
            .unwrap();
        let folder = db.lock().unwrap().document_folders().unwrap().remove(0);
        let walk = |db: &Library| {
            let mut p = Progress::default();
            scan(
                filesystem::tree(&token).unwrap().as_ref(),
                db,
                &folder,
                &|| true,
                &|| false,
                &mut p,
                &mut embeddings::Encoder::default(),
            )
            .unwrap();
            assert_eq!(p.errors, 0, "{}", p.message);
            p.indexed
        };
        assert_eq!(walk(&db), 1);
        assert!(
            db.lock()
                .unwrap()
                .search_documents("shouldneverindex")
                .unwrap()
                .is_empty()
        );
        let old = db
            .lock()
            .unwrap()
            .search_documents("firstversion")
            .unwrap()
            .remove(0);
        drop(db);
        let db = store();
        assert_eq!(walk(&db), 0);
        fs::write(root.join("nested/notes.mdx"), "secondversion new").unwrap();
        assert_eq!(walk(&db), 1);
        assert!(
            db.lock()
                .unwrap()
                .search_documents("firstversion")
                .unwrap()
                .is_empty()
        );
        assert!(
            db.lock()
                .unwrap()
                .document_passage(&old.source)
                .unwrap()
                .is_some()
        );
        fs::remove_file(root.join("nested/notes.mdx")).unwrap();
        assert_eq!(walk(&db), 0);
        assert!(
            db.lock()
                .unwrap()
                .search_documents("secondversion")
                .unwrap()
                .is_empty()
        );
        fs::write(root.join("keep.txt"), "manualremoval").unwrap();
        fs::write(root.join("survivor.txt"), "remainssearchable").unwrap();
        assert_eq!(walk(&db), 2);
        let id = db
            .lock()
            .unwrap()
            .search_documents("manualremoval")
            .unwrap()[0]
            .document;
        db.lock().unwrap().remove_document(id).unwrap();
        assert_eq!(walk(&db), 0);
        db.lock()
            .unwrap()
            .forget_document_folder(folder.id)
            .unwrap();
        assert_eq!(
            db.lock()
                .unwrap()
                .search_documents("remainssearchable")
                .unwrap()
                .len(),
            1
        );
        assert!(
            db.lock()
                .unwrap()
                .index_snapshot(
                    "late.txt",
                    "unwantedlatewrite",
                    Some((folder.id, "late", "1"))
                )
                .is_err()
        );
        assert!(
            db.lock()
                .unwrap()
                .search_documents("unwantedlatewrite")
                .unwrap()
                .is_empty()
        );
        fs::rename(&root, base.join("moved")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(filesystem::tree(&token).is_err());
        drop(db);
        fs::remove_dir_all(base).unwrap();
    }
}
