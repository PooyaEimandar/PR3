//! Only an explicit selection can delegate previews to one specific paired peer.
use super::{Entry, Tree};
use pr3_protocol::EmbeddingInput as Input;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Manager};

#[derive(serde::Serialize)]
pub struct Status {
    installed: bool,
    enabled: bool,
    folder: Option<String>,
    peer: Option<crate::hybrid::PeerInfo>,
}

#[tauri::command]
pub fn folder_embeddings(app: AppHandle) -> Status {
    #[cfg(desktop)]
    if let Some(runtime) = app.try_state::<Arc<crate::vl::Runtime>>() {
        return Status {
            installed: runtime.installed(),
            enabled: runtime.enabled(),
            folder: Some(runtime.root.display().to_string()),
            peer: None,
        };
    }
    Status {
        installed: false,
        enabled: false,
        folder: None,
        peer: app
            .try_state::<crate::hybrid::Link>()
            .and_then(|l| l.node())
            .as_ref()
            .map(Into::into),
    }
}

pub(super) enum Provider {
    #[cfg(desktop)]
    Local(Arc<crate::vl::Runtime>),
    Paired(crate::hybrid::Link, Arc<pr3_hybrid::NodeClient>),
    #[cfg(test)]
    Test(fn(Input) -> Option<Vec<i16>>),
}

impl Provider {
    pub fn select(app: &AppHandle, peer: Option<String>) -> Result<Option<Self>, String> {
        if let Some(id) = peer {
            let link = app
                .try_state::<crate::hybrid::Link>()
                .ok_or("Pairing unavailable")?;
            let client = link
                .client()
                .filter(|c| c.node().id() == id)
                .ok_or("Pairing changed. Select the folder again.")?;
            return Ok(Some(Self::Paired(link.inner().clone(), client)));
        }
        #[cfg(desktop)]
        if let Some(runtime) = app.try_state::<Arc<crate::vl::Runtime>>()
            && runtime.enabled()
        {
            return Ok(Some(Self::Local(runtime.inner().clone())));
        }
        Ok(None)
    }

    fn encode(&self, input: Input, current: &dyn Fn() -> bool) -> Option<Vec<i16>> {
        if !current() {
            return None;
        }
        match self {
            #[cfg(desktop)]
            Self::Local(runtime) => {
                runtime.encode(serde_json::to_value(input).ok()?, &|| !current())
            }
            Self::Paired(link, client) => {
                // Pointer identity also invalidates a stale selection after re-pairing
                // to the very same key. Recheck after the handshake and while reading.
                let cancelled =
                    || !current() || !link.client().is_some_and(|c| Arc::ptr_eq(&c, client));
                client.embed(input, &cancelled).ok()
            }
            #[cfg(test)]
            Self::Test(f) => f(input),
        }
    }
}

pub(super) type Vector = Arc<[f32]>;

fn normalize(values: Vec<i16>) -> Option<Vector> {
    if values.len() != 2048 {
        return None;
    }
    let norm = values
        .iter()
        .map(|&v| f32::from(v).powi(2))
        .sum::<f32>()
        .sqrt();
    if norm == 0.0 {
        return None;
    }
    Some(values.into_iter().map(|v| f32::from(v) / norm).collect())
}

pub(super) fn media(name: &str) -> Option<(&str, bool)> {
    let (_, ext) = name.rsplit_once('.')?;
    match ext {
        "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "tiff" | "tif" | "bmp" | "gif" => {
            Some((ext, false))
        }
        "mp4" | "m4v" | "mov" => Some((ext, true)),
        _ => None,
    }
}

/// One failed connection stops further transmissions for this selection.
/// The standard local index remains usable even with no runtime.
#[derive(Default)]
pub(super) struct Encoder {
    provider: Option<Provider>,
    failed: AtomicBool,
    pub count: usize,
    pub visuals: std::collections::HashMap<i64, Vector>,
}

impl Encoder {
    pub fn new(provider: Option<Provider>) -> Self {
        Self {
            provider,
            ..Self::default()
        }
    }
    pub fn available(&self) -> bool {
        self.provider.is_some() && !self.failed.load(Ordering::Acquire)
    }
    pub fn fallback(&self) -> bool {
        self.provider.is_some() && (!self.available() || self.count == 0)
    }
    fn finish(&self, result: Option<Vec<i16>>, current: &dyn Fn() -> bool) -> Option<Vector> {
        if !current() {
            return None;
        }
        if let Some(v) = result {
            return normalize(v);
        }
        self.failed.store(true, Ordering::Release);
        None
    }
    pub fn query(&self, query: &str, current: &dyn Fn() -> bool) -> Option<Vector> {
        if !self.available() || self.count == 0 {
            return None;
        }
        self.finish(
            self.provider
                .as_ref()?
                .encode(Input::Query(query.into()), current),
            current,
        )
    }
    pub fn text(&mut self, text: &str, current: &dyn Fn() -> bool) -> Option<Vector> {
        if !self.available() || self.count >= 8192 || text.trim().is_empty() {
            return None;
        }
        let v = self.finish(
            self.provider
                .as_ref()?
                .encode(Input::Text(text.chars().take(3000).collect()), current),
            current,
        )?;
        self.count += 1;
        Some(v)
    }
    pub fn visual(
        &mut self,
        _tree: &dyn Tree,
        entry: &Entry,
        bytes: &[u8],
        current: &dyn Fn() -> bool,
    ) -> Option<Vector> {
        if !self.available()
            || self.count >= 8192
            || bytes.len() > super::extract::MAX_FILE
            || !current()
        {
            return None;
        }
        let name = entry.name.to_ascii_lowercase();
        let (_ext, video) = media(&name)?;
        let provider = self.provider.as_ref()?;
        let result = match provider {
            #[cfg(desktop)]
            Provider::Local(runtime) => {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let key = if video { "video" } else { "image" };
                runtime.encode(serde_json::json!({(key):STANDARD.encode(bytes)}), &|| {
                    !current()
                })
            }
            _ => {
                #[cfg(target_vendor = "apple")]
                let input = {
                    let encoded = super::media::describe(_ext, bytes, true, current).ok()?;
                    if video {
                        Input::Frames(encoded.lines().map(String::from).collect())
                    } else {
                        Input::Image(encoded)
                    }
                };
                #[cfg(not(target_vendor = "apple"))]
                let input = {
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    if video {
                        #[cfg(target_os = "android")]
                        {
                            let mut frames = Vec::new();
                            for i in 0..12 {
                                if !current() {
                                    return None;
                                }
                                let frame = _tree.frame(&entry.key, i).ok()?;
                                if let Some(encoded) = frame.jpeg {
                                    let jpeg = STANDARD.decode(encoded).ok()?;
                                    frames
                                        .push(STANDARD.encode(
                                            pr3_photos::Scanner::preview(&jpeg, 352).ok()?,
                                        ));
                                }
                                if i + 1 >= frame.count {
                                    break;
                                }
                            }
                            Input::Frames(frames)
                        }
                        #[cfg(not(target_os = "android"))]
                        return None;
                    } else {
                        Input::Image(
                            STANDARD.encode(pr3_photos::Scanner::preview(bytes, 896).ok()?),
                        )
                    }
                };
                if !input.valid() {
                    return None;
                }
                provider.encode(input, current)
            }
        };
        let v = self.finish(result, current)?;
        self.count += 1;
        Some(v)
    }
}
