//! Compact fallback for embedded devices without a neural runtime. Input is a
//! tightly cropped, high-contrast grid of upright, separated printed digits.
//! It uses horizontal and vertical projections, then a 5x7 glyph comparison.
use crate::{Cell, Grid, check_image, layout};
use alloc::vec::Vec;

const FONT: [[u8; 7]; 10] = [
    [14, 17, 17, 17, 17, 17, 14],
    [4, 12, 4, 4, 4, 4, 14],
    [14, 17, 1, 2, 4, 8, 31],
    [30, 1, 1, 14, 1, 1, 30],
    [2, 6, 10, 18, 31, 2, 2],
    [31, 16, 16, 30, 1, 1, 30],
    [14, 16, 16, 30, 17, 17, 14],
    [31, 1, 2, 4, 8, 8, 8],
    [14, 17, 17, 14, 17, 17, 14],
    [14, 17, 17, 15, 1, 1, 14],
];

fn runs(n: usize, mut used: impl FnMut(usize) -> bool) -> impl Iterator<Item = (usize, usize)> {
    let mut i = 0;
    core::iter::from_fn(move || {
        while i < n && !used(i) {
            i += 1;
        }
        let start = i;
        while i < n && used(i) {
            i += 1;
        }
        (i > start).then_some((start, i))
    })
}

fn digit(ink: impl Fn(usize, usize) -> bool, width: usize, height: usize) -> char {
    if width * 2 < height {
        return '1';
    }
    let mut pattern = [0u8; 7];
    for (y, row) in pattern.iter_mut().enumerate() {
        for x in 0..5 {
            let mut hits = 0;
            for sy in 0..3 {
                for sx in 0..3 {
                    hits += usize::from(ink(
                        (6 * x + 2 * sx + 1) * width / 30,
                        (6 * y + 2 * sy + 1) * height / 42,
                    ));
                }
            }
            *row = (*row << 1) | u8::from(hits >= 3);
        }
    }
    let mut best = (u32::MAX, '?');
    let mut runner_up = u32::MAX;
    for (n, rows) in FONT.iter().enumerate() {
        let distance = rows
            .iter()
            .zip(pattern)
            .map(|(a, b)| (a ^ b).count_ones())
            .sum::<u32>();
        if distance < best.0 {
            runner_up = best.0;
            best = (distance, (b'0' + n as u8) as char);
        } else {
            runner_up = runner_up.min(distance);
        }
    }
    if best.0 > 10 || best.0 == runner_up {
        '?'
    } else {
        best.1
    }
}

/// Numeric-only recognition for no_std + alloc. A question mark means a glyph
/// was ambiguous. Review before export. Hosts can supply richer OCR via layout.
pub fn scan_digits(gray: &[u8], width: u32, height: u32) -> Result<Grid, &'static str> {
    check_image(gray, width, height)?;
    let (w, h) = (width as usize, height as usize);
    let (&min, &max) = gray
        .iter()
        .min()
        .zip(gray.iter().max())
        .ok_or("Empty photo")?;
    if max - min < 48 {
        return Err("Not enough contrast for digit recognition.");
    }
    let threshold = min + (max - min) / 2;
    let dark = gray.iter().filter(|&&v| v <= threshold).count() * 2 <= gray.len();
    let ink = |x: usize, y: usize| (gray[y * w + x] <= threshold) == dark;
    let mut words = Vec::new();
    for (top, bottom) in runs(h, |y| (0..w).any(|x| ink(x, y))) {
        let line_height = bottom - top;
        if line_height < 7 {
            continue;
        }
        let mut cell = Cell {
            y: top as u32,
            height: line_height as u32,
            ..Cell::default()
        };
        let mut right = 0;
        for (l, r) in runs(w, |x| (top..bottom).any(|y| ink(x, y))) {
            let present = |y: &usize| (l..r).any(|x| ink(x, *y));
            let Some(first) = (top..bottom).find(present) else {
                continue;
            };
            let Some(last) = (first..bottom).rfind(present) else {
                continue;
            };
            let hh = last - first + 1;
            if !cell.text.is_empty() && (l - right) * 2 >= line_height {
                words.push(cell);
                if words.len() >= 4096 {
                    return Err("Too many cells.");
                }
                cell = Cell {
                    y: top as u32,
                    height: line_height as u32,
                    ..Cell::default()
                };
            }
            if cell.text.is_empty() {
                cell.x = l as u32;
            }
            let ch = if hh * 3 <= line_height && (first - top) * 2 >= line_height {
                '.'
            } else if hh * 3 <= line_height && r - l > hh {
                '-'
            } else {
                digit(|x, y| ink(l + x, first + y), r - l, hh)
            };
            cell.text.push(ch);
            cell.width = r as u32 - cell.x;
            right = r;
        }
        if !cell.text.is_empty() {
            words.push(cell);
        }
    }
    layout(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_pixels_keep_zeros_decimal_sign_and_columns() {
        let mut image = alloc::vec![255;80*11];
        for (i, digit) in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].into_iter().enumerate() {
            for (y, row) in FONT[digit].iter().enumerate() {
                for x in 0..5 {
                    if row & (16 >> x) != 0 {
                        image[(y + 2) * 80
                            + 2
                            + i * 6
                            + x
                            + usize::from(i >= 4) * 5
                            + usize::from(i >= 2) * 2] = 0;
                    }
                }
            }
        }
        image[8 * 80 + 14] = 0;
        let grid = scan_digits(&image, 80, 11).unwrap();
        assert_eq!(grid[0][0].text, "01.23");
        assert_eq!(grid[0][1].text, "456789");
    }
}
