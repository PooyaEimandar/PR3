//! Which chat works on which project. A chat has at most one, and it stays until the user
//! closes it, picks another or deletes the chat.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::copy::{Project, remove_folder};

#[derive(Debug)]
pub struct Workspaces {
    /// Holds the copies, one folder each.
    home: PathBuf,
    /// Holds what their programs build, in folders of the same names.
    caches: PathBuf,
    open: Mutex<Vec<Arc<Project>>>,
}

impl Workspaces {
    /// Finds the copies left from earlier. One that no chat took up is deleted, and so is
    /// what is left of a copy that was cut short.
    pub fn new(home: &Path, caches: &Path) -> Self {
        let mut open = Vec::new();
        for entry in fs::read_dir(home).into_iter().flatten().flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            match Project::load(entry.path(), caches).filter(|p| p.session().is_some()) {
                Some(project) => open.push(Arc::new(project)),
                None => {
                    let _ = remove_folder(&caches.join(entry.file_name()));
                    let _ = remove_folder(&entry.path());
                }
            }
        }
        Self {
            home: home.to_path_buf(),
            caches: caches.to_path_buf(),
            open: Mutex::new(open),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Arc<Project>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The project of a chat, or the one picked for a chat that has no message yet.
    pub fn of(&self, session: Option<u64>) -> Option<Arc<Project>> {
        self.lock().iter().find(|p| p.session() == session).cloned()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Project>> {
        self.lock().iter().find(|p| p.id() == id).cloned()
    }

    /// Copies `source` for a chat, in place of what it had.
    pub fn choose(&self, session: Option<u64>, source: &Path) -> Result<Arc<Project>, String> {
        let project = Arc::new(Project::open(&self.home, &self.caches, source)?);
        if let Some(session) = session {
            project.bind(session)?;
        }
        self.close(session);
        self.lock().push(Arc::clone(&project));
        Ok(project)
    }

    /// Gives a project to the chat that uses it from now on: the one it was picked for, one
    /// that follows that one up, or the chat a message opened after a long pause.
    pub fn hand_to(&self, id: &str, session: u64) -> Result<Arc<Project>, String> {
        let project = self
            .get(id)
            .ok_or("PR3's copy of this folder is gone. Choose the folder again.")?;
        if project.session() != Some(session) {
            self.close(Some(session));
            project.bind(session)?;
        }
        Ok(project)
    }

    /// Deletes the copy of a chat. The user's folder stays as it is.
    pub fn close(&self, session: Option<u64>) {
        let mut open = self.lock();
        open.retain(|p| {
            let gone = p.session() == session;
            if gone {
                // What cannot be deleted now is deleted at the next start: a copy without
                // its record is nobody's.
                let _ = p.delete();
            }
            !gone
        });
    }

    /// Deletes every copy whose chat is gone.
    pub fn keep(&self, exists: impl Fn(u64) -> bool) {
        let gone: Vec<u64> = self
            .lock()
            .iter()
            .filter_map(|p| p.session())
            .filter(|s| !exists(*s))
            .collect();
        for session in gone {
            self.close(Some(session));
        }
    }
}
