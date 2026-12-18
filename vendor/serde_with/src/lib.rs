//! Tauri's two configuration parsers only use this attribute. Depend on its
//! upstream implementation directly to avoid pulling in unrelated date adapters.
pub use serde_with_macros::skip_serializing_none;
