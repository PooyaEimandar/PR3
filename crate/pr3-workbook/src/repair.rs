//! Detect missing calculations without copying arbitrary expressions from the
//! workbook. Only local references and a small set of operators can be emitted.
use super::{Edit, Row, Sheet, analysis::number, letter, review::address};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};
use rust_decimal::Decimal;

type Binary = (usize, char, usize);

/// Two references in the same row. Never transpose absolute or external refs.
pub(super) fn binary(f: &str) -> Option<(u32, Binary)> {
    let at = f.find(['+', '-', '*'])?;
    let op = f[at..].chars().next()?;
    let (left, row) = address(&f[..at])?;
    let (right, other) = address(&f[at + 1..])?;
    (row == other && left != right).then_some((row, (left, op, right)))
}

pub(super) fn vertical_sum(f: &str) -> Option<(usize, u32, u32)> {
    let (start, end) = f.strip_prefix("SUM(")?.strip_suffix(')')?.split_once(':')?;
    let (col, first) = address(start)?;
    let (right, last) = address(end)?;
    (col == right && first <= last).then_some((col, first, last))
}

fn expression((left, op, right): Binary, row: u32) -> String {
    format!("={}{row}{op}{}{row}", letter(left), letter(right))
}

#[derive(Default)]
pub(super) struct Review {
    pub totals: BTreeSet<u32>,
    pub first: Option<u32>,
    pub edits: Vec<Edit>,
    pub checks: Vec<Vec<String>>,
}

impl Review {
    fn propose(&mut self, s: &Sheet, row: u32, col: usize, value: String) {
        // Bound even a hostile workbook full of missing formulas.
        if self.edits.len() <= 32 {
            self.edits.push(Edit {
                sheet: s.name.clone(),
                cell: format!("{}{row}", letter(col)),
                before: String::new(),
                value,
                formula: true,
            });
        }
    }
}

struct Block<'a> {
    rows: &'a [Row],
    total: &'a Row,
    numeric: Vec<usize>,
}

fn blocks(s: &Sheet) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    let mut start = 0;
    for (i, row) in s.rows.iter().enumerate() {
        let Some(key) = row.cells.iter().find(|v| !v.trim().is_empty()) else {
            continue;
        };
        if !matches!(
            key.trim().to_ascii_lowercase().as_str(),
            "total" | "subtotal" | "grand total"
        ) {
            continue;
        }
        // Require at least two agreeing SUM ranges to locate the data, even
        // when a sheet has introductory notes, repeated headers and spacers.
        let mut ranges = (0..s.headers.len()).filter_map(|col| {
            let (c, first, last) = vertical_sum(s.formula(row.number, col)?)?;
            (col == c && last + 1 == row.number).then_some(first)
        });
        let bounds = ranges.next().zip(ranges.next());
        let entries = &s.rows[start..i];
        start = i + 1;
        let Some((first, other)) = bounds else {
            continue;
        };
        if first != other || ranges.any(|n| n != first) {
            continue;
        }
        let Ok(top) = entries.binary_search_by_key(&first, |r| r.number) else {
            continue;
        };
        let rows = &entries[top..];
        let numeric = (0..s.headers.len())
            .filter(|&col| rows.iter().any(|r| number(r.get(col)).is_some()))
            .collect();
        blocks.push(Block {
            rows,
            total: row,
            numeric,
        });
    }
    blocks
}

// Keep summary-only fields available (e.g. closing balances). Exclude a
// subtotal from a measure only if that column also has line-item amounts.
#[cfg(feature = "xlsx")]
pub(super) fn subtotals(s: &Sheet) -> BTreeMap<u32, Vec<usize>> {
    blocks(s)
        .into_iter()
        .map(|block| {
            let n = block.total.number;
            let repeated = block
                .numeric
                .into_iter()
                .filter(|&col| {
                    if let Some(f) = s.formula(n, col)
                        && vertical_sum(f) == Some((col, block.rows[0].number, n - 1))
                    {
                        return true;
                    }
                    number(block.total.get(col))
                        .is_some_and(|value| sum(s, block.rows, col) == Some(value))
                })
                .collect();
            (n, repeated)
        })
        .collect()
}

fn operand(s: &Sheet, row: &Row, col: usize) -> Option<Decimal> {
    if s.numeric_text.binary_search(&(row.number, col)).is_ok() {
        return None;
    }
    number(row.get(col))
}

fn sum(s: &Sheet, rows: &[Row], col: usize) -> Option<Decimal> {
    rows.iter()
        .filter(|r| !r.get(col).is_empty())
        .try_fold(Decimal::ZERO, |v, r| v.checked_add(operand(s, r, col)?))
}

/// A blank between identical row formulas is a candidate only when its two
/// operands exist. Never extrapolate through a gap or a labelled subtotal.
fn row_gaps(s: &Sheet, review: &mut Review, include: &impl Fn(usize, u32) -> bool) {
    for rows in s.rows.windows(3) {
        let [prev, row, next] = rows else { continue };
        if prev.number + 1 != row.number
            || row.number + 1 != next.number
            || review.totals.contains(&row.number)
        {
            continue;
        }
        for col in 0..s.headers.len() {
            if !include(col, row.number) || !row.get(col).is_empty() || !s.blank(row, col) {
                continue;
            }
            let pattern = |r: &Row| {
                binary(s.formula(r.number, col)?)
                    .filter(|(n, _)| *n == r.number)
                    .map(|(_, p)| p)
            };
            if let Some(p @ (a, _, b)) = pattern(prev)
                && a != col
                && b != col
                && pattern(next) == Some(p)
                && operand(s, row, a).is_some()
                && operand(s, row, b).is_some()
            {
                review.propose(s, row.number, col, expression(p, row.number));
            }
        }
    }
}

