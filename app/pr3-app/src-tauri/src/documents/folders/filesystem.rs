use super::{Entry, MAX_ENTRIES, Tree};
use cap_std::{ambient_authority, fs::Dir};
use std::path::Path;
#[cfg(desktop)]
pub(super) fn grant(path: &Path) -> Result<(String, String), String> {
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let dir = Dir::open_ambient_dir(&path, ambient_authority()).map_err(|e| e.to_string())?;
    let token = serde_json::to_string(&(&path, identity(&dir)?)).map_err(|e| e.to_string())?;
    Ok((token, path.display().to_string()))
}
#[cfg(desktop)]
fn identity(dir: &Dir) -> Result<(u64, u64), String> {
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt;
        let m = dir.dir_metadata().map_err(|e| e.to_string())?;
        Ok((m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let file = dir.try_clone().map_err(|e| e.to_string())?.into_std_file();
        let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // SAFETY: this handle belongs to the open directory. On success Windows initializes info.
        unsafe {
            if GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let info = info.assume_init();
            Ok((
                u64::from(info.dwVolumeSerialNumber),
                (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
            ))
        }
    }
}
struct Filesystem {
    root: Dir,
    #[cfg(target_os = "ios")]
    _scope: super::ios::Access,
}
pub(super) fn tree(token: &str) -> Result<Box<dyn Tree>, String> {
    #[cfg(desktop)]
    {
        let (path, stored): (std::path::PathBuf, (u64, u64)) =
            serde_json::from_str(token).map_err(|e| e.to_string())?;
        let root = Dir::open_ambient_dir(&path, ambient_authority()).map_err(|e| e.to_string())?;
        if identity(&root)? != stored || path.canonicalize().map_err(|e| e.to_string())? != path {
            return Err("Folder changed. Grant access again in Settings.".into());
        }
        Ok(Box::new(Filesystem { root }))
    }
    #[cfg(target_os = "ios")]
    {
        let scope = super::ios::Access::begin(token)?;
        let root =
            Dir::open_ambient_dir(&scope.path, ambient_authority()).map_err(|e| e.to_string())?;
        Ok(Box::new(Filesystem {
            root,
            _scope: scope,
        }))
    }
}
impl Tree for Filesystem {
    fn children(&self, parent: Option<&str>) -> Result<Vec<Entry>, String> {
        let parent = Path::new(parent.unwrap_or(""));
        let iter = if parent.as_os_str().is_empty() {
            self.root.entries()
        } else {
            self.root.read_dir(parent)
        }
        .map_err(|e| e.to_string())?;
        let mut result = Vec::new();
        for child in iter {
            let child = child.map_err(|e| e.to_string())?;
            let Ok(name) = child.file_name().into_string() else {
                continue;
            };
            let kind = child.file_type().map_err(|e| e.to_string())?;
            if !(kind.is_dir() || kind.is_file()) || super::skip(&name, kind.is_dir()) {
                continue;
            }
            let key = parent.join(&name);
            let meta = self
                .root
                .symlink_metadata(&key)
                .map_err(|e| e.to_string())?;
            if meta.is_symlink() {
                continue;
            }
            let stamp = meta
                .modified()
                .ok()
                .and_then(|t| t.into_std().duration_since(std::time::UNIX_EPOCH).ok())
                .map(|t| format!("{}:{}", meta.len(), t.as_nanos()));
            result.push(Entry {
                key: key.to_string_lossy().into_owned(),
                name,
                directory: kind.is_dir(),
                size: Some(meta.len()),
                stamp,
            });
            if result.len() > MAX_ENTRIES {
                return Err("Too many directory entries. Select a smaller folder.".into());
            }
        }
        Ok(result)
    }
    fn open(&self, key: &str) -> Result<std::fs::File, String> {
        self.root
            .open(key)
            .map(|f| f.into_std())
            .map_err(|e| e.to_string())
    }
}
