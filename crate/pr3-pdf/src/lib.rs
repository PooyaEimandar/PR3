//! Offline PDF reader shared by native, headless and browser hosts.
#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_macros))]

use hayro::{hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE};
use pr3_photos::{MAX_EDGE, MAX_PIXELS, Scanner};

mod fields;
mod pdf_grid;
pub use fields::FieldQuery;
pub use pdf_grid::merged_table;

pub const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
const MAX_SCANS: usize = 64;

#[derive(Debug, serde::Serialize)]
pub struct Document {
    /// One entry per physical page, including empty pages.
    pub pages: Vec<String>,
    /// One-based page numbers where OCR contributed text.
    pub ocr_pages: Vec<u32>,
}

/// Use the text layer where possible. Render visible pages, never raw image
/// objects (which can be clipped, masked, tiled or rotated). The callback runs
/// before each scan and may stop the import without returning partial results.
pub fn read(
    bytes: &[u8],
    mut before_scan: impl FnMut(u32, u32) -> Result<(), String>,
) -> Result<Document, String> {
    let mut reader = Reader::new(bytes)?;
    while let Some(page) = reader.next_scan() {
        before_scan(page, reader.page_count())?;
        reader.scan_next()?;
    }
    reader.finish()
}

/// Separate preparation from recognition so a browser worker can yield for
/// cancellation between pages, even without shared memory or network access.
pub struct Reader {
    result: Document,
    pending: std::collections::VecDeque<u32>,
    length: usize,
    pdf: Option<Pdf>,
    scanner: Option<Scanner>,
}

impl Reader {
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_FILE {
            return Err("Maximum file size is 64 MiB".into());
        }
        let doc = lopdf::Document::load_mem_with_options(
            bytes,
            lopdf::LoadOptions::with_max_decompressed_size(MAX_FILE),
        )
        .map_err(|e| format!("Could not read PDF: {e}"))?;
        if doc.is_encrypted() {
            return Err("Unlock the PDF before importing it".into());
        }
        let pages = doc.get_pages();
        if pages.len() > 4096 {
            return Err("Maximum PDF length is 4,096 pages".into());
        }
        let total = pages.len();
        let mut result = Document {
            pages: Vec::with_capacity(total),
            ocr_pages: Vec::new(),
        };
        let mut pending = std::collections::VecDeque::new();
        let mut length = total.saturating_sub(1); // form feeds in the native index
        for (page, id) in pages {
            let plain = doc
                .extract_text_with_limit(&[page], MAX_DOCUMENT_BYTES)
                .map_err(|e| format!("Could not read PDF page {page}: {e}"))?;
            let body = pdf_grid::page(&doc, id, &plain).unwrap_or(plain);
            // A small selectable header or page number can overlay a scanned sheet.
            let sparse = body.split_whitespace().take(32).count() < 32;
            let has_content = doc.get_dictionary(id).is_ok_and(|d| d.has(b"Contents"));
            if sparse
                && has_content
                && (body.trim().is_empty()
                    || doc.get_page_images(id).is_ok_and(|images| {
                        images
                            .iter()
                            .any(|im| im.width.saturating_mul(im.height) >= 250_000)
                    }))
            {
                pending.push_back(page);
                if pending.len() > MAX_SCANS {
                    return Err(format!(
                        "Split this PDF into files of at most {MAX_SCANS} scanned pages."
                    ));
                }
            }
            length += body.len();
            if length > MAX_DOCUMENT_BYTES {
                return Err("Maximum extracted text is 8 MiB".into());
            }
            result.pages.push(body.trim_end().replace('\x0c', "\n"));
        }
        let pdf = if pending.is_empty() {
            None
        } else {
            check_images(&doc)?;
            drop(doc);
            let pdf = Pdf::new(bytes.to_vec()).map_err(|_| "Could not render this PDF")?;
            if pdf.pages().len() != total {
                return Err("Could not match scanned pages to PDF page numbers".into());
            }
            Some(pdf)
        };
        Ok(Self {
            result,
            pending,
            length,
            pdf,
            scanner: None,
        })
    }

    pub fn page_count(&self) -> u32 {
        self.result.pages.len() as u32
    }
    pub fn next_scan(&self) -> Option<u32> {
        self.pending.front().copied()
    }

    pub fn scan_next(&mut self) -> Result<(), String> {
        let scanner = match self.scanner.take() {
            Some(scanner) => scanner,
            None => Scanner::new()?,
        };
        let result = self.scan_next_with(|gray, w, h| scanner.text(gray, w, h));
        self.scanner = Some(scanner);
        result
    }

    /// Run the same bounded render and merge when the host keeps the networks
    /// in a separate worker module. Only a complete scan advances the reader.
    pub fn scan_next_with(
        &mut self,
        recognize: impl FnOnce(&[u8], u32, u32) -> Result<String, String>,
    ) -> Result<(), String> {
        let page = self.next_scan().ok_or("No pending pages")?;
        let pdf = self.pdf.as_ref().ok_or("Missing PDF renderer")?;
        let text = scan(pdf, page, recognize)
            .map_err(|e| format!("Could not scan PDF page {page}: {e}"))?;
        let body = &mut self.result.pages[page as usize - 1];
        let existing = body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let mut added = false;
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            if !existing.contains(&line.to_lowercase()) {
                self.length += line.len() + usize::from(!body.is_empty());
                if self.length > MAX_DOCUMENT_BYTES {
                    return Err("Maximum extracted text is 8 MiB".into());
                }
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(line);
                added = true;
            }
        }
        if added {
            self.result.ocr_pages.push(page);
        }
        self.pending.pop_front();
        Ok(())
    }

    pub fn finish(self) -> Result<Document, String> {
        if !self.pending.is_empty() {
            return Err("PDF import incomplete".into());
        }
        if self.result.pages.iter().all(|s| s.trim().is_empty()) {
            return Err("No readable text found in this PDF, including after offline OCR.".into());
        }
        Ok(self.result)
    }
}

