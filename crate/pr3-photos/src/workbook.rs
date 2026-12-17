//! A single worksheet using explicit inline strings. No formula, macro, external
//! link or relationship can be supplied by a user or by text in an image.
use crate::{MAX_CELLS, MAX_COLUMNS, MAX_PHOTOS, MAX_ROWS, Row};
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::fmt::Write;

const TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
const ROOT: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const BOOK: &str = r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Photos" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font></fonts>
<fills count="5"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF18564F"/></patternFill></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFE5A8"/></patternFill></fill><fill><patternFill patternType="solid"><fgColor rgb="FFDBF2F0"/></patternFill></fill></fills>
<borders count="1"><border/></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="4"><xf xfId="0"/><xf xfId="0" fontId="1" fillId="2" applyFont="1" applyFill="1"/><xf xfId="0" fillId="3" applyFill="1"/><xf xfId="0" fillId="4" applyFill="1"/></cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>"#;

// Opt-in conversion of plain decimals only. Keep ambiguous separators, long
// identifiers, padded codes and excessively small amounts as literal text.
fn decimal(text: &str) -> bool {
    let s = text.strip_prefix('-').unwrap_or(text);
    let (left, right) = match s.split_once('.') {
        Some((_, "")) => return false,
        Some(parts) => parts,
        None => (s, ""),
    };
    !left.is_empty()
        && !(left.len() > 1 && left.starts_with('0'))
        && left.len() + right.len() <= 15
        && left
            .bytes()
            .chain(right.bytes())
            .all(|c| c.is_ascii_digit())
}

fn column(index: usize) -> String {
    let digit = |n: usize| (b'A' + (n % 26) as u8) as char;
    if index < 26 {
        String::from(digit(index))
    } else {
        format!("{}{}", digit(index / 26 - 1), digit(index))
    }
}

