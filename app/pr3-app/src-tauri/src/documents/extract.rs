//! Parse selected bytes on-device. Only the extracted text crosses into SQLite.
use pr3_memory_sqlite::documents::MAX_DOCUMENT_BYTES;
use std::io::{Cursor, Read};
mod merged;
mod pdf_grid;

fn date_label(s: &str) -> bool {
    s.split_whitespace().any(|w| {
        ["date", "deadline", "due"]
            .iter()
            .any(|v| w.eq_ignore_ascii_case(v))
    })
}

pub(super) const MAX_FILE: usize = 64 * 1024 * 1024;

pub fn extract(name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > MAX_FILE {
        return Err("Maximum file size is 64 MiB".into());
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .unwrap_or_default();
    let text = match ext.as_str() {
        "pdf" => pdf(bytes)?,
        "docx" => docx(bytes)?,
        _ => {
            if bytes.len() > MAX_DOCUMENT_BYTES {
                return Err("Maximum extracted text is 8 MiB".into());
            }
            if bytes.contains(&0)
                || bytes.starts_with(b"PK\x03\x04")
                || bytes.starts_with(b"%PDF-")
                || bytes
                    .iter()
                    .any(|b| *b < 32 && !matches!(b, b'\t' | b'\n' | b'\r' | 12))
            {
                return Err("Unsupported binary file".into());
            }
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            let text = match std::str::from_utf8(bytes) {
                Ok(text) => text.to_owned(),
                Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
            };
            text.replace('\x0c', "\n")
        }
    };
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err("Maximum extracted text is 8 MiB".into());
    }
    if text.trim().is_empty() {
        return Err(if ext == "pdf" {
            "No selectable text in this PDF. Scan-only pages need OCR."
        } else {
            "No searchable text in this file"
        }
        .into());
    }
    Ok(text)
}

fn pdf(bytes: &[u8]) -> Result<String, String> {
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
    let mut text = String::new();
    for (page, id) in pages {
        let plain = doc
            .extract_text_with_limit(&[page], MAX_DOCUMENT_BYTES)
            .map_err(|e| format!("Could not read PDF page {page}: {e}"))?;
        let body = pdf_grid::page(&doc, id, &plain).unwrap_or(plain);
        if !text.is_empty() || page > 1 {
            text.push('\x0c');
        }
        if body.len() + text.len() > MAX_DOCUMENT_BYTES {
            return Err("Maximum extracted text is 8 MiB".into());
        }
        text.push_str(body.replace('\x0c', "\n").trim_end());
    }
    Ok(text)
}

