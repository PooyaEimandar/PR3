extern crate alloc;

#[allow(dead_code)]
#[path = "../../crate/pr3-memory/src/retrieval.rs"]
mod retrieval;

static mut INPUT: [u8; 4096] = [0; 4096];

#[unsafe(no_mangle)]
pub extern "C" fn buffer() -> *mut u8 {
    (&raw mut INPUT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn score(len: u32) -> i32 {
    if len > 4096 {
        return -1;
    }
    // A call borrows only the initialized prefix provided by its own instance.
    let input = unsafe { core::slice::from_raw_parts(buffer(), len as usize) };
    let Ok(text) = core::str::from_utf8(input) else {
        return -1;
    };
    retrieval::score(text, &retrieval::terms("amber cedar violet")) as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn digest(len: u32, scans: u32) -> u32 {
    if len > 4096 {
        return 0;
    }
    // The host populates this fixed input buffer before the call.
    let bytes = unsafe { core::slice::from_raw_parts(buffer(), len as usize) };
    let mut hash = 2166136261u32;
    for _ in 0..scans {
        for &byte in bytes {
            hash = (hash ^ u32::from(byte)).wrapping_mul(16777619);
        }
    }
    hash
}
