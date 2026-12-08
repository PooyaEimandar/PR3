//! Produce the initial conditions for a vortex field. The host owns the GPU.
use std::cell::RefCell;
use std::fmt::Write;

thread_local! {
    static BUFFER: RefCell<[u8; 512]> = const { RefCell::new([0; 512]) };
}

#[unsafe(no_mangle)]
pub extern "C" fn pr3_buffer_v1() -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| buffer.as_mut_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn pr3_run_v1(len: u32) -> i32 {
    BUFFER.with_borrow_mut(|buffer| {
        let seed = buffer
            .get(..len as usize)
            .and_then(|value| std::str::from_utf8(value).ok()?.parse::<u16>().ok());
        let Some(seed) = seed else {
            let error = b"seed must be an integer from 0 to 65535";
            buffer[..error.len()].copy_from_slice(error);
            return -(error.len() as i32);
        };
        let mut state = u32::from(seed);
        let mut jitter = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            ((state >> 16) % 251) as i32 - 125
        };
        let mut scene = format!(r#"{{"version":1,"count":2048,"seed":{seed},"centers":["#);
        for (index, (x, y)) in [(-480, 140), (0, -290), (480, 190)].into_iter().enumerate() {
            if index > 0 {
                scene.push(',');
            }
            write!(scene, "[{},{}]", x + jitter(), y + jitter()).expect("write to string");
        }
        scene.push_str("]}");
        buffer[..scene.len()].copy_from_slice(scene.as_bytes());
        scene.len() as i32
    })
}
