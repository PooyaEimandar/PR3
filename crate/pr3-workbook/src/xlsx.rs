//! Read only the workbook parts we need. No extraction to disk, formula evaluation,
//! macro execution, link resolution or access to URLs in document relationships.
use super::{MAX_CELLS, MAX_COLUMNS, Row, Sheet};
use roxmltree::{Document, Node, ParsingOptions};
use rust_decimal::Decimal;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use time::{Date, Duration, Month};
use zip::ZipArchive;

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_XML: usize = 32 * 1024 * 1024;
const INVALID: &str = "Cannot read this workbook. Save an unencrypted .xlsx copy in Excel.";
const LARGE: &str = "Workbook is too large. Save fewer rows or sheets in a separate file.";
type Result<T> = std::result::Result<T, &'static str>;

struct Package<'a> {
    zip: ZipArchive<Cursor<&'a [u8]>>,
    remaining: usize,
    cells: usize,
    text: usize,
}

impl Package<'_> {
    fn part(&mut self, path: &str) -> Result<String> {
        let part = self.zip.by_name(path).map_err(|_| INVALID)?;
        let limit = self.remaining.min(MAX_BYTES);
        if part.size() > limit as u64 {
            return Err(LARGE);
        }
        let mut text = String::new();
        part.take(limit as u64 + 1)
            .read_to_string(&mut text)
            .map_err(|_| INVALID)?;
        if text.len() > limit {
            return Err(LARGE);
        }
        self.remaining -= text.len();
        Ok(text)
    }

    fn optional(&mut self, name: &str) -> Result<Option<String>> {
        if self.zip.file_names_raw().any(|n| n == name.as_bytes()) {
            self.part(name).map(Some)
        } else {
            Ok(None)
        }
    }
}

pub(crate) fn xml(text: &str) -> Result<Document<'_>> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 600_000,
        },
    )
    .map_err(|_| INVALID)
}

pub(crate) fn named(n: Node<'_, '_>, tag: &str) -> bool {
    n.is_element() && n.tag_name().name() == tag
}

fn content(node: Node<'_, '_>) -> String {
    node.children()
        .filter(|n| named(*n, "t") || named(*n, "r"))
        .flat_map(|n| {
            n.descendants()
                .filter(|c| named(*c, "t"))
                .filter_map(|t| t.text())
        })
        .collect()
}

pub(crate) fn column(reference: &str, row: u32) -> Result<usize> {
    let letters = reference.trim_end_matches(|ch: char| ch.is_ascii_digit());
    if letters.len() > 3
        || letters.is_empty()
        || !letters.bytes().all(|c| c.is_ascii_uppercase())
        || reference[letters.len()..].parse::<u32>() != Ok(row)
    {
        return Err(INVALID);
    }
    Ok(letters
        .bytes()
        .fold(0usize, |v, b| v * 26 + (b - b'A' + 1) as usize)
        - 1)
}

#[derive(Clone, Copy, Default)]
enum Format {
    #[default]
    Plain,
    Date,
    Time,
    /// Hours that keep counting past 24, such as a weekly total.
    Elapsed,
    DateTime,
    Padded(usize),
    Percent,
}

