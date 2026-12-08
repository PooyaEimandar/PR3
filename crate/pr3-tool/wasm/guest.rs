//! Packaged calculator. Build with script/build-wasm-tool.py using the pinned rustc.
#[path = "../src/calculator.rs"]
mod calculator;

use std::cell::RefCell;

const CAPACITY: usize = 512;
thread_local! {
    static BUFFER: RefCell<[u8; CAPACITY]> = const { RefCell::new([0; CAPACITY]) };
}

#[unsafe(no_mangle)]
pub extern "C" fn pr3_buffer_v1() -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| buffer.as_mut_ptr())
}

// A fresh single-threaded instance owns this buffer. The host fills the input
// before entering, and reads the result after we return. There are no callbacks.
#[unsafe(no_mangle)]
pub extern "C" fn pr3_run_v1(len: u32) -> i32 {
    BUFFER.with_borrow_mut(|buffer| calculate(buffer, len as usize))
}

fn calculate(buffer: &mut [u8; CAPACITY], len: usize) -> i32 {
    let result = if len > calculator::MAX_LEN {
        Err(format!(
            "expression is longer than {} characters",
            calculator::MAX_LEN
        ))
    } else {
        core::str::from_utf8(&buffer[..len])
            .map_err(|_| "invalid UTF-8".to_owned())
            .and_then(|text| {
                calculator::evaluate(text)
                    .map(calculator::format_number)
                    .map_err(|e| e.to_string())
            })
    };
    let (text, success) = match &result {
        Ok(text) => (text.as_str(), true),
        Err(text) => (text.as_str(), false),
    };
    let (text, success) = if text.len() > CAPACITY {
        ("tool output is too large", false)
    } else {
        (text, success)
    };
    buffer[..text.len()].copy_from_slice(text.as_bytes());
    let written = text.len() as i32;
    if success { written } else { -written }
}
