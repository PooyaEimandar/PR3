//! Make a new package, preserving the original worksheets, formatting and
//! formulas. Generated formulas must match a fresh plan from the original file.
use super::{
    Edit, MAX_BYTES, read,
    xlsx::{column, named, xml},
};
use rust_decimal::Decimal;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
    ops::Range,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

type Result<T> = std::result::Result<T, &'static str>;
const UNSUPPORTED: &str =
    "Cannot revise this workbook safely. Save an unprotected, unsigned .xlsx copy first.";
const INVALID: &str = "The source cells changed. Review the workbook again before exporting.";
type Changes<'a> = BTreeMap<(u32, usize), &'a Edit>;

// Some writers prefix every SpreadsheetML element (x:worksheet, x:c, …).
// Give new, unprefixed fragments the same namespace as their parent.
fn namespace(parent: roxmltree::Node<'_, '_>) -> Result<&'static str> {
    if parent.tag_name().namespace() == parent.default_namespace() {
        return Ok("");
    }
    match parent.tag_name().namespace() {
        Some("http://schemas.openxmlformats.org/spreadsheetml/2006/main") => {
            Ok(r#" xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main""#)
        }
        Some("http://purl.oclc.org/ooxml/spreadsheetml/main") => {
            Ok(r#" xmlns="http://purl.oclc.org/ooxml/spreadsheetml/main""#)
        }
        _ => Err(UNSUPPORTED),
    }
}

fn numeric_literal(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.starts_with('.')
        && !digits.ends_with('.')
        && digits.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        && digits.bytes().filter(u8::is_ascii_digit).count() <= 15
        && super::analysis::number(value).is_some()
}

fn cell(edit: &Edit, style: Option<u32>, ns: &str) -> Result<String> {
    let value = &edit.value;
    if value.len() > 1024
        || value.chars().any(|c| {
            matches!(c, '\u{fffe}' | '\u{ffff}') || c < ' ' && !matches!(c, '\t' | '\r' | '\n')
        })
    {
        return Err("Invalid or oversized replacement.");
    }
    let style = style.map_or(String::new(), |v| format!(r#" s="{v}""#));
    let key = format!(r#"<c{ns} r="{}"{style}"#, edit.cell);
    if value.is_empty() {
        return Ok(format!("{key}/>"));
    }
    if edit.formula {
        let f = value.strip_prefix('=').ok_or(INVALID)?;
        return Ok(format!(r#"{key}><f>{f}</f></c>"#));
    }
    if numeric_literal(value) {
        return Ok(format!(r#"{key} t="n"><v>{value}</v></c>"#));
    }
    let mut text = String::new();
    for (offset, c) in value.char_indices() {
        match c {
            '&' => text.push_str("&amp;"),
            '<' => text.push_str("&lt;"),
            '>' => text.push_str("&gt;"),
            '\r' => text.push_str("&#13;"),
            '_' if value
                .as_bytes()
                .get(offset + 1..offset + 7)
                .is_some_and(|s| {
                    matches!(s[0], b'x' | b'X')
                        && s[1..5].iter().all(u8::is_ascii_hexdigit)
                        && s[5] == b'_'
                }) =>
            {
                text.push_str("_x005F_")
            }
            _ => text.push(c),
        }
    }
    Ok(format!(
        r#"{key} t="inlineStr"><is><t xml:space="preserve">{text}</t></is></c>"#
    ))
}

fn patch(text: &str, mut replacements: Vec<(Range<usize>, String)>) -> Result<String> {
    replacements.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::new();
    let mut start = 0;
    for (range, replacement) in replacements {
        out.push_str(text.get(start..range.start).ok_or(UNSUPPORTED)?);
        out.push_str(&replacement);
        start = range.end;
    }
    out.push_str(text.get(start..).ok_or(UNSUPPORTED)?);
    xml(&out)?;
    Ok(out)
}

fn check_merged_cells(root: roxmltree::Node<'_, '_>, changes: &Changes<'_>) -> Result<()> {
    for merged in root.descendants().filter(|n| named(*n, "mergeCell")) {
        let range = merged.attribute("ref").ok_or(UNSUPPORTED)?;
        let (first, last) = range.split_once(':').unwrap_or((range, range));
        let (left, top) = super::review::address(first).ok_or(UNSUPPORTED)?;
        let (right, bottom) = super::review::address(last).ok_or(UNSUPPORTED)?;
        if changes.keys().any(|&(r, c)| {
            (top..=bottom).contains(&r) && (left..=right).contains(&c) && (r, c) != (top, left)
        }) {
            return Err("Use the top-left cell of a merged range.");
        }
    }
    Ok(())
}

fn update_sheet(text: &str, changes: Option<&Changes<'_>>) -> Result<String> {
    let doc = xml(text)?;
    let root = doc.root_element();
    if !named(root, "worksheet") {
        return Err(UNSUPPORTED);
    }
    if changes.is_some() && root.children().any(|n| named(n, "sheetProtection")) {
        return Err(UNSUPPORTED);
    }
    if let Some(map) = changes {
        check_merged_cells(root, map)?;
    }
    let mut replacements = Vec::new();
    let mut done = 0;
    let mut row = 0;
    let table = root
        .children()
        .find(|n| named(*n, "sheetData"))
        .ok_or(UNSUPPORTED)?;
    for r in table.children().filter(|n| named(*n, "row")) {
        row = r
            .attribute("r")
            .map_or(Some(row + 1), |v| v.parse::<u32>().ok())
            .filter(|n| *n <= 1_048_576)
            .ok_or(UNSUPPORTED)?;
        let mut next = 0;
        let mut cols = Vec::new();
        for c in r.children().filter(|n| named(*n, "c")) {
            let col = c.attribute("r").map_or(Ok(next), |v| column(v, row))?;
            next = col + 1;
            let formula = c.children().find(|n| named(*n, "f"));
            if let Some(f) = formula {
                // Only the anchor has a formula tag. The other results look
                // like ordinary data cells and cannot safely be edited or kept.
                if matches!(f.attribute("t"), Some("array" | "dataTable"))
                    && f.attribute("ref").is_none_or(|range| range.contains(':'))
                {
                    return Err(
                        "Cannot safely revise multi-cell array formulas or Excel data tables.",
                    );
                }
                // Dependencies can cross tabs. Never pass a stale cached value
                // off as the result of the edited workbook.
                for saved in c.children().filter(|n| named(*n, "v")) {
                    replacements.push((saved.range(), String::new()));
                }
            }
            if let Some(ed) = changes.and_then(|map| map.get(&(row, col))) {
                if formula.is_some()
                    || c.attributes()
                        .any(|attr| !matches!(attr.name(), "r" | "s" | "t"))
                {
                    return Err(UNSUPPORTED);
                }
                let style = c
                    .attribute("s")
                    .map(str::parse::<u32>)
                    .transpose()
                    .map_err(|_| UNSUPPORTED)?;
                replacements.push((c.range(), cell(ed, style, namespace(r)?)?));
                done += 1;
            }
            cols.push((col, c.range()));
        }
        if let Some(map) = changes {
            for (&(_, col), ed) in map.range((row, 0)..=(row, usize::MAX)) {
                if cols.iter().any(|(i, _)| *i == col) {
                    continue;
                }
                let at = if let Some((_, range)) = cols.iter().find(|(i, _)| *i > col) {
                    range.start
                } else {
                    cols.last().ok_or(UNSUPPORTED)?.1.end
                };
                replacements.push((at..at, cell(ed, None, namespace(r)?)?));
                done += 1;
            }
        }
    }
    if done != changes.map_or(0, BTreeMap::len) {
        return Err(INVALID);
    }
    let output = patch(text, replacements)?;
    if changes.is_some_and(|edits| edits.values().any(|e| e.formula)) {
        cache_repairs(&output)
    } else {
        Ok(output)
    }
}

// Mobile viewers may only display cached values. Rebuild a small, checked
// subset from raw numeric inputs after patching, never from old formula results.
// Anything else (including forward dependencies) waits for Excel on open.
fn cache_repairs(text: &str) -> Result<String> {
    use super::{
        repair::{binary, vertical_sum},
        review::address,
    };
    let doc = xml(text)?;
    let mut values = BTreeMap::new();
    let mut formulas = Vec::new();
    for c in doc.descendants().filter(|n| named(*n, "c")) {
        let Some(coord) = c.attribute("r").and_then(address) else {
            // Implicit coordinates could be inside a SUM range.
            return Ok(text.into());
        };
        if let Some(f) = c.children().find(|n| named(*n, "f")) {
            values.insert(coord, None);
            formulas.push((coord, f));
        } else if let Some(raw) = c.children().find(|n| named(*n, "v")).and_then(|v| v.text()) {
            let value = match c.attribute("t") {
                None | Some("n") => super::analysis::number(raw),
                _ => None,
            };
            values.insert(coord, value);
        }
    }
    let mut replacements = Vec::new();
    let mut budget = super::MAX_CELLS;
    for (coord, f) in formulas {
        if !matches!(f.parent().and_then(|c| c.attribute("t")), None | Some("n"))
            || !matches!(f.attribute("t"), None | Some("normal" | "array"))
        {
            continue;
        }
        let raw = f.text().unwrap_or_default();
        let result = if let Some((r, (a, op, b))) = binary(raw) {
            match (values.get(&(a, r)), values.get(&(b, r))) {
                (Some(Some(x)), Some(Some(y))) => match op {
                    '+' => x.checked_add(*y),
                    '-' => x.checked_sub(*y),
                    '*' => x.checked_mul(*y),
                    _ => None,
                },
                _ => None,
            }
        } else if let Some((col, start, end)) = vertical_sum(raw) {
            values
                .range((col, start)..=(col, end))
                .try_fold(Decimal::ZERO, |acc, (_, v)| {
                    budget = budget.checked_sub(1)?;
                    acc.checked_add((*v)?)
                })
        } else {
            None
        };
        if let Some(value) = result {
            values.insert(coord, Some(value));
            let at = f.range().end;
            let ns = namespace(f.parent().ok_or(UNSUPPORTED)?)?;
            replacements.push((at..at, format!("<v{ns}>{}</v>", value.normalize())));
        }
    }
    patch(text, replacements)
}

fn recalculate(text: &str) -> Result<String> {
    let doc = xml(text)?;
    let root = doc.root_element();
    if !named(root, "workbook") || root.children().any(|n| named(n, "workbookProtection")) {
        return Err(UNSUPPORTED);
    }
    let range = if let Some(node) = root.children().find(|n| named(*n, "calcPr")) {
        node.range()
    } else {
        let pos = root
            .children()
            .filter(|n| {
                matches!(
                    n.tag_name().name(),
                    "sheets" | "functionGroups" | "externalReferences" | "definedNames"
                )
            })
            .map(|n| n.range().end)
            .next_back()
            .ok_or(UNSUPPORTED)?;
        pos..pos
    };
    let ns = namespace(root)?;
    let mut settings =
        format!(r#"<calcPr{ns} calcId="0" calcMode="auto" fullCalcOnLoad="1" forceFullCalc="1""#);
    if let Some(node) = root.children().find(|n| named(*n, "calcPr")) {
        for attribute in node.attributes().filter(|a| {
            !matches!(
                a.name(),
                "calcId" | "calcMode" | "fullCalcOnLoad" | "forceFullCalc"
            )
        }) {
            settings.push(' ');
            settings.push_str(&text[attribute.range()]);
        }
    }
    settings.push_str("/>");
    patch(text, vec![(range, settings)])
}

pub fn revise(bytes: &[u8], edits: &[Edit]) -> Result<Vec<u8>> {
    if edits.is_empty() || edits.len() > 32 {
        return Err("Choose between one and 32 changes.");
    }
    let book = read(bytes)?;
    let mut plan: BTreeMap<&str, Changes<'_>> = BTreeMap::new();
    let mut proposals = BTreeMap::new();
    for ed in edits {
        let s = book.iter().find(|s| s.name == ed.sheet).ok_or(INVALID)?;
        let (col, row, before) = s.data_cell(&ed.cell)?;
        if ed.formula {
            let candidates = proposals.entry(&s.name).or_insert_with(|| {
                let requested: BTreeSet<_> = edits
                    .iter()
                    .filter(|e| e.sheet == s.name && e.formula)
                    .filter_map(|e| super::review::address(&e.cell))
                    .collect();
                super::repair::check(s, |i, n| requested.contains(&(i, n))).edits
            });
            if !candidates.contains(ed) {
                return Err(INVALID);
            }
            // A literal edit in the same draft can remove a required input
            // or turn it into text that Excel SUM silently ignores.
            let changed_inputs = edits
                .iter()
                .filter(|e| e.sheet == ed.sheet && !e.formula && !numeric_literal(&e.value));
            let f = &ed.value[1..];
            if let Some((_, (left, _, right))) = super::repair::binary(f) {
                let source = s
                    .rows
                    .binary_search_by_key(&row, |r| r.number)
                    .map_err(|_| INVALID)?;
                for input in [left, right] {
                    let cell = format!("{}{row}", super::letter(input));
                    let available = edits
                        .iter()
                        .find(|e| e.sheet == ed.sheet && e.cell == cell)
                        .map_or_else(
                            || !s.blank(&s.rows[source], input),
                            |e| e.formula || numeric_literal(&e.value),
                        );
                    if !available {
                        return Err(
                            "Keep numeric inputs for each proposed formula or remove the dependent formula too.",
                        );
                    }
                }
            } else if let Some((column, first, last)) = super::repair::vertical_sum(f)
                && changed_inputs
                    .filter_map(|e| super::review::address(&e.cell))
                    .any(|(i, n)| i == column && (first..=last).contains(&n))
            {
                return Err("Keep numeric inputs for each proposed sum or remove that sum.");
            }
        }
        if ed.cell != format!("{}{row}", super::letter(col))
            || ed.before != before
            || plan
                .entry(&s.source)
                .or_default()
                .insert((row, col), ed)
                .is_some()
        {
            return Err(INVALID);
        }
    }
    let mut src = ZipArchive::new(Cursor::new(bytes)).map_err(|_| UNSUPPORTED)?;
    let mut dest = ZipWriter::new(Cursor::new(Vec::new()));
    let mut names = BTreeSet::new();
    let mut remaining = 32 * 1024 * 1024usize;
    for i in 0..src.len() {
        let mut part = src.by_index(i).map_err(|_| UNSUPPORTED)?;
        let name = part.name().map_err(|_| UNSUPPORTED)?.into_owned();
        let lower = name.to_ascii_lowercase();
        if part.enclosed_name().is_none()
            || part.is_symlink()
            || part.encrypted()
            || !names.insert(lower.clone())
            || lower.contains("vbaproject")
            || lower.starts_with("_xmlsignatures/")
            || lower.starts_with("xl/macrosheets/")
        {
            return Err(UNSUPPORTED);
        }
        if name == "xl/workbook.xml"
            || name == "[Content_Types].xml"
            || (name.starts_with("xl/worksheets/") && name.ends_with(".xml"))
        {
            let limit = remaining.min(MAX_BYTES);
            let mut text = String::new();
            part.by_ref()
                .take(limit as u64 + 1)
                .read_to_string(&mut text)
                .map_err(|_| UNSUPPORTED)?;
            if text.len() > limit {
                return Err(UNSUPPORTED);
            }
            remaining -= text.len();
            let output = match name.as_str() {
                "xl/workbook.xml" => recalculate(&text)?,
                "[Content_Types].xml" => {
                    if text.to_ascii_lowercase().contains("macroenabled") {
                        return Err(UNSUPPORTED);
                    }
                    text
                }
                _ => update_sheet(&text, plan.remove(name.as_str()).as_ref())?,
            };
            dest.start_file(
                name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .map_err(|_| UNSUPPORTED)?;
            dest.write_all(output.as_bytes()).map_err(|_| UNSUPPORTED)?;
        } else {
            dest.raw_copy_file(part).map_err(|_| UNSUPPORTED)?;
        }
    }
    if !plan.is_empty() {
        return Err(INVALID);
    }
    let output = dest.finish().map_err(|_| UNSUPPORTED)?.into_inner();
    read(&output)?;
    Ok(output)
}
