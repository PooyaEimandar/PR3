//! Recover the columns of a ruled PDF table from its painted borders.
//! Keep lopdf's decoded text. Unsupported drawing or text placement uses ordinary page extraction.
use super::MAX_DOCUMENT_BYTES;
use lopdf::{Document, Object, ObjectId, content::Content};

type Point = (i32, i32);
type Edge = (i32, i32, i32); // fixed coordinate, start, end

fn point(args: &[Object], shift: Point) -> Option<Point> {
    let [x, y] = args else { return None };
    let coord = |v: &Object| {
        let n = v.as_float().ok()? * 10.;
        (n.abs() < 10_000_000.).then(|| n.round() as i32)
    };
    Some((
        coord(x)?.checked_add(shift.0)?,
        coord(y)?.checked_add(shift.1)?,
    ))
}

// Bounds of the painted cell at this position. Coordinates use tenths of a point.
fn bounds(edges: &[Edge], at: i32, across: i32) -> Option<(i32, i32)> {
    let mut low = i32::MIN;
    let mut high = i32::MAX;
    for &(fixed, a, b) in edges {
        if (a..=b).contains(&across) {
            if fixed == at {
                return None;
            }
            if fixed < at {
                low = low.max(fixed);
            }
            if fixed > at {
                high = high.min(fixed);
            }
        }
    }
    (low != i32::MIN && high != i32::MAX).then_some((low, high))
}

pub(super) fn page(doc: &Document, id: ObjectId, plain: &str) -> Option<String> {
    // Look only at prospective date tables. Plain and previously aligned pages keep their layout.
    if !plain.lines().any(date_label) {
        return None;
    }
    let data = doc
        .get_page_content_with_limit(id, MAX_DOCUMENT_BYTES)
        .ok()?;
    let ops = Content::decode(&data).ok()?.operations;
    let (mut vertical, mut horizontal, mut runs) = (Vec::new(), Vec::new(), Vec::new());
    let mut stack = Vec::new();
    let mut shift = (0, 0);
    let (mut pen, mut text_at) = (None, None);
    let mut path = Vec::new();
    for op in ops {
        let args = op.operands.as_slice();
        match op.operator.as_str() {
            "q" => stack.push(shift),
            "Q" => shift = stack.pop()?,
            "cm" | "Tm" => {
                let [a, b, c, d, ..] = args else {
                    return None;
                };
                if [a, b, c, d]
                    .iter()
                    .zip([1., 0., 0., 1.])
                    .any(|(v, n)| v.as_float().ok() != Some(n))
                {
                    return None;
                }
                let p = point(&args[4..], shift)?;
                if op.operator == "cm" {
                    shift = p;
                } else {
                    text_at = Some(p);
                }
            }
            "Tj" | "TJ" => runs.push(text_at.take()?),
            "BT" | "ET" | "T*" | "Td" | "TD" => text_at = None,
            "'" | "\"" | "Do" | "W" | "W*" => return None,
            "m" => pen = Some(point(args, shift)?),
            "l" => {
                let end = point(args, shift)?;
                path.push((pen?, end));
                pen = Some(end);
            }
            "re" if args.len() == 4 => {
                let (x, y) = point(&args[..2], shift)?;
                let (u, v) = point(&args[2..], (x, y))?;
                path.extend([
                    ((x, y), (u, y)),
                    ((u, y), (u, v)),
                    ((u, v), (x, v)),
                    ((x, v), (x, y)),
                ]);
                pen = Some((x, y));
            }
            "S" => {
                for ((x, y), (u, v)) in path.drain(..) {
                    if x == u && y != v {
                        vertical.push((x, y.min(v), y.max(v)));
                    }
                    if y == v && x != u {
                        horizontal.push((y, x.min(u), x.max(u)));
                    }
                }
                pen = None;
            }
            "n" | "f" | "f*" | "B" | "B*" | "s" | "b" | "b*" | "h" | "c" | "v" | "y" => {
                path.clear();
                pen = None;
            }
            _ => {}
        }
        if runs.len() > 4096 || vertical.len() + horizontal.len() + path.len() > 512 {
            return None;
        }
    }
    let axes = |edges: &[Edge]| {
        let mut axis: Vec<_> = edges.iter().map(|e| e.0).collect();
        axis.sort_unstable();
        axis.dedup();
        axis
    };
    let xs = axes(&vertical);
    let mut ys = axes(&horizontal);
    ys.reverse();
    if !(4..=65).contains(&xs.len()) || !(4..=257).contains(&ys.len()) {
        return None;
    }
    let mut grid = vec![vec![String::new(); xs.len() - 1]; ys.len() - 1];
    let lines: Vec<_> = plain
        .lines()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .collect();
    if lines.len() != runs.len() {
        return None;
    }
    let mut indices = Vec::new();
    let mut merged_header = false;
    for (i, (x, y)) in runs.into_iter().enumerate() {
        if x < xs[0] || x > *xs.last()? || y > ys[0] || y < *ys.last()? {
            continue;
        }
        let (left, right) = bounds(&vertical, x, y)?;
        let (bottom, top) = bounds(&horizontal, y, x)?;
        let row = ys.iter().position(|v| *v == top)?;
        let start = xs.binary_search(&left).ok()?;
        let end = xs.binary_search(&right).ok()?;
        merged_header |= row == 0 && end > start + 1;
        if lines[i].1.len() > 800 {
            return None;
        }
        if (row >= 2 && (end != start + 1 || ys.get(row + 1) != Some(&bottom)))
            || (start > 0 && ys.get(row + 1) != Some(&bottom))
        {
            return None;
        }
        for cell in grid.get_mut(row)?.get_mut(start..end)? {
            if !cell.is_empty() {
                return None;
            }
            *cell = lines[i].1.to_owned();
        }
        indices.push(i);
    }
    let first = *indices.first()?;
    let last = *indices.last()?;
    if !merged_header || indices.len() != last - first + 1 {
        return None;
    }
    let table = merged_table(&grid)?;
    Some(
        [
            plain
                .lines()
                .take(lines[first].0)
                .collect::<Vec<_>>()
                .join("\n"),
            table,
            plain
                .lines()
                .skip(lines[last].0 + 1)
                .collect::<Vec<_>>()
                .join("\n"),
        ]
        .join("\n\n"),
    )
}

