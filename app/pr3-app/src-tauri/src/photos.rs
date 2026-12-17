//! An explicit export is the only persistent effect of a photo session.
use crate::{share, storage, task::export};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, WebviewWindow};

// FileProvider grants are tied to a URI. Never let an old grant name a
// subsequent workbook, even after the previous cache contents are cleared.
fn stage(root: &Path, bytes: &[u8]) -> std::io::Result<(tempfile::TempDir, PathBuf)> {
    std::fs::create_dir_all(root)?;
    let session = tempfile::Builder::new()
        .prefix("photos-")
        .rand_bytes(16)
        .tempdir_in(root)?;
    let file = session.path().join("PR3 Photos.xlsx");
    std::fs::write(&file, bytes)?;
    Ok((session, file))
}

#[tauri::command]
pub async fn export_photos(
    app: AppHandle,
    window: WebviewWindow,
    rows: Vec<pr3_photos::Row>,
    numbers: bool,
) -> Result<Option<String>, String> {
    storage::require_ready(&app)?;
    let bytes = tauri::async_runtime::spawn_blocking(move || pr3_photos::workbook(&rows, numbers))
        .await
        .map_err(|e| e.to_string())??;
    let root = export::dir(&app)?;
    if cfg!(mobile) {
        export::clear(&root);
    }
    let (session, file) = stage(&root, &bytes).map_err(|e| e.to_string())?;
    let result = share::files(&app, &window, &[file]).await?;
    // The receiving app may open its URI after the picker returns. Mobile
    // keeps this one directory until the next export or startup.
    if cfg!(mobile) {
        let _ = session.keep();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_earlier_share_cannot_open_the_next_workbook() -> std::io::Result<()> {
        let cache = tempfile::tempdir()?;
        let root = cache.path().join("export");
        let (first, old) = stage(&root, b"first")?;
        let _ = first.keep();
        export::clear(&root);
        let (second, new) = stage(&root, b"second")?;
        assert_ne!(old, new);
        assert!(!old.exists());
        assert_eq!(std::fs::read(&new)?, b"second");
        drop(second);
        assert!(!new.exists());
        Ok(())
    }
}
