//! Numeric previews for the revised copy. Only local cell references are
//! resolved. Never evaluate arbitrary Excel code or read old formula results.
use super::super::{MAX_CELLS, review::address};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

type Coord = (usize, u32);

#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Number(Option<Decimal>),
    Formula(&'a str),
}

pub(super) struct Preview<'a> {
    cells: &'a BTreeMap<Coord, Input<'a>>,
    results: BTreeMap<Coord, Option<Decimal>>,
    remaining: usize,
}

impl<'a> Preview<'a> {
    pub(super) fn new(cells: &'a BTreeMap<Coord, Input<'a>>) -> Self {
        Self {
            cells,
            results: BTreeMap::new(),
            remaining: 4 * MAX_CELLS,
        }
    }

    pub(super) fn value(&mut self, at: Coord) -> Option<Decimal> {
        self.cell(at, 0)
    }

    fn cell(&mut self, at: Coord, depth: usize) -> Option<Decimal> {
        if depth >= 48 {
            return None;
        }
        self.remaining = self.remaining.checked_sub(1)?;
        let raw = match *self.cells.get(&at)? {
            Input::Number(n) => return n,
            Input::Formula(raw) => raw,
        };
        if let Some(result) = self.results.get(&at) {
            return *result;
        }
        // Mark in progress before following a dependency. Cycles and all
        // dependants of an unknown value must stay blank for Excel.
        self.results.insert(at, None);
        let result = self.formula(raw.trim(), depth + 1);
        self.results.insert(at, result);
        result
    }

    fn formula(&mut self, raw: &str, depth: usize) -> Option<Decimal> {
        if let Some(at) = raw.find(['+', '-', '*', '/']) {
            let left = self.cell(reference(&raw[..at])?, depth)?;
            let right = self.cell(reference(&raw[at + 1..])?, depth)?;
            return match raw.as_bytes()[at] {
                b'+' => left.checked_add(right),
                b'-' => left.checked_sub(right),
                b'*' => left.checked_mul(right),
                b'/' => left.checked_div(right),
                _ => None,
            };
        }
        let (name, range) = raw.strip_suffix(')')?.split_once('(')?;
        if !matches!(name, "SUM" | "AVERAGE" | "MIN" | "MAX") {
            return None;
        }
        let (from, to) = range.split_once(':')?;
        let (left, top) = reference(from)?;
        let (right, bottom) = reference(to)?;
        if left > right || top > bottom {
            return None;
        }
        let mut value = Decimal::ZERO;
        let mut count = 0u32;
        for col in left..=right {
            // Skip absent cells even in very sparse million-row ranges.
            let cells = self.cells;
            for (&coord, _) in cells.range((col, top)..=(col, bottom)) {
                let number = self.cell(coord, depth)?;
                value = match name {
                    "MIN" | "MAX" if count == 0 => number,
                    "MIN" => value.min(number),
                    "MAX" => value.max(number),
                    _ => value.checked_add(number)?,
                };
                count += 1;
            }
        }
        if name == "AVERAGE" {
            value.checked_div(count.into())
        } else {
            Some(value)
        }
    }
}

// Absolute anchors do not change the result of an existing calculation.
// Formula generation deliberately uses a stricter parser in repair.rs.
fn reference(raw: &str) -> Option<Coord> {
    let raw = raw.trim();
    let raw = raw.strip_prefix('$').unwrap_or(raw);
    let Some((col, row)) = raw.split_once('$') else {
        return address(raw);
    };
    if !(1..=2).contains(&col.len())
        || !col.bytes().all(|b| b.is_ascii_alphabetic())
        || row.len() > 7
        || !row.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    address(&format!("{col}{row}"))
}
