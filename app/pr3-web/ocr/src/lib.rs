//! Keep the recognition networks in the file worker. Only this module needs
//! vectorized inference. The PDF renderer must produce the same pixels everywhere.
#![forbid(unsafe_code)]

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Recognizer(pr3_photos::Scanner);

#[wasm_bindgen]
impl Recognizer {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<Self, String> {
        pr3_photos::Scanner::new().map(Self)
    }

    pub fn text(&self, gray: &[u8], width: u32, height: u32) -> Result<String, String> {
        self.0.text(gray, width, height)
    }

    pub fn photo(&self, gray: &[u8], width: u32, height: u32) -> Result<String, String> {
        let grid = self.0.scan(gray, width, height)?;
        serde_json::to_string(&grid).map_err(|e| e.to_string())
    }
}
