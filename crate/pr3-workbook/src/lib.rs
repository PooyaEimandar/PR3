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
        if self.rows.len() > 1
            && self.rows.last().is_some_and(|r| {
                (self.subtotals.len() < 2 || !self.subtotals.contains_key(&r.number))
                    && matches!(
                        r.get(start).trim().to_ascii_lowercase().as_str(),
                        "total" | "grand total" | "subtotal"
                    )
                    && (start + 1..end).any(|i| analysis::number(r.get(i)).is_some())
            })
            && let Some(footer) = self.rows.pop()
        {
            self.subtotals.remove(&footer.number);
            self.notes
                .push(format!("Excluded totals footer at row {}.", footer.number));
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
        let populated = |r: &Row| {
            (start..end)
                .filter(|&i| !r.get(i).trim().is_empty())
                .count()
        };
        if !photo
            && rows.len() >= 3
            && populated(&rows[0]) == 1
            && populated(&rows[1]) >= 2
            && (0..end).all(|i| analysis::number(rows[1].get(i)).is_none())
        {
            notes.push(format!("Treated row {} as a title.", rows[0].number));
            rows.remove(0);
        }
        let is_header = rows.first().is_some_and(|r| {
            populated(r) > 0
                && (start..end).all(|i| {
                    let value = r.get(i).trim();
                    value.is_empty()
                        || (analysis::number(value).is_none()
                            && !value.starts_with(|c: char| c.is_ascii_digit()))
                })
        });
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
            if photo {
                rows.retain(|r| !(start..end).all(|i| r.get(i) == first.get(i)));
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