fn formats(bytes: Option<String>) -> Result<Vec<Format>> {
    let Some(text) = bytes else {
        return Ok(Vec::new());
    };
    let doc = xml(&text)?;
    let mut custom = BTreeMap::new();
    for node in doc.descendants().filter(|n| named(*n, "numFmt")) {
        let Some(id) = node.attribute("numFmtId") else {
            continue;
        };
        let code = node
            .attribute("formatCode")
            .unwrap_or("")
            .to_ascii_lowercase();
        let first = code.split(';').next().unwrap_or("");
        let mut filtered = String::new();
        let mut quoted = false;
        let mut escape = false;
        let mut bracket = false;
        let mut inside = String::new();
        let mut elapsed = false;
        for c in first.chars() {
            if escape {
                escape = false;
                continue;
            }
            match c {
                '\\' | '_' | '*' => escape = true,
                '"' => quoted = !quoted,
                _ if quoted => {}
                '[' => {
                    bracket = true;
                    inside.clear();
                }
                ']' => {
                    bracket = false;
                    // [h], [mm] and [s], but not a color, locale or condition.
                    elapsed |= ["h", "m", "s"]
                        .iter()
                        .any(|unit| !inside.is_empty() && inside.replace(unit, "").is_empty());
                }
                _ if bracket => inside.push(c),
                _ => filtered.push(c),
            }
        }
        let time = filtered.contains(['h', 's']);
        // Without a time, "m" is the month: "mmm" shows only its name.
        let date = filtered.contains(['y', 'd'])
            || (!time && filtered.contains('m') && !filtered.contains(['0', '#', '?']));
        let fmt = match (date, time) {
            _ if elapsed => Format::Elapsed,
            (true, true) => Format::DateTime,
            (true, false) => Format::Date,
            (false, true) => Format::Time,
            _ if filtered.contains('%') => Format::Percent,
            _ if (2..=64).contains(&filtered.len()) && filtered.bytes().all(|b| b == b'0') => {
                Format::Padded(filtered.len())
            }
            _ => Format::Plain,
        };
        custom.insert(id, fmt);
    }
    let mut list = Vec::new();
    if let Some(xfs) = doc.descendants().find(|n| named(*n, "cellXfs")) {
        for xf in xfs.children().filter(|n| named(*n, "xf")) {
            let code = xf.attribute("numFmtId").unwrap_or("0");
            list.push(match code.parse::<u32>().unwrap_or(0) {
                14..=17 | 27..=36 | 50..=58 => Format::Date,
                18..=21 | 45 | 47 => Format::Time,
                46 => Format::Elapsed,
                22 => Format::DateTime,
                9 | 10 => Format::Percent,
                _ => custom.get(code).copied().unwrap_or_default(),
            });
        }
    }
    Ok(list)
}

fn format_number(raw: &str, fmt: Format, epoch_1904: bool) -> String {
    let shown = match fmt {
        Format::Plain => None,
        Format::Padded(width) => raw
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| format!("{raw:0>width$}")),
        Format::Percent => super::analysis::number(raw)
            .and_then(|v| v.checked_mul(100.into()))
            .map(|n| format!("{}%", significant(n))),
        Format::Date | Format::DateTime | Format::Time | Format::Elapsed => {
            date_time(raw, fmt, epoch_1904)
        }
    };
    // One value its format cannot show, such as a date before 1900, must not
    // make the whole workbook unreadable. Excel fills that cell with #####.
    shown.unwrap_or_else(|| plain(raw))
}

/// Some writers serialize an IEEE-754 tail (90.09999999999999 for 90.1). Excel
/// itself keeps 15 significant digits.
fn significant(value: Decimal) -> Decimal {
    if value.fract().is_zero() {
        return value.normalize();
    }
    value.round_sf(15).unwrap_or(value).normalize()
}

/// Round fractional numbers only. Never change text, integer codes or leading zeros.
fn plain(raw: &str) -> String {
    if raw.contains(['.', 'E', 'e'])
        && let Some(value) = super::analysis::number(raw)
        && !value.fract().is_zero()
    {
        return significant(value).to_string();
    }
    raw.to_owned()
}

