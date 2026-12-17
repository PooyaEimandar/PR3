//! User-directed, offline photo conversion. No chat, storage or network dependencies.
//! On small hosts use scan_digits or pass the local OCR's word boxes to layout.
#![cfg_attr(not(feature = "ocr"), no_std)]
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))]

extern crate alloc;

use alloc::{string::String, vec, vec::Vec};
use serde::{Deserialize, Serialize};

mod digits;
#[cfg(feature = "ocr")]
mod recognition;
mod workbook;
pub use digits::scan_digits;
#[cfg(feature = "ocr")]
pub use recognition::Scanner;
pub use workbook::{report_workbook, workbook};

pub const MAX_PHOTOS: usize = 12;
pub const MAX_ROWS: usize = 2000;
pub const MAX_COLUMNS: usize = 32;
pub const MAX_CELLS: usize = 16000;
pub const MAX_EDGE: u32 = 1600;
pub const MAX_PIXELS: usize = 2_000_000;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Cell {
    pub text: String,
    /// Pixel coordinates in the upright, scaled grayscale image.
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub type Grid = Vec<Vec<Cell>>;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// One-based position in the user's selection. No filesystem paths are exported.
    pub photo: u16,
    pub cells: Vec<String>,
}

pub fn rows(photo: u16, grid: Grid) -> impl Iterator<Item = Row> {
    grid.into_iter().map(move |line| Row {
        photo,
        cells: line.into_iter().map(|c| c.text).collect(),
    })
}

fn check_image(gray: &[u8], w: u32, h: u32) -> Result<(), &'static str> {
    if !(8..=MAX_EDGE).contains(&w)
        || !(8..=MAX_EDGE).contains(&h)
        || gray.len() > MAX_PIXELS
        || gray.len() != (w * h) as usize
    {
        return Err("Use an upright grayscale image up to 1600 pixels per side and 2 megapixels.");
    }
    Ok(())
}

/// Group words by baseline, then horizontal gaps. Use the densest line to keep
/// missing cells in place. Never sort by value or round-trip a number through f64.
pub fn layout(mut words: Vec<Cell>) -> Result<Grid, &'static str> {
    if words.len() > 4096
        || words.iter().any(|w| {
            w.text.len() > 1024
                || w.width == 0
                || w.height == 0
                || w.x.saturating_add(w.width) > MAX_EDGE
                || w.y.saturating_add(w.height) > MAX_EDGE
        })
    {
        return Err("Too much text or invalid coordinates. Crop to a smaller table.");
    }
    words.retain(|word| !word.text.trim().is_empty());
    if words.is_empty() {
        return Err("No text found. Try a clear upright photo with larger text.");
    }
    words.sort_unstable_by_key(|w| w.y + w.height / 2);
    let mut lines: Grid = Vec::new();
    for word in words {
        if let Some(line) = lines.last_mut()
            && let Some(first) = line.first()
            && (first.y + first.height / 2).abs_diff(word.y + word.height / 2) * 2
                <= first.height.max(word.height)
        {
            line.push(word);
        } else {
            lines.push(vec![word]);
        }
    }
    if lines.len() > MAX_ROWS {
        return Err("Too many rows. Crop to a smaller table.");
    }
    for line in &mut lines {
        line.sort_unstable_by_key(|w| w.x);
        let mut cells: Vec<Cell> = Vec::new();
        for word in core::mem::take(line) {
            if let Some(prev) = cells.last_mut()
                && word.x.saturating_sub(prev.x + prev.width) * 5 < prev.height.min(word.height) * 3
                && !(prev.text.ends_with(|c: char| c.is_ascii_digit())
                    && word.text.starts_with(|c: char| c.is_ascii_digit()))
            {
                prev.text.push(' ');
                prev.text.push_str(&word.text);
                prev.width = (word.x + word.width).max(prev.x + prev.width) - prev.x;
                let bottom = (prev.y + prev.height).max(word.y + word.height);
                prev.y = prev.y.min(word.y);
                prev.height = bottom - prev.y;
            } else {
                cells.push(word);
            }
        }
        *line = cells;
    }
    let Some(reference) = lines.iter().max_by_key(|line| line.len()) else {
        return Err("No table found.");
    };
    let anchors: Vec<u32> = reference.iter().map(|c| c.x + c.width / 2).collect();
    let cols = anchors.len();
    if cols > MAX_COLUMNS || cols * lines.len() > MAX_CELLS {
        return Err("Too many columns or cells. Crop to a smaller table.");
    }
    for line in &mut lines {
        if line.len() == cols {
            continue;
        }
        let mut aligned = vec![Cell::default(); cols];
        let mut next = 0;
        let count = line.len();
        for (i, word) in line.drain(..).enumerate() {
            // Reserve one slot for each remaining word, even on uneven rows.
            let last = cols - count + i;
            let at = (next..=last)
                .min_by_key(|&j| anchors[j].abs_diff(word.x + word.width / 2))
                .unwrap_or(next);
            aligned[at] = word;
            next = at + 1;
        }
        *line = aligned;
    }
    Ok(lines)
}