fn literal(out: &mut String, text: &str) {
    for (offset, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
            // Escape OOXML's own _xHHHH_ convention, including literal _x005F_.
            '_' if text
                .as_bytes()
                .get(offset + 1..offset + 7)
                .is_some_and(|s| {
                    matches!(s[0], b'x' | b'X')
                        && s[1..5].iter().all(u8::is_ascii_hexdigit)
                        && s[5] == b'_'
                }) =>
            {
                out.push_str("_x005F_")
            }
            _ => out.push(c),
        }
    }
}
fn cell(xml: &mut String, x: usize, y: usize, text: &str, style: u8, number: bool) {
    let _ = write!(xml, r#"<c r="{}{y}" s="{style}" "#, column(x));
    if number && decimal(text) {
        let _ = write!(xml, r#"t="n"><v>{text}</v></c>"#);
    } else {
        xml.push_str(r#"t="inlineStr"><is><t xml:space="preserve">"#);
        literal(xml, text);
        xml.push_str("</t></is></c>");
    }
}

// Keep the review markers from the composer when the user opens the file.
fn uncertain(text: &str) -> bool {
    let ambiguous = |c| matches!(c, b'O' | b'o' | b'I' | b'l');
    text.contains(['?', '\u{fffd}'])
        || text.as_bytes().windows(2).any(|pair| {
            (pair[0].is_ascii_digit() && ambiguous(pair[1]))
                || (ambiguous(pair[0]) && pair[1].is_ascii_digit())
        })
}

// In the UI, narrower photos are padded to the widest selected table.
// Ignore only empty trailing cells so headless exports agree with the UI.
fn key(row: &Row) -> &[String] {
    let len = row
        .cells
        .iter()
        .rposition(|s| !s.is_empty())
        .map_or(0, |i| i + 1);
    &row.cells[..len]
}

/// Generate a complete XLSX from reviewed strings. Duplicate rows are marked,
/// never discarded. The default clients pass false for numeric conversion.
pub fn workbook(rows: &[Row], numbers: bool) -> Result<Vec<u8>, &'static str> {
    if rows.is_empty() || rows.len() > MAX_ROWS {
        return Err("Choose between 1 and 2,000 rows.");
    }
    let cols = rows.iter().map(|r| r.cells.len()).max().unwrap_or_default();
    let mut seen = BTreeMap::new();
    let mut size = 0;
    let mut count = 0;
    for row in rows {
        if !(1..=MAX_PHOTOS as u16).contains(&row.photo)
            || row.cells.is_empty()
            || cols > MAX_COLUMNS
            || row.cells.iter().all(|s| s.trim().is_empty())
        {
            return Err("Check the photo number, empty rows and 32-column limit.");
        }
        for value in &row.cells {
            if value.len() > 1024 || value.chars().any(invalid_xml) {
                return Err("A cell is too long or contains unsupported control characters.");
            }
            size += value.len();
            count += 1;
            if size > 1024 * 1024 || count > MAX_CELLS {
                return Err("Split the table into smaller workbooks.");
            }
        }
        *seen.entry(key(row)).or_insert(0usize) += 1;
    }
    let mut xml = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="1" width="14" customWidth="1"/>"#,
    );
    for i in 0..cols {
        let width = rows
            .iter()
            .filter_map(|r| r.cells.get(i))
            .map(|v| v.chars().count() + 3)
            .max()
            .unwrap_or(0)
            .clamp(16, 64);
        let n = i + 2;
        let _ = write!(
            xml,
            r#"<col min="{n}" max="{n}" width="{width}" customWidth="1"/>"#
        );
    }
    let _ = write!(
        xml,
        r#"<col min="{0}" max="{0}" width="22" customWidth="1"/></cols><sheetData><row r="1" ht="22" customHeight="1">"#,
        cols + 2
    );
    cell(&mut xml, 0, 1, "Source", 1, false);
    for i in 0..cols {
        cell(
            &mut xml,
            i + 1,
            1,
            &format!("Column {}", column(i)),
            1,
            false,
        );
    }
    cell(&mut xml, cols + 1, 1, "Review", 1, false);
    xml.push_str("</row>");
    for (i, row) in rows.iter().enumerate() {
        let y = i + 2;
        let _ = write!(xml, r#"<row r="{y}">"#);
        let duplicate = seen.get(key(row)).copied().unwrap_or(0) > 1;
        let style = if duplicate { 3 } else { 0 };
        cell(
            &mut xml,
            0,
            y,
            &format!("Photo {}", row.photo),
            style,
            false,
        );
        for (j, v) in row.cells.iter().enumerate() {
            cell(
                &mut xml,
                j + 1,
                y,
                v,
                if uncertain(v) { 2 } else { style },
                numbers,
            );
        }
        let note = match (duplicate, row.cells.iter().any(|v| uncertain(v))) {
            (true, true) => "Duplicate / check",
            (true, false) => "Duplicate",
            (false, true) => "Check",
            _ => "",
        };
        cell(
            &mut xml,
            cols + 1,
            y,
            note,
            if note.is_empty() { 0 } else { 2 },
            false,
        );
        xml.push_str("</row>");
    }
    let _ = write!(
        xml,
        r#"</sheetData><autoFilter ref="A1:{}{}"/></worksheet>"#,
        column(cols + 1),
        rows.len() + 1
    );
    Ok(xlsx(BOOK, &xml))
}

/// Export the displayed analysis as literal data, including the question,
/// scope and any caveats. Do not attach the photo-specific metadata columns.
pub fn report_workbook(rows: &[Vec<String>]) -> Result<Vec<u8>, &'static str> {
    if rows.is_empty() || rows.len() > 256 || rows.iter().any(|r| r.len() > MAX_COLUMNS) {
        return Err("Report is too large.");
    }
    let mut xml = String::from(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cols><col min="1" max="32" width="25" customWidth="1"/></cols><sheetData>"#,
    );
    for (i, row) in rows.iter().enumerate() {
        let _ = write!(xml, r#"<row r="{}">"#, i + 1);
        for (j, text) in row.iter().enumerate() {
            if text.len() > 4096 || xml.len() > 2 * 1024 * 1024 || text.chars().any(invalid_xml) {
                return Err("Invalid or oversized report text.");
            }
            cell(&mut xml, j, i + 1, text, u8::from(i == 0), false);
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    Ok(xlsx(&BOOK.replace("Photos", "Analysis"), &xml))
}

fn invalid_xml(ch: char) -> bool {
    matches!(ch, '\u{fffe}' | '\u{ffff}') || (ch < ' ' && !matches!(ch, '\r' | '\n' | '\t'))
}

fn xlsx(book: &str, xml: &str) -> Vec<u8> {
    package(&[
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", ROOT),
        ("xl/workbook.xml", book),
        ("xl/_rels/workbook.xml.rels", RELS),
        ("xl/styles.xml", STYLES),
        ("xl/worksheets/sheet1.xml", xml),
    ])
}

// Minimal ZIP32 store-only encoder for no_std. Six fixed ASCII member names,
// bounded XML lengths, no compression library, seek, filesystem or clock needed.
fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    fn short(out: &mut Vec<u8>, n: u16) {
        out.extend(n.to_le_bytes());
    }
    fn long(out: &mut Vec<u8>, n: u32) {
        out.extend(n.to_le_bytes());
    }
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for &(name, body) in parts {
        let at = out.len() as u32;
        let crc = crc32fast::hash(body.as_bytes());
        long(&mut out, 0x04034b50);
        long(&mut directory, 0x02014b50);
        short(&mut directory, 20);
        for buf in [&mut out, &mut directory] {
            for field in [20, 0, 0, 0, 0x21] {
                short(buf, field);
            }
            long(buf, crc);
            long(buf, body.len() as u32);
            long(buf, body.len() as u32);
            short(buf, name.len() as u16);
            short(buf, 0);
        }
        directory.extend([0; 10]);
        long(&mut directory, at);
        directory.extend(name.as_bytes());
        out.extend(name.as_bytes());
        out.extend(body.as_bytes());
    }
    let start = out.len() as u32;
    out.extend(&directory);
    long(&mut out, 0x06054b50);
    long(&mut out, 0);
    short(&mut out, parts.len() as u16);
    short(&mut out, parts.len() as u16);
    long(&mut out, directory.len() as u32);
    long(&mut out, start);
    short(&mut out, 0);
    out
}
