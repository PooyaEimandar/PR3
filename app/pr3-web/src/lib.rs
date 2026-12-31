//! The browser supplies I/O and drives the same step interface as native hosts, as JSON.
#![forbid(unsafe_code)]

use pr3_core::{
    Action, Config, Core, Input, SessionId, Timestamp, ToolSpec, view::ProposedToolCall,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

#[path = "../../../crate/pr3-tool/src/research_scope/domains.rs"]
mod domains;

#[wasm_bindgen]
pub fn analyze_workbook(
    bytes: &[u8],
    question: &str,
    sheet: Option<String>,
    metric: Option<String>,
    history: &str,
) -> Result<String, String> {
    if history.len() > 65536 {
        return Err("Workbook conversation too large.".into());
    }
    let history: Vec<pr3_workbook::Exchange> =
        serde_json::from_str(history).map_err(|e| e.to_string())?;
    let book = pr3_workbook::read(bytes)?;
    let answer = pr3_workbook::ask(
        &book,
        question,
        sheet.as_deref(),
        metric.as_deref(),
        &history,
    )?;
    serde_json::to_string(&answer).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub fn workbook_reply_supported(text: &str, evidence: &str) -> bool {
    if text.len() > 16384 || evidence.len() > 32768 {
        return false;
    }
    serde_json::from_str::<Vec<String>>(evidence)
        .is_ok_and(|facts| pr3_workbook::supported(text, &facts))
}

#[wasm_bindgen]
pub fn revise_workbook(bytes: &[u8], edits: &str) -> Result<Vec<u8>, String> {
    if edits.len() > 256 * 1024 {
        return Err("Too many changes.".into());
    }
    let edits: Vec<pr3_workbook::Edit> = serde_json::from_str(edits).map_err(|e| e.to_string())?;
    pr3_workbook::revise(bytes, &edits).map_err(String::from)
}

#[wasm_bindgen]
pub fn analysis_workbook(rows: &str) -> Result<Vec<u8>, String> {
    if rows.len() > 4 * 1024 * 1024 {
        return Err("Report is too large.".into());
    }
    let rows: Vec<Vec<String>> = serde_json::from_str(rows).map_err(|e| e.to_string())?;
    pr3_photos::report_workbook(&rows).map_err(String::from)
}

/// Keep the same document-derived ranking on the native hosts and in Wasm.
#[wasm_bindgen]
pub struct PdfFields {
    fields: pr3_pdf::FieldQuery,
    terms: Vec<(String, bool)>,
}

#[wasm_bindgen]
impl PdfFields {
    #[wasm_bindgen(constructor)]
    pub fn new(query: &str) -> Self {
        Self {
            fields: pr3_pdf::FieldQuery::new(query),
            terms: pr3_memory::retrieval::document_terms(query),
        }
    }
    pub fn score(&self, line: &str) -> usize {
        self.fields.score(line)
    }
    pub fn relevance(&self, text: &str) -> usize {
        let words = text.split(|ch: char| !ch.is_alphanumeric());
        self.terms
            .iter()
            .filter(|(term, prefix)| {
                words.clone().any(|word| {
                    if *prefix {
                        word.starts_with(term)
                    } else {
                        word == term
                    }
                })
            })
            .count()
    }
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(
        typescript_type = "{ text(gray: Uint8Array, width: number, height: number): string }"
    )]
    pub type PageRecognizer;
    #[wasm_bindgen(method, catch)]
    fn text(this: &PageRecognizer, gray: &[u8], width: u32, height: u32)
    -> Result<String, JsValue>;
}

/// The worker returns page text directly to the tab. It never enters a tool trace.
#[wasm_bindgen]
pub struct PdfReader(pr3_pdf::Reader);

#[wasm_bindgen]
impl PdfReader {
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        pr3_pdf::Reader::new(bytes).map(Self)
    }
    pub fn page_count(&self) -> u32 {
        self.0.page_count()
    }
    pub fn next_scan(&self) -> Option<u32> {
        self.0.next_scan()
    }
    pub fn scan_next(&mut self, recognizer: &PageRecognizer) -> Result<(), String> {
        self.0.scan_next_with(|gray, width, height| {
            recognizer.text(gray, width, height).map_err(|error| {
                error
                    .as_string()
                    .unwrap_or_else(|| "Recognition failed".into())
            })
        })
    }
    pub fn finish(self) -> Result<String, String> {
        let document = self.0.finish()?;
        serde_json::to_string(&serde_json::json!({
            "pages": document.pages,
            "ocr_pages": document.ocr_pages,
            "notice": document.notice(),
        }))
        .map_err(|e| e.to_string())
    }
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
        self.json(&actions)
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
        self.json(&actions)
    }
}

impl BrowserCore {
    /// The actions as JSON. The page also shows how a turn went, so one that ends a turn
    /// is followed by the turn's trace, as an item of type `trace`.
    fn json(&self, actions: &[Action]) -> Result<String, String> {
        let mut items = Vec::with_capacity(actions.len() + 1);
        for action in actions {
            items.push(serde_json::to_value(action).map_err(|e| e.to_string())?);
            let ended = action.ends_turn_of();
            if let Some(trace) = ended.and_then(|session| self.0.finished_trace(session)) {
                let mut trace = serde_json::to_value(trace).map_err(|e| e.to_string())?;
                if let Value::Object(fields) = &mut trace {
                    fields.insert("type".into(), "trace".into());
                }
                items.push(trace);
            }
        }
        Ok(Value::Array(items).to_string())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_macros)]
mod tests {
    use super::*;

    /// What the page reads (`web/contracts.ts`): the reply, then the turn's trace.
    #[test]
    fn a_reply_is_followed_by_the_trace_of_its_turn() {
        let mut core = BrowserCore::new("[]").unwrap();
        let step = |core: &mut BrowserCore, input: Value| -> Value {
            serde_json::from_str(&core.step(&input.to_string()).unwrap()).unwrap()
        };
        let asked = step(
            &mut core,
            serde_json::json!({"type": "utterance", "session": 1, "content": "hello", "notes": [], "at": 1}),
        );
        assert_eq!(asked.as_array().unwrap().len(), 1);
        assert_eq!(asked[0]["type"], "infer");
        let info = serde_json::json!({"model": "m", "engine": "e", "prompt_tokens": 3, "completion_tokens": 4});
        let ended = step(
            &mut core,
            serde_json::json!({"type": "model_output", "request": asked[0]["id"], "content": "hi",
                "tool_calls": [], "info": info, "at": 2}),
        );
        assert_eq!(ended.as_array().unwrap().len(), 2);
        assert_eq!(
            ended[0],
            serde_json::json!({"type": "reply", "session": 1, "content": "hi"})
        );
        assert_eq!(ended[1]["type"], "trace");
        assert_eq!(ended[1]["total_tokens"], 7);
        assert_eq!(ended[1]["steps"].as_array().unwrap().len(), 2);
    }
}
