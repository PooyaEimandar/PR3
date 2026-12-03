use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::PathBuf,
    sync::mpsc,
};
use tauri::WebviewWindow;
type Selection = Result<Option<(String, String)>, String>;
unsafe extern "C" {
    fn pr3_pick_folder(
        vc: *mut c_void,
        ctx: *mut c_void,
        callback: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char),
    );
    fn pr3_folder_access(token: *const c_char, path: *mut *const c_char) -> *mut c_void;
    fn pr3_folder_close(access: *mut c_void);
}
extern "C" fn picked(
    ctx: *mut c_void,
    token: *const c_char,
    label: *const c_char,
    error: *const c_char,
) {
    // SAFETY: Objective-C completes each picker exactly once and owns its strings during this call.
    unsafe {
        let sender = Box::from_raw(ctx.cast::<mpsc::SyncSender<Selection>>());
        let copy = |p| CStr::from_ptr(p).to_string_lossy().into_owned();
        let value = if !error.is_null() {
            Err(copy(error))
        } else if token.is_null() || label.is_null() {
            Ok(None)
        } else {
            Ok(Some((copy(token), copy(label))))
        };
        let _ = sender.send(value);
    }
}
pub(super) async fn pick(window: &WebviewWindow) -> Selection {
    let (tx, rx) = mpsc::sync_channel(1);
    window
        .with_webview(move |webview| {
            // SAFETY: the view controller is live on the main thread. Its picker owns the callback context.
            unsafe {
                pr3_pick_folder(
                    webview.view_controller().cast(),
                    Box::into_raw(Box::new(tx)).cast(),
                    picked,
                )
            }
        })
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|e| e.to_string())?)
        .await
        .map_err(|e| e.to_string())?
}
pub(super) struct Access {
    handle: *mut c_void,
    pub path: PathBuf,
}
impl Access {
    pub(super) fn begin(token: &str) -> Result<Self, String> {
        let token = CString::new(token).map_err(|e| e.to_string())?;
        let mut path = std::ptr::null();
        // SAFETY: native code retains the scoped URL until Drop and supplies a heap-allocated path.
        unsafe {
            let handle = pr3_folder_access(token.as_ptr(), &mut path);
            if handle.is_null() {
                return Err("Folder permission expired. Select the folder again.".into());
            }
            use std::os::unix::ffi::OsStrExt;
            let result =
                PathBuf::from(std::ffi::OsStr::from_bytes(CStr::from_ptr(path).to_bytes()));
            libc::free(path.cast_mut().cast());
            let path = result;
            Ok(Self { handle, path })
        }
    }
}
impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: this is the single owning reference returned by pr3_folder_access.
        unsafe { pr3_folder_close(self.handle) }
    }
}
