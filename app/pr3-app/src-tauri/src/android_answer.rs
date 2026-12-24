//! Hold Android foreground priority for exactly the lifetime of an answer.
//! The native request owns the guard, even if its webview is paused or replaced.

use serde::Deserialize;
use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};

struct Answers(PluginHandle<Wry>);

pub fn plugin() -> TauriPlugin<Wry> {
    Builder::new("pr3-answer")
        .setup(|app, api| {
            let handle = api.register_android_plugin("ai.pooya.pr3", "AnswerPlugin")?;
            app.manage(Answers(handle));
            Ok(())
        })
        .build()
}

#[derive(Deserialize)]
struct Ticket {
    id: i64,
}

pub struct Active {
    app: AppHandle,
    ticket: Ticket,
}

pub async fn begin(app: &AppHandle) -> Option<Active> {
    let answers = app.try_state::<Answers>()?;
    let ticket = answers.0.run_mobile_plugin_async("begin", ()).await;
    match ticket {
        Ok(ticket) => Some(Active {
            app: app.clone(),
            ticket,
        }),
        Err(_) => {
            eprintln!("PR3: Android background protection unavailable for this turn");
            None
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let app = self.app.clone();
        let id = self.ticket.id;
        tauri::async_runtime::spawn(async move {
            if let Some(answers) = app.try_state::<Answers>() {
                let _ = answers
                    .0
                    .run_mobile_plugin_async::<serde_json::Value>(
                        "finish",
                        serde_json::json!({ "id": id }),
                    )
                    .await;
            }
        });
    }
}