fn docx(bytes: &[u8]) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Could not read Word file: {e}"))?;
    let body = zip
        .by_name("word/document.xml")
        .map_err(|_| "The Word document body is missing")?;
    if body.size() > MAX_FILE as u64 {
        return Err("Maximum Word document body is 64 MiB".into());
    }
    let mut xml = Vec::new();
    body.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut xml)
        .map_err(|e| e.to_string())?;
    if xml.len() > MAX_FILE {
        return Err("Maximum Word document body is 64 MiB".into());
    }
    let xml = match xml.get(..2) {
        Some([0xff, 0xfe]) | Some([0xfe, 0xff]) => {
            if xml.len() % 2 != 0 {
                return Err("Invalid UTF-16 Word body".into());
            }
            let le = xml[0] == 0xff;
            String::from_utf16(
                &xml[2..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| {
                        if le {
                            u16::from_le_bytes([b[0], b[1]])
                        } else {
                            u16::from_be_bytes([b[0], b[1]])
                        }
                    })
                    .collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?
        }
        _ => String::from_utf8(xml).map_err(|e| e.to_string())?,
    };
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            nodes_limit: 1_000_000,
            ..Default::default()
        },
    )
    .map_err(|e| format!("Invalid Word XML: {e}"))?;
    let root = doc.root_element();
    let ns = root.tag_name().namespace();
    if root.tag_name().name() != "document"
        || !matches!(
            ns,
            Some(
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
                    | "http://purl.oclc.org/ooxml/wordprocessingml/main"
            )
        )
    {
        return Err("Invalid Word document".into());
    }
    let body = root
        .children()
        .find(|n| n.has_tag_name((ns.unwrap_or(""), "body")))
        .ok_or("Word body is missing")?;
    let mut text = String::new();
    let mut consumed = 0;
    for node in body
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().namespace() == ns)
    {
        if node.range().start < consumed {
            continue;
        }
        match node.tag_name().name() {
            "tbl" => {
                if let Some(table) = merged::word_table(node, ns.unwrap_or("")) {
                    text.push_str("\n\n");
                    text.push_str(&table);
                    consumed = node.range().end;
                }
            }
            "p" if !text.is_empty() => text.push('\n'),
            "t" => text.push_str(node.text().unwrap_or("")),
            "tab" => text.push('\t'),
            "br" | "cr" => text.push('\n'),
            _ => {}
        }
        if text.len() > MAX_DOCUMENT_BYTES {
            return Err("Maximum extracted text is 8 MiB".into());
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pr3_memory_sqlite::SqliteMemory;

    #[test]
    fn merged_headers_follow_the_horizontal_spans_in_each_format() {
        let pdf = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../bench/documents/fixtures/merged-deadlines/district.pdf"
        ));
        let word = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../bench/documents/fixtures/merged-deadlines/district.docx"
        ));
        for (name, bytes, first) in [
            ("new.pdf", pdf.as_slice(), "Standard"),
            ("new.docx", word.as_slice(), "Expedited"),
        ] {
            let text = extract(name, bytes).unwrap();
            assert!(text.contains("District submission calendar"));
            assert!(
                text.contains(&format!(
                    "|Site|{first} / Filing deadline|{first} / Appeal deadline|"
                )),
                "{text}"
            );
            assert!(text.contains("|Alder Bay|2034-08-07|2034-08-14|2034-08-23|2034-08-30|"));
            assert!(text.contains("|2034-08-06||2034-08-17|"));
        }
    }

    #[test]
    fn openjarvis_document_formats_reach_native_search() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        let pdf = extract(
            "archive.PDF",
            include_bytes!("../../../test/fixtures/documents/archive.pdf"),
        )
        .unwrap();
        db.import_document("archive.PDF", &pdf).unwrap();
        let hit = db.search_documents("amber").unwrap().remove(0);
        assert_eq!(hit.page, Some(3));
        assert!(hit.text.contains("The amber seal is stored in drawer 83."));
        assert_eq!(
            db.document_passage(&hit.source).unwrap().unwrap().page,
            Some(3)
        );
        let word = extract(
            "inventory.DOCX",
            include_bytes!("../../../test/fixtures/documents/inventory.docx"),
        )
        .unwrap();
        db.import_document("inventory.DOCX", &word).unwrap();
        assert!(
            db.search_documents("کهربا").unwrap()[0]
                .text
                .contains("کهربا & amber")
        );
        assert!(db.search_documents("excluded").unwrap().is_empty());
        for (i,ext) in "txt md markdown mdx py js ts tsx jsx rs go java c cpp h hpp rb sh bash zsh lua swift kt scala cs r sql yaml yml toml json xml html css csv log custom".split_whitespace().enumerate(){
            let name=format!("test.{ext}");
            let token=format!("format{i}test");
            db.import_document(&name,&extract(&name,token.as_bytes()).unwrap()).unwrap();
            assert_eq!(db.search_documents(&token).unwrap()[0].name,name);
        }
        db.import_document("LICENSE", &extract("LICENSE", b"caf\xe9").unwrap())
            .unwrap();
        assert_eq!(db.search_documents("café").unwrap()[0].name, "LICENSE");
    }
    #[test]
    fn invalid_binary_and_mislabeled_files_are_rejected() {
        for (name, bytes) in [
            ("broken.pdf", b"ordinary text".as_slice()),
            ("broken.docx", b"ordinary text"),
            ("notes.data", b"\xff\0binary"),
            ("sheet.xlsx", b"PK\x03\x04"),
            ("empty.md", b" \n"),
        ] {
            assert!(extract(name, bytes).is_err(), "{name}");
        }
    }
}
