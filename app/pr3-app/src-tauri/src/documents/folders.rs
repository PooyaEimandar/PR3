//! The renderer can request a picker or revoke a row ID. Only native code handles
//! folder capabilities. A single worker serializes scans and coalesces refreshes.
use super::{extract, library};
use pr3_memory_sqlite::document_folders::DocumentFolder;
use pr3_tool::documents::Library;
use serde::Serialize;
use std::{
    collections::HashSet,
    io::Read,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
#[cfg(target_os = "android")]
pub mod android;
#[cfg(not(target_os = "android"))]
mod filesystem;
#[cfg(target_os = "ios")]
mod ios;

const MAX_ENTRIES: usize = 100_000;
const INTERVAL: Duration = Duration::from_secs(15 * 60);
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
}
#[derive(Clone, Default, Serialize)]
pub struct Progress {
    running: bool,
    indexed: usize,
    skipped: usize,
    errors: usize,
    message: String,
}
#[derive(Serialize)]
pub struct FolderInfo {
    id: i64,
    label: String,
}
#[derive(Serialize)]
pub struct FolderStatus {
    folders: Vec<FolderInfo>,
    progress: Progress,
}
pub struct Scanner {
    wake: mpsc::SyncSender<()>,
    generation: AtomicU64,
    grant_changes: tauri::async_runtime::Mutex<()>,
    progress: Mutex<Progress>,
}

pub fn start(app: &AppHandle) {
    let (wake, rx) = mpsc::sync_channel(1);
    app.manage(Scanner {
        wake,
        generation: AtomicU64::new(0),
        grant_changes: tauri::async_runtime::Mutex::new(()),
        progress: Mutex::default(),
    });
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            let mut periodic = false;
            if let Ok(db) = library(&app) {
                let state = app.state::<Scanner>();
                let generation = state.generation.load(Ordering::Acquire);
                let folders = db
                    .lock()
                    .ok()
                    .and_then(|s| s.document_folders().ok())
                    .unwrap_or_default();
                if !folders.is_empty() {
                    periodic = true;
                    let mut progress = Progress {
                        running: true,
                        ..Progress::default()
                    };
                    publish(&app, &state, &progress);
                    for folder in folders {
                        let current = || state.generation.load(Ordering::Acquire) == generation;
                        if !current() {
                            break;
                        }
                        let result = open_tree(&app, &folder.grant).and_then(|tree| {
                            scan(tree.as_ref(), &db, &folder, &current, &mut progress)
                        });
                        if let Err(e) = result {
                            progress.problem(&format!("{}: {e}", folder.label));
                        }
                    }
                    progress.running = false;
                    publish(&app, &state, &progress);
                }
            }
            let stopped = if periodic {
                matches!(
                    rx.recv_timeout(INTERVAL),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                )
            } else {
                rx.recv().is_err()
            };
            if stopped {
                break;
            }
        }
    });
}
fn publish(app: &AppHandle, state: &Scanner, progress: &Progress) {
    if let Ok(mut p) = state.progress.lock() {
        *p = progress.clone();
    }
    let _ = app.emit("document-scan", progress);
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
pub fn document_folder_status(app: AppHandle) -> Result<FolderStatus, String> {
    let folders = library(&app)?
        .lock()
        .map_err(|_| "Library unavailable")?
        .document_folders()
        .map_err(|e| e.to_string())?;
    let progress = app
        .state::<Scanner>()
        .progress
        .lock()
        .map_err(|_| "Scanner unavailable")?
        .clone();
    Ok(FolderStatus {
        folders: folders
            .into_iter()
            .map(|f| FolderInfo {
                id: f.id,
                label: f.label,
            })
            .collect(),
        progress,
    })
}
#[tauri::command]
pub async fn choose_document_folder(app: AppHandle, _window: WebviewWindow) -> Result<(), String> {
    let db = library(&app)?;
    let scanner = app.state::<Scanner>();
    let _grant_change = scanner.grant_changes.lock().await;
    #[cfg(desktop)]
    let picked = if let Some(dir) = rfd::AsyncFileDialog::new()
        .set_title("Allow PR3 to index a folder")
        .set_parent(&_window)
        .pick_folder()
        .await
    {
        Some(filesystem::grant(dir.path())?)
    } else {
        None
    };
    #[cfg(target_os = "android")]
    let picked = android::pick(&app).await?;
    #[cfg(target_os = "ios")]
    let picked = ios::pick(&_window).await?;
    if let Some((grant, label)) = picked {
        let saved = db
            .lock()
            .map_err(|_| "Library unavailable")?
            .allow_document_folder(&grant, &label)
            .map_err(|e| e.to_string());
        #[cfg(target_os = "android")]
        if saved.is_err() {
            let _ = android::release(&app, &grant).await;
        }
        saved?;
        let _ = app.state::<Scanner>().wake.try_send(());
    }
    Ok(())
}
#[tauri::command]
pub fn scan_document_folders(app: AppHandle) -> Result<(), String> {
    library(&app)?;
    let _ = app.state::<Scanner>().wake.try_send(());
    Ok(())
}
#[tauri::command]
pub async fn forget_document_folder(app: AppHandle, id: i64) -> Result<(), String> {
    let db = library(&app)?;
    let state = app.state::<Scanner>();
    let _grant_change = state.grant_changes.lock().await;
    #[cfg(target_os = "android")]
    let token = db
        .lock()
        .map_err(|_| "Library unavailable")?
        .document_folders()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|f| f.id == id)
        .map(|f| f.grant);
    db.lock()
        .map_err(|_| "Library unavailable")?
        .forget_document_folder(id)
        .map_err(|e| e.to_string())?;
    state.generation.fetch_add(1, Ordering::AcqRel);
    let _ = state.wake.try_send(());
    #[cfg(target_os = "android")]
    if let Some(token) = token {
        android::release(&app, &token).await?;
    }
    Ok(())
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
                | "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "bmp"
                | "ico"
                | "webp"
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
                | "xlsx"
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
    progress: &mut Progress,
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
                    .unwrap_or_else(|| pr3_core::trusted::Hash::of(&[&bytes]).to_hex());
                if known.get(&entry.key) == Some(&stamp) {
                    return Ok(false);
                }
                let text = match extract::extract(&entry.name, &bytes) {
                    Err(e)
                        if e == "Unsupported binary file"
                            || e == "No searchable text in this file" =>
                    {
                        db.lock()
                            .map_err(|_| "Library unavailable")?
                            .skip_folder_file(folder.id, &entry.key, &stamp)
                            .map_err(|e| e.to_string())?;
                        progress.skipped += 1;
                        return Ok(false);
                    }
                    result => result?,
                };
                if !current() {
                    return Ok(false);
                }
                db.lock()
                    .map_err(|_| "Library unavailable")?
                    .index_file_snapshot(
                        &entry.name,
                        &text,
                        &bytes,
                        Some((folder.id, &entry.key, &stamp)),
                    )
                    .map_err(|e| e.to_string())?;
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
                &mut p,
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
