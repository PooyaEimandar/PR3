//! Research settings and saved-source inspection. Credentials never enter IPC replies.
use pr3_memory_sqlite::research::{Evidence, SearchProvider};
use serde::Serialize;
use tauri::{AppHandle, Manager};

#[tauri::command]
pub fn chat_scope(
    app: AppHandle,
    host: tauri::State<'_, crate::host::Host>,
) -> Result<Vec<String>, String> {
    crate::storage::require_ready(&app)?;
    host.chat_scope()
}

fn library(app: &AppHandle) -> Result<pr3_tool::documents::Library, String> {
    crate::storage::require_ready(app)?;
    app.try_state::<crate::documents::Library>()
        .map(|s| s.0.clone())
        .ok_or("Research storage is unavailable".into())
}
#[derive(Serialize)]
pub struct Settings {
    provider: SearchProvider,
    configured: bool,
    web_enabled: bool,
}
#[tauri::command]
pub fn research_settings(app: AppHandle) -> Result<Settings, String> {
    let library = library(&app)?;
    let db = library
        .lock()
        .map_err(|_| "Research storage is unavailable")?;
    let provider = db.research_search_provider().map_err(|e| e.to_string())?;
    let configured = db
        .research_search_configured(provider)
        .map_err(|e| e.to_string())?;
    Ok(Settings {
        provider,
        configured,
        web_enabled: app
            .try_state::<crate::web::Web>()
            .is_some_and(|s| s.info().on),
    })
}
#[tauri::command]
pub fn set_research_provider(app: AppHandle, provider: SearchProvider) -> Result<(), String> {
    library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .set_research_search_provider(provider)
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn set_research_key(
    app: AppHandle,
    provider: SearchProvider,
    key: String,
) -> Result<(), String> {
    crate::storage::require_encrypted(&app)?;
    let key = zeroize::Zeroizing::new(key);
    library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .set_research_search_key(provider, key.trim())
        .map_err(|e| e.to_string())
}
/// A finding a later research task may cite, as Settings → Web lists it (docs RFC-003).
/// The page text it came from stays in storage, for the research tool alone.
#[derive(Serialize)]
pub struct FindingView {
    id: i64,
    task: u64,
    question: String,
    quote: String,
    url: String,
    title: String,
    captured_at: u64,
    found_at: u64,
}
/// Every finding kept for later questions, newest first, or one task's.
#[tauri::command]
pub fn research_findings(app: AppHandle, task: Option<u64>) -> Result<Vec<FindingView>, String> {
    let findings = library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .research_findings(task)
        .map_err(|e| e.to_string())?;
    Ok(findings
        .into_iter()
        .map(|f| FindingView {
            id: f.id,
            task: f.task,
            question: f.kept.question,
            quote: f.kept.quote,
            url: f.kept.url,
            title: f.kept.title,
            captured_at: f.kept.captured_at,
            found_at: f.found_at,
        })
        .collect())
}
/// Forgets one finding; its task, chat and saved sources stay.
#[tauri::command]
pub fn forget_research_finding(app: AppHandle, id: i64) -> Result<bool, String> {
    library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .forget_research_finding(id)
        .map_err(|e| e.to_string())
}
/// Forgets a task's findings, or every finding.
#[tauri::command]
pub fn forget_research_findings(app: AppHandle, task: Option<u64>) -> Result<usize, String> {
    library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .forget_research_findings(task)
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub fn research_source(app: AppHandle, source: String) -> Result<Evidence, String> {
    let task = source
        .strip_prefix("research:")
        .and_then(|s| s.split(':').next())
        .and_then(|s| s.parse::<u64>().ok())
        .ok_or("Invalid research source")?;
    library(&app)?
        .lock()
        .map_err(|_| "Research storage is unavailable")?
        .research_source(task, &source)
        .map_err(|e| e.to_string())?
        .ok_or("This research source was removed or is on another device".into())
}