/// Floating point is confined to Excel's day/time encoding. `None` when the
/// number is not a date or time Excel can show.
fn date_time(raw: &str, fmt: Format, epoch_1904: bool) -> Option<String> {
    let serial = raw.parse::<f64>().ok()?;
    let clock_only = matches!(fmt, Format::Time | Format::Elapsed);
    if !(-3_000_000.0..3_000_000.0).contains(&serial) || (serial < 0.0 && !clock_only) {
        return None;
    }
    let total = (serial * 86_400.0).round() as i64;
    let sign = if total < 0 { "-" } else { "" };
    let seconds = total.abs();
    let hours = match fmt {
        Format::Elapsed => seconds / 3600,
        _ => seconds / 3600 % 24,
    };
    let clock = format!(
        "{sign}{hours:02}:{:02}:{:02}",
        seconds / 60 % 60,
        seconds % 60
    );
    if clock_only {
        return Some(clock);
    }
    let days = seconds / 86_400;
    let date = if !epoch_1904 && days == 60 {
        "1900-02-29".to_owned()
    } else {
        let (year, offset) = if epoch_1904 {
            (1904, 0)
        } else {
            (1900, 1 + i64::from(days > 60))
        };
        Date::from_calendar_date(year, Month::January, 1)
            .ok()?
            .checked_add(Duration::days(days - offset))?
            .to_string()
    };
    Some(match fmt {
        Format::DateTime => format!("{date} {clock}"),
        _ => date,
    })
}

// Photos to Excel can contain unrelated tables on one physical tab. Keep
// matching headings together, but never treat a balance as a unit price.
fn photo_tables(name: String, mut rows: Vec<Row>, width: usize) -> Result<Vec<Sheet>> {
    let mut sources = BTreeSet::new();
    let mut split = false;
    // Determine each heading block inside its own photo. Do not borrow
    // rows from the next photo to interpret an incomplete first capture.
    let mut first: Option<&[Row]> = None;
    for group in rows[1..].chunk_by(|a, b| a.get(0) == b.get(0)) {
        let source = group[0].get(0);
        if source.len() > 8
            || !source
                .strip_prefix("Photo ")
                .is_some_and(|n| n.parse::<u8>().is_ok_and(|num| (1..=12).contains(&num)))
            || group.iter().any(|r| r.cells.len() > width)
        {
            return Err(INVALID);
        }
        if sources.insert(source) && sources.len() > 12 {
            return Err(INVALID);
        }
        let titles = super::title_rows(group, 1, width - 1, true);
        let top = &group[..=titles];
        if let Some(expected) = first {
            split |= top.len() != expected.len()
                || !super::labels(&group[titles], 1, width - 1)
                || top
                    .iter()
                    .zip(expected)
                    .any(|(row, other)| (1..width - 1).any(|i| row.get(i) != other.get(i)));
        } else {
            first = Some(top);
        }
    }
    if !split {
        return Sheet::from_populated_rows(name, rows).map(|s| vec![s]);
    }
    let mut wrapper = rows.remove(0);
    // Only the identifying labels are needed when duplicating the wrapper.
    for cell in &mut wrapper.cells[2..width - 1] {
        cell.clear();
    }
    let mut groups: Vec<(String, Vec<Row>)> = Vec::new();
    for row in rows {
        if let Some((_, group)) = groups.iter_mut().find(|(label, _)| label == row.get(0)) {
            group.push(row);
        } else {
            groups.push((
                row.get(0).to_owned(),
                vec![
                    Row {
                        number: wrapper.number,
                        cells: wrapper.cells.clone(),
                    },
                    row,
                ],
            ));
        }
    }
    groups
        .into_iter()
        .map(|(source, rows)| {
            let mut sheet = Sheet::from_populated_rows("Photos".into(), rows)?;
            sheet.name = source;
            sheet
                .notes
                .push("Different photo layouts. Analyzing this photo separately.".into());
            Ok(sheet)
        })
        .collect()
}

