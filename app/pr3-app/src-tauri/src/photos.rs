//! An explicit export is the only persistent effect of a photo session.
#[cfg(any(not(target_os = "android"), test))]
use crate::task::export;
use crate::{share, storage};
#[cfg(any(not(target_os = "android"), test))]
use std::path::{Path, PathBuf};
use tauri::{AppHandle, WebviewWindow};

// FileProvider grants are tied to a URI. Never let an old grant name a
// subsequent workbook, even after the previous cache contents are cleared.
#[cfg(any(not(target_os = "android"), test))]
fn stage(root: &Path, name: &str, bytes: &[u8]) -> std::io::Result<(tempfile::TempDir, PathBuf)> {
    std::fs::create_dir_all(root)?;
    let session = tempfile::Builder::new()
        .prefix("photos-")
        .rand_bytes(16)
        .tempdir_in(root)?;
    let file = session.path().join(name);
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
    save(&app, &window, "PR3 Photos.xlsx", bytes).await
}

#[tauri::command]
pub async fn export_analysis(
    app: AppHandle,
    window: WebviewWindow,
    rows: Vec<Vec<String>>,
) -> Result<Option<String>, String> {
    storage::require_ready(&app)?;
    let bytes = pr3_photos::report_workbook(&rows)?;
    save(&app, &window, "PR3 Analysis.xlsx", bytes).await
}

#[cfg(target_os = "android")]
pub(crate) async fn save(
    app: &AppHandle,
    _window: &WebviewWindow,
    name: &str,
    bytes: Vec<u8>,
) -> Result<Option<String>, String> {
    share::save_workbook(app, name, bytes).await
}

#[cfg(not(target_os = "android"))]
pub(crate) async fn save(
    app: &AppHandle,
    window: &WebviewWindow,
    name: &str,
    bytes: Vec<u8>,
) -> Result<Option<String>, String> {
    let root = export::dir(app)?;
    if cfg!(mobile) {
        export::clear(&root);
    }
    let (session, file) = stage(&root, name, &bytes).map_err(|e| e.to_string())?;
    let result = share::files(app, window, &[file]).await?;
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
        let (first, old) = stage(&root, "PR3 Photos.xlsx", b"first")?;
        let _ = first.keep();
        export::clear(&root);
        let (second, new) = stage(&root, "PR3 Photos.xlsx", b"second")?;
        assert_ne!(old, new);
        assert!(!old.exists());
        assert_eq!(std::fs::read(&new)?, b"second");
        drop(second);
        assert!(!new.exists());
        Ok(())
    }
}
