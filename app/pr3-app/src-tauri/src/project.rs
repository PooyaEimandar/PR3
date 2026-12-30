//! The folders the user lets an ability work on (docs RFC-004, Sec. 5). PR3 works on its
//! own copy (`pr3-workspace`); only the commands here, which the user's clicks call, write
//! to the folder itself.

use std::sync::Arc;

use pr3_core::SessionId;
use pr3_workspace::{Change, Project, Workspaces};
use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use crate::host::Host;

/// The copies PR3 keeps, for the commands.
pub struct Folders(Arc<Workspaces>);

/// A chat's folder, as the composer and the chat show it.
#[derive(Debug, Serialize)]
pub struct View {
    id: String,
    name: String,
    path: String,
    /// Files that differ from the user's folder.
    changed: usize,
    can_undo: bool,
    /// What PR3 did not copy, with the reason.
    left_out: Vec<String>,
}

impl crate::host::Projects for Workspaces {
    fn begin(&self, project: Option<&str>, session: SessionId) -> Result<(), String> {
        // Asking an old message again names the folder it used then. If that one is gone,
        // the folder the chat shows now is the one the user means.
        let project = match project.and_then(|id| self.get(id)) {
            Some(project) => self.hand_to(project.id(), session.0)?,
            None => self
                .of(Some(session.0))
                .ok_or("Choose the project's folder first, beside the ability.")?,
        };
        project.refresh()
    }

    fn keep(&self, exists: &dyn Fn(u64) -> bool) {
        Self::keep(self, exists);
    }
}

/// Opens the copies kept from earlier. None if the app has no folder of its own.
pub fn open(app: &AppHandle) -> Option<Arc<Workspaces>> {
    let home = app.path().app_data_dir().ok()?.join("project");
    let caches = app.path().app_cache_dir().ok()?.join("project");
    Some(manage(app, Arc::new(Workspaces::new(&home, &caches))))
}

pub fn manage(app: &AppHandle, spaces: Arc<Workspaces>) -> Arc<Workspaces> {
    app.manage(Folders(Arc::clone(&spaces)));
    spaces
}

fn view(project: &Project) -> Result<View, String> {
    Ok(View {
        id: project.id().into(),
        name: project.name(),
        path: project.source().display().to_string(),
        changed: project.changed()?,
        can_undo: project.can_undo(),
        left_out: project.left_out(),
    })
}

/// While PR3 answers, its tools change the copy.
fn at_rest(host: &Host, session: Option<u64>) -> Result<(), String> {
    match session {
        Some(id) if host.task_running(SessionId(id))? => {
            Err("PR3 is still working on this folder. Wait for it, or stop it first.".into())
        }
        _ => Ok(()),
    }
}

/// Copying and comparing a big folder takes a while, so it never runs on the window's
/// own thread.
async fn work<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|e| e.to_string())?
}

async fn on<T: Send + 'static>(
    app: &AppHandle,
    id: &str,
    job: impl FnOnce(&Project) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let project = app
        .state::<Folders>()
        .0
        .get(id)
        .ok_or("PR3's copy of this folder is gone. Choose the folder again.")?;
    at_rest(&app.state::<Host>(), project.session())?;
    work(move || job(&project)).await
}

#[cfg(not(feature = "e2e"))]
async fn pick(window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    rfd::AsyncFileDialog::new()
        .set_title("Choose the project PR3 may work on")
        .set_parent(window)
        .pick_folder()
        .await
        .map(|folder| folder.path().to_path_buf())
}

/// No driver can answer the system's dialog.
#[cfg(feature = "e2e")]
async fn pick(_: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    std::env::var_os("PR3_E2E_DIR").map(|dir| std::path::PathBuf::from(dir).join("project"))
}

/// Asks for a folder and copies it for the chat `task`, or for the next new one. None if
/// the user changed their mind.
#[tauri::command]
pub async fn choose_project(
    app: AppHandle,
    window: tauri::WebviewWindow,
    task: Option<u64>,
) -> Result<Option<View>, String> {
    at_rest(&app.state::<Host>(), task)?;
    let Some(folder) = pick(&window).await else {
        return Ok(None);
    };
    at_rest(&app.state::<Host>(), task)?;
    let spaces = Arc::clone(&app.state::<Folders>().0);
    work(move || view(&*spaces.choose(task, &folder)?).map(Some)).await
}

/// The folder of a chat, or the one chosen for the next new chat.
#[tauri::command]
pub async fn chat_project(
    folders: State<'_, Folders>,
    task: Option<u64>,
) -> Result<Option<View>, String> {
    let Some(project) = folders.0.of(task) else {
        return Ok(None);
    };
    work(move || view(&project).map(Some)).await
}

#[tauri::command]
pub async fn project_changes(app: AppHandle, id: String) -> Result<Vec<Change>, String> {
    on(&app, &id, Project::changes).await
}

/// Writes PR3's changes to the user's folder.
#[tauri::command]
pub async fn apply_project(app: AppHandle, id: String) -> Result<View, String> {
    on(&app, &id, |project| {
        project.apply()?;
        view(project)
    })
    .await
}

/// Takes the last applied changes out of the user's folder again.
#[tauri::command]
pub async fn undo_project(app: AppHandle, id: String) -> Result<View, String> {
    on(&app, &id, |project| {
        project.undo()?;
        view(project)
    })
    .await
}

/// Throws PR3's changes away. The user's folder was never touched by them.
#[tauri::command]
pub async fn discard_project(app: AppHandle, id: String) -> Result<View, String> {
    on(&app, &id, |project| {
        project.discard()?;
        view(project)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Projects as _;

    #[test]
    fn a_message_brings_its_folder_along_and_an_old_one_falls_back_to_the_chats() {
        let dir = tempfile::tempdir().unwrap();
        let mine = dir.path().join("mine");
        std::fs::create_dir(&mine).unwrap();
        std::fs::write(mine.join("a.txt"), "one\n").unwrap();
        let spaces = Workspaces::new(&dir.path().join("copy"), &dir.path().join("cache"));
        let none = spaces.begin(None, SessionId(1)).unwrap_err();
        assert!(none.contains("beside the ability"), "{none}");

        let id = spaces.choose(None, &mine).unwrap().id().to_string();
        spaces.begin(Some(&id), SessionId(1)).unwrap();
        assert_eq!(spaces.of(Some(1)).unwrap().id(), id);
        // The user chose the folder again since; the old message names the first copy.
        let second = spaces.choose(Some(1), &mine).unwrap().id().to_string();
        spaces.begin(Some(&id), SessionId(1)).unwrap();
        assert_eq!(spaces.of(Some(1)).unwrap().id(), second);
        // A folder that is gone is said before the model starts.
        std::fs::remove_dir_all(&mine).unwrap();
        assert!(spaces.begin(Some(&second), SessionId(1)).is_err());

        spaces.keep(|chat| chat != 1);
        assert!(spaces.get(&second).is_none());
    }
}
