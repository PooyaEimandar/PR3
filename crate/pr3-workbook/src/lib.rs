//! Local workbook questions. Hosts without a filesystem can supply their own rows.
#![cfg_attr(not(feature = "xlsx"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};
use serde::Serialize;

mod analysis;
mod conversation;
mod repair;
mod review;
pub use conversation::{Exchange, INSTRUCTIONS, Prompt, Response, ask, supported};
pub use review::Edit;
#[cfg(feature = "xlsx")]
mod revise;
pub use analysis::analyze;
#[cfg(feature = "xlsx")]
pub use revise::revise;
#[cfg(feature = "xlsx")]
mod xlsx;
#[cfg(feature = "xlsx")]
pub use xlsx::{MAX_BYTES, read};

pub const MAX_COLUMNS: usize = 256;
pub const MAX_CELLS: usize = 200_000;

#[derive(Debug)]
pub struct Row {
    pub number: u32,
    pub cells: Vec<String>,
}

impl Row {
    pub fn get(&self, index: usize) -> &str {
        self.cells.get(index).map_or("", String::as_str)
    }
}

#[derive(Debug, Clone)]
struct CellInfo {
    row: u32,
    col: usize,
    formula: Option<String>,
    error: bool,
    saved: String,
}

#[derive(Debug)]
pub struct Sheet {
    pub name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
    pub notes: Vec<String>,
    #[cfg(feature = "xlsx")]
    source: String,
    details: Vec<CellInfo>,
    // Physical subtotal rows and columns that duplicate the details above.
    subtotals: BTreeMap<u32, Vec<usize>>,
    // Excel SUM ignores text even when the analysis parser accepts its digits.
    numeric_text: Vec<(u32, usize)>,
    pub header_row: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct Answer {
    pub sheets: Vec<String>,
    pub sheet: String,
    pub columns: Vec<String>,
    pub row_count: usize,
    pub title: String,
    pub summary: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub notes: Vec<String>,
    pub metric: Option<String>,
    /// Index of the value column for a bar chart. The first column holds labels.
    pub chart: Option<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<Edit>,
    /// Explicitly restoring an original value cancels any pending UI edit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchanged: Vec<String>,
}

fn letter(index: usize) -> String {
    let digit = |i: usize| char::from(b'A' + (i % 26) as u8);
    if index < 26 {
        digit(index).to_string()
    } else {
        format!("{}{}", digit(index / 26 - 1), digit(index))
    }
}

fn photo_export(name: &str, rows: &[Row], width: usize) -> bool {
    name == "Photos"
        && width >= 3
        && rows.first().is_some_and(|r| {
            r.get(0) == "Source" && r.get(1) == "Column A" && r.get(width - 1) == "Review"
        })
        && rows.get(1).is_some_and(|r| r.get(0).starts_with("Photo "))
}

fn populated(row: &Row, start: usize, end: usize) -> usize {
    (start..end)
        .filter(|&i| !row.get(i).trim().is_empty())
        .count()
}

fn labels(row: &Row, start: usize, end: usize) -> bool {
    (start..end).all(|i| {
        let value = row.get(i).trim();
        value.is_empty()
            || (analysis::number(value).is_none()
                && !value.starts_with(|c: char| c.is_ascii_digit()))
    })
}

// Titles above a table fill one cell each. They count only when a row of at
// least two labels follows, so a one-column list keeps its rows. OCR can
// capture a heading without any data. It still identifies that photo's layout.
fn title_rows(rows: &[Row], start: usize, end: usize, photo: bool) -> usize {
    let titles = rows
        .iter()
        .take_while(|r| {
            populated(r, start, end) == 1
                && (start..end).all(|i| analysis::number(r.get(i)).is_none())
        })
        .count();
    let headed = rows.len() > titles + usize::from(!photo)
        && populated(&rows[titles], start, end) >= 2
        && labels(&rows[titles], start, end);
    if headed { titles } else { 0 }
}

impl Sheet {
    fn formula(&self, row: u32, col: usize) -> Option<&str> {
        self.details
            .binary_search_by_key(&(row, col), |d| (d.row, d.col))
            .ok()
            .and_then(|i| self.details[i].formula.as_deref())
    }

    fn subtotal(&self, row: &Row, col: usize) -> bool {
        self.subtotals
            .get(&row.number)
            .is_some_and(|cols| cols.contains(&col))
    }

    fn blank(&self, row: &Row, col: usize) -> bool {
        row.get(col).trim().is_empty() && self.formula(row.number, col).is_none()
    }