fn worksheet(
    pkg: &mut Package<'_>,
    path: &str,
    name: String,
    shared: &[String],
    styles: &[Format],
    epoch: bool,
) -> Result<Vec<Sheet>> {
    let text = pkg.part(path)?;
    let doc = xml(&text)?;
    let table = doc
        .root_element()
        .children()
        .find(|n| named(*n, "sheetData"))
        .ok_or(INVALID)?;
    let mut rows = Vec::new();
    let (mut formulas, mut missing, mut errors, mut hidden) = (0, 0, 0, 0);
    let mut last = 0;
    let mut details = Vec::new();
    let mut numeric_text = Vec::new();
    for r in table.children().filter(|n| named(*n, "row")) {
        let row = match r.attribute("r") {
            Some(v) => v.parse::<u32>().map_err(|_| INVALID)?,
            None => last + 1,
        };
        if row <= last || row > 1_048_576 {
            return Err(INVALID);
        }
        last = row;
        if matches!(r.attribute("hidden"), Some("1" | "true")) {
            hidden += 1;
        }
        let mut cells = Vec::new();
        let mut has_formula = false;
        let mut next = 0;
        for c in r.children().filter(|n| named(*n, "c")) {
            let col = match c.attribute("r") {
                Some(v) => column(v, row)?,
                None => next,
            };
            if col < next {
                return Err(INVALID);
            }
            next = col + 1;
            let raw = c
                .children()
                .find(|n| named(*n, "v"))
                .and_then(|n| n.text())
                .unwrap_or("");
            let expression = c.children().find(|n| named(*n, "f"));
            let formula = expression.is_some();
            if formula {
                has_formula = true;
                formulas += 1;
                if raw.is_empty() {
                    missing += 1;
                }
            }
            let kind = c.attribute("t").unwrap_or("n");
            if raw.is_empty() && kind != "inlineStr" && !formula {
                continue;
            }
            if col >= MAX_COLUMNS {
                return Err(LARGE);
            }
            let style = c
                .attribute("s")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let value = match kind {
                "s" if !raw.is_empty() => shared
                    .get(raw.parse::<usize>().map_err(|_| INVALID)?)
                    .ok_or(INVALID)?
                    .clone(),
                "inlineStr" => c
                    .children()
                    .find(|n| named(*n, "is"))
                    .map(content)
                    .unwrap_or_default(),
                "b" => match raw {
                    "1" => "TRUE",
                    "0" => "FALSE",
                    _ => "",
                }
                .to_owned(),
                "e" => {
                    if !raw.is_empty() {
                        errors += 1;
                    }
                    raw.to_owned()
                }
                "n" => format_number(raw, styles.get(style).copied().unwrap_or_default(), epoch),
                "d" | "str" | "s" => raw.to_owned(),
                _ => return Err(INVALID),
            };
            pkg.text = pkg.text.checked_sub(value.len()).ok_or(LARGE)?;
            pkg.cells = pkg.cells.checked_sub(col + 1 - cells.len()).ok_or(LARGE)?;
            if kind != "n" && super::analysis::number(&value).is_some() {
                numeric_text.push((row, col));
            }
            if formula || kind == "e" {
                details.push(super::CellInfo {
                    row,
                    col,
                    error: kind == "e" && !raw.is_empty(),
                    formula: expression.map(|f| f.text().unwrap_or("").chars().take(512).collect()),
                    saved: value.chars().take(160).collect(),
                });
            }
            cells.resize(col, String::new());
            cells.push(value);
        }
        if has_formula || cells.iter().any(|v| !v.trim().is_empty()) {
            rows.push(Row { number: row, cells });
        }
    }
    let width = rows.first().map_or(0, |r| r.cells.len());
    let photo = super::photo_export(&name, &rows, width);
    let mut sheets = if photo {
        photo_tables(name, rows, width)?
    } else {
        vec![Sheet::from_populated_rows(name, rows)?]
    };
    let split = sheets.len() > 1;
    for sheet in &mut sheets {
        sheet.source = path.to_owned();
        if split {
            sheet.numeric_text = numeric_text
                .iter()
                .copied()
                .filter(|(n, _)| sheet.rows.binary_search_by_key(n, |r| r.number).is_ok())
                .collect();
            sheet.details = details
                .iter()
                .filter(|d| {
                    sheet
                        .rows
                        .binary_search_by_key(&d.row, |r| r.number)
                        .is_ok()
                })
                .cloned()
                .collect();
        } else {
            sheet.numeric_text = core::mem::take(&mut numeric_text);
            sheet.details = core::mem::take(&mut details);
        }
        if formulas > 0 {
            sheet.subtotals = super::repair::subtotals(sheet);
        }
        sheet.exclude_footer(photo);
        if formulas > 0 {
            if !sheet.subtotals.is_empty() {
                sheet.notes.push("Calculations skip repeated section subtotals when the detail amounts are present.".into());
            }
            let noun = if formulas == 1 { "formula" } else { "formulas" };
            let mut warning = format!("{formulas} {noun}. Saved results may be stale.");
            if missing > 0 {
                warning.push_str(&format!(" {missing} without saved values."));
            }
            sheet.notes.push(warning);
        }
        if errors > 0 {
            sheet.notes.push(format!(
                "{errors} Excel errors excluded from numeric calculations."
            ));
        }
        if hidden > 0 {
            sheet
                .notes
                .push(format!("Includes {hidden} hidden or filtered rows."));
        }
    }
    Ok(sheets)
}

