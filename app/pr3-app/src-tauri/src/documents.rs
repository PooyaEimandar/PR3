//! Explicit picker imports and revocable, native folder grants share one local index.
pub(crate) mod extract;
pub mod folders;
use base64::Engine;
use pr3_memory_sqlite::documents::{Document, Passage};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI64, Ordering},
};
use tauri::{Emitter, Manager, State};
pub struct Library(pub pr3_tool::documents::Library);
fn library(app: &tauri::AppHandle) -> Result<pr3_tool::documents::Library, String> {
    crate::storage::require_ready(app)?;
    app.try_state::<Library>()
        .map(|s| s.0.clone())
        .ok_or("Document library is unavailable".into())
}
#[tauri::command]
pub fn list_documents(app: tauri::AppHandle) -> Result<Vec<Document>, String> {
    library(&app)?
        .lock()
        .map_err(|_| "Document library is unavailable")?
        .documents()
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn import_document(
    app: tauri::AppHandle,
    name: String,
    text: String,
) -> Result<Document, String> {
    let extracted = extract::extract(&name, text.as_bytes())?;
    library(&app)?
        .lock()
        .map_err(|_| "Document library is unavailable")?
        .index_file_snapshot(&name, &extracted, text.as_bytes(), None)
        .map_err(|e| e.to_string())
}
struct Upload {
    key: String,
    name: String,
    total: usize,
    bytes: Vec<u8>,
}
#[derive(Default)]
pub struct Uploads {
    file: Mutex<Option<Upload>>,
    processing: Mutex<Option<(String, Arc<AtomicBool>)>>,
    // Only IDs produced by this running reader are eligible for reuse.
    last_pdf: AtomicI64,
}

impl Uploads {
    fn start(&self, key: &str) -> Result<Arc<AtomicBool>, String> {
        let stop = Arc::new(AtomicBool::new(false));
        if let Some((_, prev)) = self
            .processing
            .lock()
            .map_err(|_| "File importer is unavailable")?
            .replace((key.to_owned(), stop.clone()))
        {
            prev.store(true, Ordering::Release);
        }
        Ok(stop)
    }

    fn finish(&self, key: &str) {
        if let Ok(mut active) = self.processing.lock()
            && active.as_ref().is_some_and(|(id, _)| id == key)
        {
            active.take();
        }
    }

    fn append(
        &self,
        key: String,
        name: String,
        offset: usize,
        total: usize,
        bytes: &[u8],
    ) -> Result<Option<Upload>, String> {
        let mut slot = self
            .file
            .lock()
            .map_err(|_| "Document importer is unavailable")?;
        if offset == 0 {
            *slot = Some(Upload {
                key: key.clone(),
                name: name.clone(),
                total,
                bytes: Vec::new(),
            });
        }
        let upload = slot
            .as_mut()
            .filter(|u| {
                u.key == key && u.name == name && u.total == total && u.bytes.len() == offset
            })
            .ok_or("File selection changed. Select it again.")?;
        if bytes.len() > total.saturating_sub(offset) || offset > total {
            return Err("Invalid upload offset".into());
        }
        upload.bytes.extend_from_slice(bytes);
        if upload.bytes.len() < total {
            return Ok(None);
        }
        Ok(slot.take())
    }
}

#[tauri::command]
pub fn cancel_document_import(state: State<'_, Uploads>, key: String) -> Result<(), String> {
    if let Ok(active) = state.processing.lock()
        && let Some((id, stop)) = active.as_ref()
        && id == &key
    {
        stop.store(true, Ordering::Release);
    }
    let mut slot = state
        .file
        .lock()
        .map_err(|_| "Document importer is unavailable")?;
    if slot.as_ref().is_some_and(|u| u.key == key) {
        slot.take();
    }
    Ok(())
}

/// Bounded chunks work on Android's JSON IPC without building a file-sized
/// base64 string or passing a filesystem path to the renderer.
#[tauri::command]
pub async fn scan_photo_chunk(
    app: tauri::AppHandle,
    key: String,
    width: u32,
    height: u32,
    offset: usize,
    chunk: String,
) -> Result<Option<pr3_photos::Grid>, String> {
    crate::storage::require_ready(&app)?;
    if !(8..=pr3_photos::MAX_EDGE).contains(&width)
        || !(8..=pr3_photos::MAX_EDGE).contains(&height)
        || (width * height) as usize > pr3_photos::MAX_PIXELS
        || key.len() > 64
        || chunk.len() > 350_000
    {
        return Err("Invalid photo dimensions or chunk size.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(chunk)
        .map_err(|_| "Invalid photo bytes")?;
    let Some(photo) = app.state::<Uploads>().append(
        key,
        format!("pixels:{width}:{height}"),
        offset,
        (width * height) as usize,
        &bytes,
    )?
    else {
        return Ok(None);
    };
    // One scan at a time, outside the UI thread. Never index the pixels or text.
    tauri::async_runtime::spawn_blocking(move || {
        static SCAN: Mutex<()> = Mutex::new(());
        let _guard = SCAN
            .try_lock()
            .map_err(|_| "A photo is already being processed.")?;
        pr3_photos::Scanner::new()?
            .scan(&photo.bytes, width, height)
            .map(Some)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A workbook is an ephemeral input. Only the requested result crosses back to
/// the webview. No file, question or cell text is sent to the document index.
#[derive(serde::Deserialize)]
pub struct WorkbookQuery {
    question: String,
    sheet: Option<String>,
    metric: Option<String>,
    #[serde(default)]
    history: Vec<pr3_workbook::Exchange>,
}

#[derive(serde::Serialize)]
pub struct WorkbookResult {
    #[serde(flatten)]
    response: pr3_workbook::Response,
    model_required: bool,
}

#[tauri::command]
pub async fn analyze_workbook_chunk(
    app: tauri::AppHandle,
    key: String,
    offset: usize,
    total: usize,
    chunk: String,
    query: WorkbookQuery,
) -> Result<Option<WorkbookResult>, String> {
    let WorkbookQuery {
        question,
        sheet,
        metric,
        history,
    } = query;
    crate::storage::require_ready(&app)?;
    if total > pr3_workbook::MAX_BYTES
        || key.len() > 64
        || chunk.len() > 350_000
        || question.len() > 2048
        || history.len() > 5
        || sheet.as_ref().is_some_and(|s| s.len() > 128)
        || metric.as_ref().is_some_and(|s| s.len() > 512)
    {
        return Err("Check workbook and question size.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(chunk)
        .map_err(|_| "Invalid workbook bytes")?;
    let uploads = app.state::<Uploads>();
    let Some(file) = uploads.append(key.clone(), "workbook".into(), offset, total, &bytes)? else {
        return Ok(None);
    };
    let stop = uploads.start(&key)?;
    let backend = app.state::<crate::Host>().backend();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let book = pr3_workbook::read(&file.bytes)?;
        let mut result = pr3_workbook::ask(
            &book,
            &question,
            sheet.as_deref(),
            metric.as_deref(),
            &history,
        )?;
        let mut model_required = false;
        if let Some(prompt) = result.prompt.take()
            && !stop.load(Ordering::Acquire)
        {
            match backend.workbook_reply(&prompt, &stop) {
                Some(Ok(text)) => result.reply = Some(text),
                Some(Err(_)) => result.answer.notes.push(
                    "No supported model answer was available. Try a more specific question.".into(),
                ),
                None if result.answer.title == "Workbook question" => model_required = true,
                None => {}
            }
        }
        Ok::<_, String>(Some(WorkbookResult {
            response: result,
            model_required,
        }))
    })
    .await;
    uploads.finish(&key);
    result.map_err(|e| e.to_string())?
}

#[derive(serde::Serialize)]
pub struct Revision {
    saved: Option<String>,
}

#[tauri::command]
pub async fn revise_workbook_chunk(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    key: String,
    offset: usize,
    total: usize,
    chunk: String,
    edits: Vec<pr3_workbook::Edit>,
) -> Result<Option<Revision>, String> {
    crate::storage::require_ready(&app)?;
    if total > pr3_workbook::MAX_BYTES
        || key.len() > 64
        || chunk.len() > 350_000
        || edits.is_empty()
        || edits.len() > 32
        || edits.iter().any(|e| {
            e.cell.len() > 10
                || e.sheet.len() > 128
                || e.value.len() > 1024
                || e.before.len() > 1024
        })
    {
        return Err("Check the size of the workbook or proposed changes.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(chunk)
        .map_err(|_| "Invalid workbook bytes")?;
    let Some(file) =
        app.state::<Uploads>()
            .append(key, "revision".into(), offset, total, &bytes)?
    else {
        return Ok(None);
    };
    let copy =
        tauri::async_runtime::spawn_blocking(move || pr3_workbook::revise(&file.bytes, &edits))
            .await
            .map_err(|e| e.to_string())??;
    crate::storage::require_ready(&app)?;
    let saved = crate::photos::save(&app, &window, "PR3 Revised.xlsx", copy).await?;
    Ok(Some(Revision { saved }))
}

/// A file just added, and what is missing from it, if anything.
#[derive(serde::Serialize)]
pub struct Imported {
    #[serde(flatten)]
    document: Document,
    notice: Option<String>,
}

#[tauri::command]
pub async fn import_document_chunk(
    app: tauri::AppHandle,
    key: String,
    name: String,
    offset: usize,
    total: usize,
    chunk: String,
) -> Result<Option<Imported>, String> {
    let library = library(&app)?;
    if total > extract::MAX_FILE || name.len() > 200 || key.len() > 64 || chunk.len() > 350_000 {
        return Err("Invalid document upload size".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(chunk)
        .map_err(|_| "Invalid document bytes")?;
    let uploads = app.state::<Uploads>();
    let Some(file) = uploads.append(key.clone(), name, offset, total, &bytes)? else {
        return Ok(None);
    };
    let stop = uploads.start(&key)?;
    let events = app.clone();
    let previous = uploads.last_pdf.load(Ordering::Relaxed);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let check = || {
            if stop.load(Ordering::Acquire) {
                Err("Import stopped".to_owned())
            } else {
                Ok(())
            }
        };
        check()?;
        let pdf = file.name.to_ascii_lowercase().ends_with(".pdf");
        if pdf && previous > 0 {
            use sha2::{Digest, Sha256};
            // Hash outside the library lock, including for a changed file.
            let digest = Sha256::digest(&file.bytes).into();
            let cached = library
                .lock()
                .map_err(|_| "Document library is unavailable")?
                .manual_snapshot(previous, &file.name, &digest)
                .map_err(|e| e.to_string())?;
            check()?;
            if let Some(document) = cached {
                return Ok(Some(Imported {
                    document,
                    notice: None,
                }));
            }
        }
        let extracted = extract::extract_with_progress(&file.name, &file.bytes, |page, total| {
            check()?;
            let _ = events.emit("pdf-progress", (&file.key, page, total));
            Ok(())
        })?;
        let mut db = library
            .lock()
            .map_err(|_| "Document library is unavailable")?;
        check()?;
        let doc = db
            .index_file_snapshot(&file.name, &extracted.text, &file.bytes, None)
            .map_err(|e| e.to_string())?;
        if pdf {
            events
                .state::<Uploads>()
                .last_pdf
                .store(doc.id, Ordering::Relaxed);
        }
        Ok(Some(Imported {
            document: doc,
            notice: extracted.notice,
        }))
    })
    .await;
    uploads.finish(&key);
    result.map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn search_documents(
    app: tauri::AppHandle,
    query: String,
    document_ids: Option<Vec<i64>>,
) -> Result<Vec<Passage>, String> {
    library(&app)?
        .lock()
        .map_err(|_| "Document library is unavailable")?
        .search_documents_in(&query, document_ids.as_deref().unwrap_or_default())
        .map_err(|e| e.to_string())
}
#[derive(serde::Serialize)]
pub struct FileMatches {
    files: Vec<Document>,
    passages: Vec<Passage>,
}

#[tauri::command]
pub fn find_files(app: tauri::AppHandle, query: String) -> Result<FileMatches, String> {
    let query = query.trim();
    let library = library(&app)?;
    if query.is_empty() {
        return Ok(FileMatches {
            files: Vec::new(),
            passages: Vec::new(),
        });
    }
    let db = library
        .lock()
        .map_err(|_| "Document library is unavailable")?;
    let passages = db.search_documents(query).map_err(|e| e.to_string())?;
    let ids: Vec<_> = passages.iter().map(|hit| hit.document).collect();
    let files = db
        .matching_file_rows(query, &ids)
        .map_err(|e| e.to_string())?;
    Ok(FileMatches { files, passages })
}

#[tauri::command]
pub fn document_source(app: tauri::AppHandle, source: String) -> Result<Passage, String> {
    library(&app)?
        .lock()
        .map_err(|_| "Document library is unavailable")?
        .document_passage(&source)
        .map_err(|e| e.to_string())?
        .ok_or("This source was removed".into())
}
#[tauri::command]
pub async fn remove_document(
    app: tauri::AppHandle,
    host: State<'_, crate::host::Host>,
    id: i64,
) -> Result<(), String> {
    host.remove_document(&library(&app)?, id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_chunks_cannot_mix_selections_or_index_partial_content() {
        let bytes = include_bytes!("../../test/fixtures/documents/archive.pdf");
        let uploads = Uploads::default();
        let append = |key: &str, n, total, part: &[u8]| {
            uploads.append(key.into(), "archive.pdf".into(), n, total, part)
        };
        assert!(
            append("old", 0, bytes.len(), &bytes[..12])
                .unwrap()
                .is_none()
        );
        assert!(
            append("new", 0, bytes.len(), &bytes[..100])
                .unwrap()
                .is_none()
        );
        assert!(append("old", 12, bytes.len(), &bytes[12..]).is_err());
        assert!(append("new", 100, 101, &bytes[100..101]).is_err());
        let complete = append("new", 100, bytes.len(), &bytes[100..])
            .unwrap()
            .unwrap();
        assert!(
            extract::extract(&complete.name, &complete.bytes)
                .unwrap()
                .contains("drawer 83")
        );
        assert!(append("new", 100, bytes.len(), &bytes[100..]).is_err());
    }
}
