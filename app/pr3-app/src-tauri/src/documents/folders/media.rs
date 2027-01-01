use std::ffi::{CStr, CString, c_char, c_void};
use std::io::Write;

unsafe extern "C" {
    fn pr3_sentence(bytes: *const u8, size: usize, vector: *mut f32, capacity: usize) -> usize;
    fn pr3_image_description(bytes: *const u8, size: usize, preview: bool) -> *mut c_char;
    fn pr3_video_description(
        path: *const c_char,
        context: *mut c_void,
        active: extern "C" fn(*mut c_void) -> bool,
        preview: bool,
    ) -> *mut c_char;
    fn pr3_free_description(value: *mut c_char);
}

pub(super) fn embedding(text: &str) -> Vec<f32> {
    let mut vector = vec![0.0; 1024];
    // SAFETY: both slices remain valid during the call. The native method checks capacity.
    let n = unsafe { pr3_sentence(text.as_ptr(), text.len(), vector.as_mut_ptr(), vector.len()) };
    vector.truncate(n);
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Vec::new();
    }
    for v in &mut vector {
        *v /= norm;
    }
    vector
}

pub(super) fn supported(ext: &str) -> bool {
    matches!(
        ext,
        "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "heic"
            | "heif"
            | "tif"
            | "tiff"
            | "bmp"
            | "gif"
            | "mp4"
            | "m4v"
            | "mov"
    )
}

extern "C" fn active(context: *mut c_void) -> bool {
    // SAFETY: synchronous callback, only while the borrowed closure is alive.
    let current = unsafe { &*context.cast::<&dyn Fn() -> bool>() };
    current()
}

pub(super) fn describe(
    ext: &str,
    bytes: &[u8],
    preview: bool,
    mut current: &dyn Fn() -> bool,
) -> Result<String, String> {
    let raw = if matches!(ext, "mp4" | "m4v" | "mov") {
        // Give AVFoundation only the authorized bytes, never a path supplied by a file.
        if !matches!(bytes.get(4..8), Some(b"ftyp" | b"moov" | b"mdat" | b"wide")) {
            return Err("Unsupported video".into());
        }
        let mut file = tempfile::Builder::new()
            .suffix(&format!(".{ext}"))
            .tempfile()
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        let path =
            CString::new(file.path().as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: path, private temporary file and callback context outlive synchronous decoding.
        unsafe { pr3_video_description(path.as_ptr(), (&raw mut current).cast(), active, preview) }
    } else {
        // SAFETY: the decoder finishes before the input is dropped.
        unsafe { pr3_image_description(bytes.as_ptr(), bytes.len(), preview) }
    };
    if raw.is_null() {
        return Err("Could not read media".into());
    }
    // SAFETY: the producer returns an owned NUL-terminated copy on success.
    let text = unsafe {
        let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
        pr3_free_description(raw);
        text
    };
    if text.is_empty() {
        return Err("No searchable text in this file".into());
    }
    Ok(text)
}
