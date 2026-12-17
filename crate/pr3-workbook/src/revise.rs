//! Make a new package, preserving the original worksheets, formatting and
//! formulas. Only a user-confirmed list of literal changes can enter here.
use super::{
    Edit, MAX_BYTES, read,
    xlsx::{column, named, xml},
};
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

fn cell(edit: &Edit, style: Option<u32>) -> Result<String> {
    let value = &edit.value;
    if value.len() > 1024
        || value.chars().any(|c| {
            matches!(c, '\u{fffe}' | '\u{ffff}') || c < ' ' && !matches!(c, '\t' | '\r' | '\n')
        })
    {
        return Err("Invalid or oversized replacement.");
    }
    let style = style.map_or(String::new(), |v| format!(r#" s="{v}""#));
    let key = format!(r#"<c r="{}"{style}"#, edit.cell);
    if value.is_empty() {
        return Ok(format!("{key}/>"));
    }
    let digits = value.strip_prefix('-').unwrap_or(value);
    if !digits.starts_with('.')
        && !digits.ends_with('.')
        && digits.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        && digits.bytes().filter(u8::is_ascii_digit).count() <= 15
        && super::analysis::number(value).is_some()
    {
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
    if changes.is_some()
        && (root.children().any(|n| named(n, "sheetProtection"))
            || !text[root.range()].starts_with("<worksheet"))
    {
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
                replacements.push((c.range(), cell(ed, style)?));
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
                replacements.push((at..at, cell(ed, None)?));
                done += 1;
            }
        }
    }
    if done != changes.map_or(0, BTreeMap::len) {
        return Err(INVALID);
    }
    patch(text, replacements)
}

fn recalculate(text: &str) -> Result<String> {
    let doc = xml(text)?;
    let root = doc.root_element();
    if !text[root.range()].starts_with("<workbook")
        || root.children().any(|n| named(n, "workbookProtection"))
    {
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
    let mut settings =
        String::from(r#"<calcPr calcId="0" calcMode="auto" fullCalcOnLoad="1" forceFullCalc="1""#);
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
    for ed in edits {
        let s = book.iter().find(|s| s.name == ed.sheet).ok_or(INVALID)?;
        let (col, row, before) = s.data_cell(&ed.cell)?;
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