// Scope the bounded preview before collecting edits. A large sheet may have
// more than 32 repairs overall but only a few for the requested column.
pub(super) fn check(s: &Sheet, include: impl Fn(usize, u32) -> bool) -> Review {
    let mut review = Review::default();
    if s.details.is_empty() {
        return review;
    }
    let groups = blocks(s);
    if groups.len() < 2 {
        review.totals.extend(s.subtotals.keys().copied());
        row_gaps(s, &mut review, &include);
        return review;
    }
    review.first = Some(groups[0].rows[0].number);
    // Learn only from blocks with the same populated numeric fields. Conflicting
    // examples disqualify a pattern. A typed total needs two independent matches.
    let mut templates = BTreeMap::new();
    let mut sums = vec![(0, false); s.headers.len()];
    for block in &groups {
        let n = block.total.number;
        review.totals.insert(n);
        for (col, support) in sums.iter_mut().enumerate() {
            let f = s.formula(n, col);
            if block.numeric.contains(&col) {
                if let Some(f) = f {
                    if vertical_sum(f) == Some((col, block.rows[0].number, n - 1)) {
                        support.0 += 2;
                    } else {
                        support.1 = true;
                    }
                } else if !block.total.get(col).is_empty() {
                    if let Some(v) = number(block.total.get(col))
                        && !v.is_zero()
                        && sum(s, block.rows, col) == Some(v)
                    {
                        support.0 += 1;
                    } else {
                        support.1 = true;
                    }
                }
            } else if let Some(f) = f {
                let pattern = binary(f)
                    .filter(|(r, (a, _, b))| *r == n && *a < col && *b < col)
                    .map(|(_, p)| p);
                templates
                    .entry((&block.numeric, col))
                    .and_modify(|p| {
                        if *p != pattern {
                            *p = None
                        }
                    })
                    .or_insert(pattern);
            }
        }
    }
    let mut items = BTreeMap::new();
    for d in &s.details {
        if !review.totals.contains(&d.row)
            && let Some((r, (a, op, b))) = d.formula.as_deref().and_then(binary)
            && r == d.row
        {
            *items.entry((d.col, a, op, b)).or_insert(0) += 1;
            if op != '-' {
                *items.entry((d.col, b, op, a)).or_insert(0) += 1;
            }
        }
    }
    for block in &groups {
        let row = block.total;
        let first = block.rows[0].number;
        let n = row.number;
        let mut available = BTreeSet::new();
        for (col, &support) in sums.iter().enumerate() {
            if operand(s, row, col).is_some() {
                available.insert(col);
            }
            if !row.get(col).is_empty() || !s.blank(row, col) {
                continue;
            }
            if block.numeric.contains(&col) {
                if support.0 >= 2
                    && !support.1
                    && sum(s, block.rows, col).is_some()
                    && block
                        .rows
                        .iter()
                        .all(|r| !r.get(col).is_empty() || s.blank(r, col))
                {
                    let key = letter(col);
                    if include(col, n) {
                        review.propose(s, n, col, format!("=SUM({key}{first}:{key}{})", n - 1));
                    }
                    available.insert(col);
                }
            } else if let Some(&Some(p @ (a, _, b))) = templates.get(&(&block.numeric, col))
                && available.contains(&a)
                && available.contains(&b)
            {
                if include(col, n) {
                    review.propose(s, n, col, expression(p, n));
                }
                available.insert(col);
            }
        }
        for r in block.rows {
            for col in 0..s.headers.len() {
                if !include(col, r.number) {
                    continue;
                }
                if let Some(f) = s.formula(r.number, col) {
                    if let Some((source, _)) = binary(f)
                        && source < first
                        && review.checks.len() < 30
                    {
                        review.checks.push(vec![
                            format!("{}{}", letter(col), r.number),
                            "References an earlier section".into(),
                            format!("={f}"),
                        ]);
                    }
                    continue;
                }
                // A subtotal sometimes holds the only line item's calculation.
                // Require the identical operation in two other line items.
                if r.get(col).is_empty()
                    && s.blank(r, col)
                    && let Some((source, p @ (a, op, b))) = s.formula(n, col).and_then(binary)
                    && source == r.number
                    && a != col
                    && b != col
                    && operand(s, r, a).is_some()
                    && operand(s, r, b).is_some()
                    && items.get(&(col, a, op, b)).copied().unwrap_or(0) >= 2
                {
                    review.propose(s, r.number, col, expression(p, r.number));
                }
            }
        }
    }
    row_gaps(s, &mut review, &include);
    review.edits.sort_by(|a, b| a.cell.cmp(&b.cell));
    review.edits.dedup_by(|a, b| a.cell == b.cell);
    review
}
