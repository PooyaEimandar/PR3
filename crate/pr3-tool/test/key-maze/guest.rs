//! Test guest for the PR3 UTF-8 tool ABI. Find a shortest walk that collects every
//! key before exiting. Revisiting a cell with a different key set is a new state.
use std::cell::RefCell;
use std::collections::VecDeque;

thread_local! {
    static BUFFER: RefCell<[u8; 512]> = const { RefCell::new([0; 512]) };
}

#[unsafe(no_mangle)]
pub extern "C" fn pr3_buffer_v1() -> *mut u8 {
    BUFFER.with_borrow_mut(|buffer| buffer.as_mut_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn pr3_run_v1(length: u32) -> i32 {
    BUFFER.with_borrow_mut(|buffer| {
        let result = match buffer.get(..length as usize) {
            Some(input) if input.len() <= 256 => solve(input),
            _ => Err("map too large"),
        };
        let (text, success) = match &result {
            Ok(route) => (route.as_slice(), true),
            Err(reason) => (reason.as_bytes(), false),
        };
        buffer[..text.len()].copy_from_slice(text);
        if success {
            text.len() as i32
        } else {
            -(text.len() as i32)
        }
    })
}

fn solve(input: &[u8]) -> Result<Vec<u8>, &'static str> {
    let rows: Vec<_> = input.split(|&c| c == b'\n').collect();
    let width = rows[0].len();
    if width == 0 || rows.iter().any(|row| row.len() != width) {
        return Err("expected a rectangular map");
    }
    let cells = rows.concat();
    let mut start = None;
    let mut exit = None;
    let mut all_keys = 0;
    for (pos, &cell) in cells.iter().enumerate() {
        match cell {
            b'@' if start.is_none() => start = Some(pos),
            b'!' if exit.is_none() => exit = Some(pos),
            b'a'..=b'f' => all_keys |= 1 << (cell - b'a'),
            b'A'..=b'F' | b'.' | b'#' => {}
            _ => return Err("invalid map cell"),
        }
    }
    let start = start.ok_or("missing start")?;
    let exit = exit.ok_or("missing exit")?;
    let area = cells.len();
    let mut parent = vec![None; area * (all_keys + 1)];
    parent[start] = Some((start, 0u8));
    let mut queue = VecDeque::from([start]);
    while let Some(state) = queue.pop_front() {
        let pos = state % area;
        let keys = state / area;
        if pos == exit && keys == all_keys {
            let mut route = Vec::new();
            let mut cursor = state;
            while cursor != start {
                if route.len() == 512 {
                    return Err("route exceeds output buffer");
                }
                let (prev, step) = parent[cursor].ok_or("missing predecessor")?;
                route.push(step);
                cursor = prev;
            }
            route.reverse();
            return Ok(route);
        }
        for (allowed, next, step) in [
            (pos >= width, pos.wrapping_sub(width), b'U'),
            (pos + width < area, pos + width, b'D'),
            (pos % width > 0, pos.wrapping_sub(1), b'L'),
            (pos % width + 1 < width, pos + 1, b'R'),
        ] {
            if !allowed {
                continue;
            }
            let tile = cells[next];
            if tile == b'#' || ((b'A'..=b'F').contains(&tile) && keys & (1 << (tile - b'A')) == 0) {
                continue;
            }
            let mut next_keys = keys;
            if (b'a'..=b'f').contains(&tile) {
                next_keys |= 1 << (tile - b'a');
            }
            let id = next_keys * area + next;
            if parent[id].is_none() {
                parent[id] = Some((state, step));
                queue.push_back(id);
            }
        }
    }
    Err("no route")
}
