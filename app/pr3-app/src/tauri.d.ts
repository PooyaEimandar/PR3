// The Tauri API that `app.withGlobalTauri` (tauri.conf.json) puts on the window, typed
// by the @tauri-apps/api release that matches the tauri crate.
import type * as app from "@tauri-apps/api/app";
import type * as core from "@tauri-apps/api/core";
import type * as event from "@tauri-apps/api/event";

declare global {
  interface Window {
    readonly PR3SystemBars?: { postMessage(palette: string): void };
    readonly __TAURI__: {
      readonly app: typeof app;
      readonly core: typeof core;
      readonly event: typeof event;
    };
  }
}