// Bound source bitmaps separately from the output raster. Large compressed
// images can require far more memory to decode than the final page.
fn check_images(doc: &lopdf::Document) -> Result<(), String> {
    for object in doc.objects.values() {
        let Ok(stream) = object.as_stream() else {
            continue;
        };
        let dict = &stream.dict;
        if !dict
            .get(b"Subtype")
            .and_then(lopdf::Object::as_name)
            .is_ok_and(|s| s == b"Image")
        {
            continue;
        }
        let size = |key| {
            dict.get(key)
                .and_then(|obj| doc.dereference(obj))
                .and_then(|(_, obj)| obj.as_i64())
                .unwrap_or(0)
        };
        let (w, h) = (size(b"Width"), size(b"Height"));
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || w * h > 24_000_000 {
            return Err("PDF contains an invalid image or one over 24 megapixels.".into());
        }
    }
    Ok(())
}

fn scan(
    pdf: &Pdf,
    number: u32,
    recognize: impl FnOnce(&[u8], u32, u32) -> Result<String, String>,
) -> Result<String, String> {
    let page = &pdf.pages()[number as usize - 1];
    let (w, h) = page.render_dimensions();
    let scale = (MAX_EDGE as f32 / w.max(h))
        .min((MAX_PIXELS as f32 / (w * h)).sqrt())
        .min(4.);
    if !w.is_finite() || !h.is_finite() || w.min(h) * scale < 8. || scale <= 0. {
        return Err("Invalid page dimensions".into());
    }
    let pixmap = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );
    let (width, height) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let gray: Vec<_> = pixmap
        .data()
        .iter()
        .map(|p| ((77 * u32::from(p.r) + 150 * u32::from(p.g) + 29 * u32::from(p.b)) >> 8) as u8)
        .collect();
    drop(pixmap);
    if gray.iter().all(|p| *p == gray[0]) {
        return Ok(String::new());
    }
    recognize(&gray, width, height)
}