pub fn read(bytes: &[u8]) -> Result<Vec<Sheet>> {
    if bytes.len() > MAX_BYTES {
        return Err(LARGE);
    }
    if !bytes.starts_with(b"PK\x03\x04") {
        return Err(INVALID);
    }
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
    if zip.len() > 4096 {
        return Err(LARGE);
    }
    let mut pkg = Package {
        zip,
        remaining: MAX_XML,
        cells: MAX_CELLS,
        text: 8 * 1024 * 1024,
    };
    let book_text = pkg.part("xl/workbook.xml")?;
    let book = xml(&book_text)?;
    let epoch = book
        .descendants()
        .any(|n| named(n, "workbookPr") && matches!(n.attribute("date1904"), Some("1" | "true")));
    let rels_text = pkg.part("xl/_rels/workbook.xml.rels")?;
    let rels = xml(&rels_text)?;
    let mut targets = BTreeMap::new();
    for rel in rels.descendants().filter(|n| named(*n, "Relationship")) {
        if rel.attribute("TargetMode") == Some("External") {
            continue;
        }
        let Some(target) = rel.attribute("Target") else {
            continue;
        };
        let path = if let Some(abs) = target.strip_prefix('/') {
            abs.to_owned()
        } else {
            format!("xl/{target}")
        };
        if path.starts_with("xl/worksheets/") && !path.contains("..") && !path.contains('\\') {
            targets.insert(rel.attribute("Id").ok_or(INVALID)?, path);
        }
    }
    let shared = match pkg.optional("xl/sharedStrings.xml")? {
        None => Vec::new(),
        Some(text) => xml(&text)?
            .root_element()
            .children()
            .filter(|n| named(*n, "si"))
            .map(content)
            .collect(),
    };
    let styles = formats(pkg.optional("xl/styles.xml")?)?;
    let mut result = Vec::new();
    let mut names = BTreeSet::new();
    let mut skipped = 0;
    for s in book.descendants().filter(|n| named(*n, "sheet")) {
        let id = s
            .attributes()
            .find(|a| a.name() == "id")
            .ok_or(INVALID)?
            .value();
        let Some(path) = targets.get(id) else {
            skipped += 1;
            continue;
        };
        if matches!(s.attribute("state"), Some("hidden" | "veryHidden")) {
            skipped += 1;
            continue;
        }
        let name = s.attribute("name").ok_or(INVALID)?;
        if name.is_empty() || name.len() > 128 {
            return Err(INVALID);
        }
        for table in worksheet(&mut pkg, path, name.to_owned(), &shared, &styles, epoch)? {
            if result.len() >= 32 {
                return Err(LARGE);
            }
            if !names.insert(table.name.to_lowercase()) {
                return Err(INVALID);
            }
            result.push(table);
        }
    }
    if result.is_empty() {
        return Err("No visible worksheets found.");
    }
    if skipped > 0 {
        for sheet in &mut result {
            let noun = if skipped == 1 { "tab" } else { "tabs" };
            sheet
                .notes
                .push(format!("Skipped {skipped} hidden or non-worksheet {noun}."));
        }
    }
    Ok(result)
}
