use super::{Entry, Tree};
use serde::Deserialize;
use serde_json::json;
use std::os::fd::FromRawFd;
use tauri::{
    AppHandle, Manager, Wry,
    plugin::{Builder, PluginHandle, TauriPlugin},
};

struct Handle(PluginHandle<Wry>);
pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("pr3-documents")
        .setup(|app, api| {
            app.manage(Handle(api.register_android_plugin(
                "ai.pooya.pr3",
                "DocumentFoldersPlugin",
            )?));
            Ok(())
        })
        .build()
}
#[derive(Deserialize)]
struct Pick {
    grant: Option<String>,
    label: Option<String>,
}
pub(super) async fn pick(app: &AppHandle) -> Result<Option<(String, String)>, String> {
    let value: Pick = app
        .state::<Handle>()
        .0
        .run_mobile_plugin_async("pick", ())
        .await
        .map_err(|e| e.to_string())?;
    Ok(value.grant.zip(value.label))
}
pub(super) async fn release(app: &AppHandle, grant: &str) -> Result<(), String> {
    app.state::<Handle>()
        .0
        .run_mobile_plugin_async::<serde_json::Value>("release", json!({"grant":grant}))
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
struct Android {
    app: AppHandle,
    grant: String,
}
pub(super) fn tree(app: &AppHandle, grant: &str) -> Result<Box<dyn Tree>, String> {
    Ok(Box::new(Android {
        app: app.clone(),
        grant: grant.into(),
    }))
}
#[derive(Deserialize)]
struct Child {
    key: String,
    name: String,
    directory: bool,
    size: Option<u64>,
    modified: Option<u64>,
}
#[derive(Deserialize)]
struct Listing {
    entries: Vec<Child>,
}
#[derive(Deserialize)]
struct Descriptor {
    fd: i32,
}
#[derive(Deserialize)]
pub(super) struct Frame {
    pub count: u8,
    pub ms: u64,
    pub jpeg: Option<String>,
}

impl Tree for Android {
    fn frame(&self, key: &str, sample: u8) -> Result<Frame, String> {
        self.app
            .state::<Handle>()
            .0
            .run_mobile_plugin(
                "frame",
                json!({"grant": self.grant, "key": key, "sample": sample}),
            )
            .map_err(|e| e.to_string())
    }

    fn children(&self, parent: Option<&str>) -> Result<Vec<Entry>, String> {
        let list: Listing = self
            .app
            .state::<Handle>()
            .0
            .run_mobile_plugin("children", json!({"grant":self.grant,"key":parent}))
            .map_err(|e| e.to_string())?;
        Ok(list
            .entries
            .into_iter()
            .map(|c| Entry {
                stamp: c
                    .modified
                    .filter(|t| *t > 0)
                    .zip(c.size)
                    .map(|(t, s)| format!("{s}:{t}")),
                size: c.size,
                name: c.name,
                key: c.key,
                directory: c.directory,
            })
            .collect())
    }
    fn open(&self, key: &str) -> Result<std::fs::File, String> {
        let result: Descriptor = self
            .app
            .state::<Handle>()
            .0
            .run_mobile_plugin("open", json!({"grant":self.grant,"key":key}))
            .map_err(|e| e.to_string())?;
        if result.fd < 0 {
            return Err("Folder provider could not open the file".into());
        }
        // SAFETY: the plugin transfers ownership with ParcelFileDescriptor.detachFd
        // in this process; File closes it after reading.
        Ok(unsafe { std::fs::File::from_raw_fd(result.fd) })
    }
}
