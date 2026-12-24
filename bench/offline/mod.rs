//! Development evaluations run inside the native test target. No network,
//! paired device, user settings, system keyring or persistent app database.
use crate::llama::LlamaBackend;
use std::path::PathBuf;

mod documents;
mod interruptions;
mod memory;
mod photos;
mod workbooks;

pub(super) fn models() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../model")
}

pub(super) fn model() -> LlamaBackend {
    LlamaBackend::load_seeded(&models().join("Qwen3.5-4B-Q4_K_M.gguf"), 7).unwrap()
}

pub(super) fn observe(name: &str, value: impl serde::Serialize) {
    println!(
        "PR3_OBSERVATION {}",
        serde_json::json!({"name":name,"value":value})
    );
}