    /// Preserve physical Excel row numbers. Missing cells are empty strings.
    pub fn from_rows(name: String, mut rows: Vec<Row>) -> Result<Self, &'static str> {
        rows.retain(|r| r.cells.iter().any(|v| !v.trim().is_empty()));
        let width = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        let photo = photo_export(&name, &rows, width);
        let mut sheet = Self::from_populated_rows(name, rows)?;
        sheet.exclude_footer(photo);
        Ok(sheet)
    }

    // Exclude a conventional totals footer only after inspecting XLSX formulas.
    // Repeated, verified section totals must remain addressable for repairs.
    fn exclude_footer(&mut self, photo: bool) {
        let start = usize::from(photo);
        let end = self.headers.len() - start;
        // Matching photos share a logical sheet, but each can end in a
        // separate total. Inspect boundaries before removing any rows.
        let mut footers = Vec::new();
        for group in self.rows.chunk_by(|a, b| !photo || a.get(0) == b.get(0)) {
            if group.len() > 1
                && let Some(r) = group.last()
                && (self.subtotals.len() < 2 || !self.subtotals.contains_key(&r.number))
                && matches!(
                    r.get(start).trim().to_ascii_lowercase().as_str(),
                    "total" | "grand total" | "subtotal"
                )
                && (start + 1..end).any(|i| analysis::number(r.get(i)).is_some())
            {
                footers.push(r.number);
            }
        }
        if !footers.is_empty() {
            let mut footers = footers.into_iter().peekable();
            self.rows.retain(|row| {
                if footers.next_if_eq(&row.number).is_none() {
                    return true;
                }
                self.subtotals.remove(&row.number);
                self.notes
                    .push(format!("Excluded totals footer at row {}.", row.number));
                false
            });
        }
    }

    // The XLSX reader can distinguish genuinely empty rows from formula rows
    // with no cached output. Keep the latter available for cell inspection.
    fn from_populated_rows(name: String, mut rows: Vec<Row>) -> Result<Self, &'static str> {
        let mut notes = Vec::new();
        let width = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        if width > MAX_COLUMNS || width.saturating_mul(rows.len()) > MAX_CELLS {
            return Err("Too many cells. Split this worksheet into smaller tables.");
        }
        // PR3's export wraps the recognized table in an extra heading row.
        let photo = photo_export(&name, &rows, width);
        let mut headers = (0..width)
            .map(|i| format!("Column {}", letter(i)))
            .collect::<Vec<_>>();
        if photo {
            rows.remove(0);
            headers[0] = "Source".into();
            headers[width - 1] = "Review".into();
        }
        let start = usize::from(photo);
        let end = width - start;
        let titles: Vec<_> = rows.drain(..title_rows(&rows, start, end, photo)).collect();
        for title in &titles {
            notes.push(format!("Treated row {} as a title.", title.number));
        }
        let is_header = rows
            .first()
            .is_some_and(|r| populated(r, start, end) > 0 && labels(r, start, end));
        let header_row = rows.first().filter(|_| is_header).map(|r| r.number);
        if is_header {
            let first = rows.remove(0);
            for (i, header) in headers.iter_mut().enumerate().take(end).skip(start) {
                let value = first.get(i).trim();
                if !value.is_empty() {
                    *header = value.chars().take(96).collect();
                }
            }
            notes.push(format!("Headings from row {}.", first.number));
            // Only remove a repeated header block at a photo boundary. Rows
            // inside a table can legitimately have the same text as its title.
            if photo {
                let mut skip = Vec::new();
                let mut index = 0;
                for group in rows.chunk_by(|a, b| a.get(0) == b.get(0)) {
                    let count = titles.len() + 1;
                    if group[0].get(0) != first.get(0)
                        && group.len() >= count
                        && titles
                            .iter()
                            .chain([&first])
                            .zip(group)
                            .all(|(top, row)| (start..end).all(|i| row.get(i) == top.get(i)))
                    {
                        skip.push(index..index + count);
                    }
                    index += group.len();
                }
                let mut removed = skip.into_iter().flatten().peekable();
                let mut index = 0;
                rows.retain(|_| {
                    let keep = removed.next_if_eq(&index).is_none();
                    index += 1;
                    keep
                });
            }
        } else if width > 0 {
            notes.push("Using column letters. The first row is included in calculations.".into());
        }
        // Duplicate headings need unambiguous names for follow-up questions.
        let labels: Vec<_> = headers.iter().map(|s| s.to_lowercase()).collect();
        for (i, header) in headers.iter_mut().enumerate() {
            if labels.iter().filter(|&v| *v == labels[i]).count() > 1 {
                *header = format!("{header} ({})", letter(i));
            }
        }
        Ok(Self {
            #[cfg(feature = "xlsx")]
            source: String::new(),
            details: Vec::new(),
            subtotals: BTreeMap::new(),
            numeric_text: Vec::new(),
            header_row,
            name,
            headers,
            rows,
            notes,
        })
    }
}
