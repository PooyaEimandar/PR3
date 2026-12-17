//! The browser supplies I/O and drives the same owned step interface as native hosts.
#![forbid(unsafe_code)]

use pr3_core::{Config, Core, Input, SessionId, Timestamp, ToolSpec, view::ProposedToolCall};
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

#[path = "../../../crate/pr3-tool/src/research_scope/domains.rs"]
mod domains;

/// Called only by the local photo worker. Neither operation enters the chat.
#[wasm_bindgen]
pub fn scan_photo(pixels: &[u8], width: u32, height: u32) -> Result<String, String> {
    let grid = pr3_photos::Scanner::new()?.scan(pixels, width, height)?;
    serde_json::to_string(&grid).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub fn photo_workbook(rows: &str, numbers: bool) -> Result<Vec<u8>, String> {
    if rows.len() > 8 * 1024 * 1024 {
        return Err("Split the table into smaller workbooks.".into());
    }
    let rows: Vec<pr3_photos::Row> = serde_json::from_str(rows).map_err(|e| e.to_string())?;
    pr3_photos::workbook(&rows, numbers).map_err(String::from)
}

/// A chat can narrow a submitted website restriction until it is cleared.
#[wasm_bindgen]
pub fn search_domains(
    mut saved: Vec<String>,
    message: &str,
    websites: &str,
) -> Result<Vec<String>, String> {
    if websites.len() > 200 {
        return Err("Use up to 200 bytes for website domains.".into());
    }
    let inline = message
        .to_ascii_lowercase()
        .rfind("sources only:")
        .map(|at| &message[at + "sources only:".len()..]);
    for list in inline
        .into_iter()
        .chain((!websites.trim().is_empty()).then_some(websites))
    {
        let requested = domains::parse_hosts(list)?;
        saved = if saved.is_empty() {
            requested
        } else {
            domains::intersect_hosts(&saved, &requested)
        };
        if saved.is_empty() {
            return Err("These websites do not overlap this chat’s sources. Clear the chat to choose different websites.".into());
        }
    }
    Ok(saved)
}

/// The download worker hashes chunks without copying an entire GGUF into Wasm memory.
#[wasm_bindgen]
#[derive(Default)]
pub struct ModelDigest(Sha256);

#[wasm_bindgen]
impl ModelDigest {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn update(&mut self, chunk: &[u8]) {
        self.0.update(chunk);
    }

    pub fn hex(self) -> String {
        format!("{:x}", self.0.finalize())
    }
}

#[wasm_bindgen]
pub struct BrowserCore(Core);

#[wasm_bindgen]
impl BrowserCore {
    #[wasm_bindgen(constructor)]
    pub fn new(tools: &str) -> Result<Self, String> {
        let mut core = Core::new(Config::default());
        for spec in serde_json::from_str::<Vec<ToolSpec>>(tools).map_err(|e| e.to_string())? {
            core.register_tool(spec).map_err(|e| e.to_string())?;
        }
        Ok(Self(core))
    }

    pub fn step(&mut self, input: &str) -> Result<String, String> {
        let event: Input = serde_json::from_str(input).map_err(|e| e.to_string())?;
        let actions = self.0.step(event).map_err(|e| e.to_string())?;
        serde_json::to_string(&actions).map_err(|e| e.to_string())
    }

    /// The browser's single conversation uses session 1. Arithmetic takes the
    /// same validated, zero-model-token path as a direct native calculator turn.
    pub fn calculate(&mut self, expression: &str, at: u64) -> Result<String, String> {
        let arguments = serde_json::json!({ "expression": expression }).to_string();
        let call = ProposedToolCall {
            name: "calculate",
            arguments: &arguments,
        };
        let actions = self
            .0
            .start_tool_turn(SessionId(1), expression, call, Timestamp(at))
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&actions.to_vec()).map_err(|e| e.to_string())
    }
}