fn date_label(s: &str) -> bool {
    s.split_whitespace().any(|w| {
        ["date", "deadline", "due"]
            .iter()
            .any(|v| w.eq_ignore_ascii_case(v))
    })
}

/// Expand merged headings for the native Word reader and PDF table extractor.
pub fn merged_table(rows: &[Vec<String>]) -> Option<String> {
    let [groups, leaves, data @ ..] = rows else {
        return None;
    };
    let width = groups.len();
    if !(3..=64).contains(&width)
        || data.is_empty()
        || !groups[1..]
            .windows(2)
            .any(|p| !p[0].is_empty() && p[0] == p[1])
        || rows
            .iter()
            .any(|r| r.len() != width || r.iter().any(|s| s.contains(['|', '\n', '\r'])))
        || leaves[1..].iter().any(String::is_empty)
        || !leaves[1..].iter().any(|s| date_label(s))
        || groups[1..].iter().any(String::is_empty)
    {
        return None;
    }
    let mut out = String::new();
    let header: Vec<_> = groups
        .iter()
        .zip(leaves)
        .map(|(a, b)| match (a.is_empty(), b.is_empty()) {
            (_, true) => a.clone(),
            (true, _) => b.clone(),
            _ => format!("{a} / {b}"),
        })
        .collect();
    let divider = vec!["---".to_owned(); width];
    for row in [&header, &divider].into_iter().chain(data) {
        out.push('|');
        for cell in row {
            out.push_str(cell);
            out.push('|');
        }
        out.push('\n');
        if out.len() > MAX_DOCUMENT_BYTES {
            return None;
        }
    }
    Some(out)
}
