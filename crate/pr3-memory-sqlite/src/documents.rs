//! Device-local text snapshots with immutable passage IDs and local folder grants.
use crate::{SqliteMemory, error};
use pr3_memory::MemoryError;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_SELECTED_DOCUMENTS: usize = 12;

pub const MAX_DOCUMENT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_LIBRARY_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_DOCUMENTS: usize = 2000;
/// The error once either library limit is reached. A folder scan looks for it to try
/// again after clearing old copies.
pub const LIBRARY_FULL: &str =
    "Document library is full (2,000 snapshots / 128 MiB). Remove old snapshots first.";
/// Neither imported by the user nor the current copy of a file in an allowed folder.
const ARCHIVED: &str =
    "manual=0 AND NOT EXISTS(SELECT 1 FROM document_files WHERE document=documents.id)";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Document {
    pub id: i64,
    pub name: String,
    pub bytes: usize,
    pub archived: bool,
    pub has_fingerprint: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Passage {
    pub source: String,
    pub document: i64,
    pub name: String,
    pub page: Option<u32>,
    pub first_line: usize,
    pub last_line: usize,
    pub text: String,
}

pub struct DocumentOpening {
    pub passage: Passage,
    pub file_sha256: Option<[u8; 32]>,
}

impl SqliteMemory {
    /// Reuse an immutable manual snapshot only when it still exists and the
    /// selected file matches exactly. A folder grant alone is not a manual import.
    pub fn manual_snapshot(
        &self,
        id: i64,
        name: &str,
        digest: &[u8; 32],
    ) -> Result<Option<Document>, MemoryError> {
        self.conn
            .query_row(
                "SELECT octet_length(text) FROM documents
             WHERE id=?1 AND name=?2 AND file_sha256=?3 AND manual=1",
                params![id, name, digest],
                |row| {
                    Ok(Document {
                        id,
                        name: name.to_owned(),
                        bytes: row.get::<_, u32>(0)? as usize,
                        archived: false,
                        has_fingerprint: true,
                    })
                },
            )
            .optional()
            .map_err(error)
    }

    pub fn documents(&self) -> Result<Vec<Document>, MemoryError> {
        self.matching_file_rows("", &[])
    }

    /// Match literal filename text and include the snapshots found by passage search.
    pub fn matching_file_rows(
        &self,
        name: &str,
        passage_ids: &[i64],
    ) -> Result<Vec<Document>, MemoryError> {
        let ids = serde_json::to_string(passage_ids).map_err(|e| MemoryError(e.to_string()))?;
        self.conn
            .prepare(&format!("SELECT id,name,octet_length(text), ({ARCHIVED}),file_sha256 IS NOT NULL FROM documents
                WHERE instr(lower(name), lower(?1)) > 0 OR id IN (SELECT value FROM json_each(?2))
                ORDER BY id DESC"))
            .map_err(error)?
            .query_map(params![name, ids], |r| {
                Ok(Document {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    bytes: r.get::<_, u32>(2)? as usize,
                    archived: r.get(3)?,
                    has_fingerprint: r.get(4)?,
                })
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)
    }
    pub fn import_document(&mut self, name: &str, text: &str) -> Result<Document, MemoryError> {
        self.index_snapshot(name, text, None)
    }
    /// The parser separates physical PDF pages with form feeds, including blank pages.
    /// A folder snapshot and its scan checkpoint commit together.
    pub fn index_snapshot(
        &mut self,
        name: &str,
        text: &str,
        file: Option<(i64, &str, &str)>,
    ) -> Result<Document, MemoryError> {
        self.store_snapshot(name, text, file, None)
    }

    /// The digest covers the original file, before PDF extraction or newline normalization.
    pub fn index_file_snapshot(
        &mut self,
        name: &str,
        text: &str,
        bytes: &[u8],
        file: Option<(i64, &str, &str)>,
    ) -> Result<Document, MemoryError> {
        self.store_snapshot(name, text, file, Some(Sha256::digest(bytes).into()))
    }

    fn store_snapshot(
        &mut self,
        name: &str,
        text: &str,
        file: Option<(i64, &str, &str)>,
        hash: Option<[u8; 32]>,
    ) -> Result<Document, MemoryError> {
        let pdf = name.to_ascii_lowercase().ends_with(".pdf");
        let invalid = |message: &str| MemoryError(message.into());
        if name.is_empty()
            || name.len() > 200
            || name
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        {
            return Err(invalid(
                "Use a filename without folders or control characters",
            ));
        }
        if text.trim().is_empty()
            || text.len() > MAX_DOCUMENT_BYTES
            || text.chars().any(|c| {
                c.is_control() && !matches!(c, '\n' | '\r' | '\t') && !(pdf && c == '\x0c')
            })
        {
            return Err(invalid(
                "Document must be nonempty UTF-8 text, at most 8 MiB, without binary data",
            ));
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let tx = self.conn.transaction().map_err(error)?;
        let existing: Option<i64> = tx
            .query_row(
                "SELECT id FROM documents WHERE name=?1 AND file_sha256 IS ?3 AND text=?2",
                params![name, text, hash],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        let id = if let Some(id) = existing {
            if file.is_none() {
                tx.execute("UPDATE documents SET manual=1 WHERE id=?1", [id])
                    .map_err(error)?;
            }
            id
        } else {
            let (count, bytes): (i64, i64) = tx
                .query_row(
                    "SELECT count(*),coalesce(sum(octet_length(text)),0) FROM documents",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(error)?;
            if count >= MAX_DOCUMENTS as i64 || bytes + text.len() as i64 > MAX_LIBRARY_BYTES as i64
            {
                return Err(invalid(LIBRARY_FULL));
            }
            tx.execute(
                "INSERT INTO documents(name,text,manual,file_sha256) VALUES(?1,?2,?3,?4)",
                params![name, text, file.is_none(), hash],
            )
            .map_err(error)?;
            let id = tx.last_insert_rowid();
            let mut ordinal = 0;
            // Line ranges stay exact, including Unicode and very long lines.
            for (page, body) in text.split('\x0c').enumerate() {
                let mut chunk = String::new();
                let mut first = 1;
                let mut last = 1;
                let mut put = |body: &str, start: usize, end: usize| -> Result<(), MemoryError> {
                    if body.trim().is_empty() {
                        return Ok(());
                    }
                    ordinal += 1;
                    tx.execute("INSERT INTO document_passages(document,ordinal,first_line,last_line,text,page) VALUES(?1,?2,?3,?4,?5,?6)",params![id,ordinal,start as i64,end as i64,body,pdf.then_some(page as i64 + 1)]).map_err(error)?;
                    Ok(())
                };
                for (offset, line) in body.split('\n').enumerate() {
                    let number = offset + 1;
                    if !chunk.is_empty() && (line.is_empty() || chunk.len() + line.len() > 1600) {
                        put(&chunk, first, last)?;
                        chunk.clear();
                    }
                    let mut segment = String::new();
                    for ch in line.chars() {
                        if segment.len() + ch.len_utf8() > 1600 {
                            put(&segment, number, number)?;
                            segment.clear();
                        }
                        segment.push(ch);
                    }
                    if !segment.is_empty() {
                        if chunk.is_empty() {
                            first = number;
                        } else {
                            chunk.push('\n');
                        }
                        chunk.push_str(&segment);
                        last = number;
                    }
                }
                put(&chunk, first, last)?;
            }
            id
        };
        if let Some((folder, path, stamp)) = file {
            tx.execute("INSERT INTO document_files(folder,path,stamp,document) VALUES(?1,?2,?3,?4) ON CONFLICT(folder,path) DO UPDATE SET stamp=excluded.stamp,document=excluded.document",params![folder,path,stamp,id]).map_err(error)?;
        }
        tx.commit().map_err(error)?;
        Ok(Document {
            id,
            name: name.into(),
            bytes: text.len(),
            archived: false,
            has_fingerprint: hash.is_some(),
        })
    }
    /// Bounded previews for an isolated folder index. Give each file a turn
    /// before taking further passages from a long file.
    pub fn folder_passages(
        &self,
        folder: i64,
        limit: u32,
    ) -> Result<Vec<(String, Passage)>, MemoryError> {
        self.conn
            .prepare(
                "SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page,f.path
            FROM document_files f JOIN documents d ON d.id=f.document
            JOIN document_passages p ON p.document=d.id WHERE f.folder=?1
            ORDER BY p.ordinal,f.path LIMIT ?2",
            )
            .map_err(error)?
            .query_map(params![folder, limit], |r| Ok((r.get(7)?, passage_row(r)?)))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)
    }

    pub fn search_documents(&self, query: &str) -> Result<Vec<Passage>, MemoryError> {
        self.search_documents_in(query, &[])
    }

    pub fn search_documents_in(
        &self,
        query: &str,
        ids: &[i64],
    ) -> Result<Vec<Passage>, MemoryError> {
        if query.len() > 512 {
            return Err(MemoryError("Search is limited to 512 bytes".into()));
        }
        // Treat FTS syntax as data, never an expression supplied by a model/user.
        let expression = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .take(24)
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(" OR ");
        self.document_matches(expression, ids)
    }

    /// A follow-up can refer to prose anywhere in the selected files, even
    /// when no layout hints exist. Never widen an absent selection to all files.
    pub fn search_selected_content(
        &self,
        query: &str,
        ids: &[i64],
    ) -> Result<Vec<Passage>, MemoryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        if query.len() > 512 {
            return Err(MemoryError("Search is limited to 512 bytes".into()));
        }
        let expression = pr3_memory::retrieval::document_terms(query)
            .into_iter()
            .map(|(term, prefix)| {
                if prefix {
                    format!("\"{term}\"*")
                } else {
                    format!("\"{term}\"")
                }
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        self.document_matches(expression, ids)
    }

    fn document_matches(
        &self,
        expression: String,
        ids: &[i64],
    ) -> Result<Vec<Passage>, MemoryError> {
        let selection = selection_json(ids)?;
        if !ids.is_empty() {
            self.check_active_ids(ids, &selection)?;
        }
        if expression.is_empty() {
            return Ok(Vec::new());
        }
        self.conn.prepare("SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page FROM document_fts f JOIN document_passages p ON p.id=f.rowid JOIN documents d ON d.id=p.document WHERE document_fts MATCH ?1 AND (?2='[]' OR d.id IN (SELECT value FROM json_each(?2))) AND (d.manual OR EXISTS(SELECT 1 FROM document_files WHERE document=d.id)) ORDER BY bm25(document_fts),p.document,p.ordinal LIMIT 5").map_err(error)?
            .query_map(params![expression, selection], passage_row).map_err(error)?.collect::<Result<Vec<_>,_>>().map_err(error)
    }
    /// Fetch only the first passage of each live snapshot. One extra row detects overflow.
    pub fn document_openings(&self, ids: &[i64]) -> Result<Vec<DocumentOpening>, MemoryError> {
        let selection = selection_json(ids)?;
        // Two fixed predicates let SQLite seek directly by row ID for a selection.
        // An OR with the all-files case forces a scan even for a single selected file.
        let filter = if ids.is_empty() {
            "1"
        } else {
            "d.id IN (SELECT value FROM json_each(?1))"
        };
        let sql = format!("SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page,d.file_sha256
            FROM documents d JOIN document_passages p ON p.document=d.id AND p.ordinal=1
            WHERE {filter}
            AND (d.manual OR EXISTS(SELECT 1 FROM document_files WHERE document=d.id))
            ORDER BY d.id LIMIT ?2");
        let rows = self
            .conn
            .prepare_cached(&sql)
            .map_err(error)?
            .query_map(params![selection, MAX_SELECTED_DOCUMENTS as i64 + 1], |r| {
                Ok(DocumentOpening {
                    passage: passage_row(r)?,
                    file_sha256: r.get(7)?,
                })
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        if !ids.is_empty() && rows.len() != ids.len() {
            return Err(MemoryError(
                "A selected document is no longer available. Select the files again in Documents."
                    .into(),
            ));
        }
        Ok(rows)
    }

    /// Bounded layout evidence supplements keyword search for selected PDFs.
    /// Only current snapshots qualify. Never scan the entire library for a typo.
    pub fn selected_pdf_passages(&self, ids: &[i64]) -> Result<Vec<Passage>, MemoryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let selection = selection_json(ids)?;
        self.check_active_ids(ids, &selection)?;
        self.conn
            .prepare_cached(
                "SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page
             FROM documents d JOIN document_passages p ON p.document=d.id
             WHERE d.id IN (SELECT value FROM json_each(?1))
             AND p.page IS NOT NULL AND p.ordinal <= 64
             ORDER BY p.ordinal, p.document LIMIT 96",
            )
            .map_err(error)?
            .query_map([selection], passage_row)
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)
    }

    /// The first passages of one physical PDF page, or the opening of a text document.
    pub fn opening_passages(
        &self,
        id: i64,
        page: Option<u32>,
    ) -> Result<Vec<Passage>, MemoryError> {
        let selection = selection_json(&[id])?;
        self.check_active_ids(&[id], &selection)?;
        self.conn
            .prepare_cached(
                "SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page
            FROM document_passages p JOIN documents d ON d.id=p.document
            WHERE p.document=?1 AND p.page IS ?2 ORDER BY p.ordinal LIMIT 3",
            )
            .map_err(error)?
            .query_map(params![id, page], passage_row)
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)
    }

    fn check_active_ids(&self, ids: &[i64], selection: &str) -> Result<(), MemoryError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT count(*) FROM documents d WHERE d.id IN (SELECT value FROM json_each(?1))
            AND (d.manual OR EXISTS(SELECT 1 FROM document_files WHERE document=d.id))",
                [selection],
                |r| r.get(0),
            )
            .map_err(error)?;
        if count != ids.len() as i64 {
            return Err(MemoryError(
                "A selected document is no longer available. Select the files again in Documents."
                    .into(),
            ));
        }
        Ok(())
    }

    pub fn same_extracted_text(&self, left: i64, right: i64) -> Result<bool, MemoryError> {
        self.conn
            .query_row(
                "SELECT a.text=b.text FROM documents a, documents b WHERE a.id=?1 AND b.id=?2",
                [left, right],
                |r| r.get(0),
            )
            .map_err(error)
    }
    /// Reconnect a retrieved row to nearby headings without crossing a page or snapshot.
    pub fn preceding_passages(&self, hit: &Passage) -> Result<Vec<Passage>, MemoryError> {
        let ordinal = hit
            .source
            .split(':')
            .nth(2)
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(|| MemoryError("Invalid passage reference".into()))?;
        self.conn.prepare("SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page
            FROM document_passages p JOIN documents d ON d.id=p.document
            WHERE p.document=?1 AND p.ordinal BETWEEN ?2-12 AND ?2 AND p.page IS ?3 ORDER BY p.ordinal")
            .map_err(error)?.query_map(params![hit.document, ordinal, hit.page], passage_row)
            .map_err(error)?.collect::<Result<Vec<_>, _>>().map_err(error)
    }
    pub fn document_passage(&self, source: &str) -> Result<Option<Passage>, MemoryError> {
        let parts: Vec<_> = source.split(':').collect();
        if parts.len() != 4 || parts[0] != "document" {
            return Ok(None);
        }
        let (Ok(id), Ok(ordinal)) = (parts[1].parse::<i64>(), parts[2].parse::<i64>()) else {
            return Ok(None);
        };
        self.conn.query_row("SELECT p.document,p.ordinal,d.name,p.first_line,p.last_line,p.text,p.page FROM document_passages p JOIN documents d ON d.id=p.document WHERE p.document=?1 AND p.ordinal=?2",params![id,ordinal],passage_row).optional().map(|passage| passage.filter(|p| p.source == source)).map_err(error)
    }
    /// Folder copies replaced by a newer one, or whose file is gone, that no saved
    /// research uses. Searches leave them out, so only a citation can still open one.
    pub fn archived_documents(&self) -> Result<Vec<i64>, MemoryError> {
        self.conn
            .prepare(&format!(
                "SELECT id FROM documents WHERE {ARCHIVED}
                 AND NOT EXISTS(SELECT 1 FROM research_sources WHERE document=documents.id)
                 ORDER BY id"
            ))
            .map_err(error)?
            .query_map([], |r| r.get(0))
            .map_err(error)?
            .collect::<Result<_, _>>()
            .map_err(error)
    }
    /// Removes a copy only while it is still archived: the user may have imported the
    /// same file since [`Self::archived_documents`] listed it.
    pub fn remove_archived_document(&mut self, id: i64) -> Result<bool, MemoryError> {
        self.conn
            .execute(
                &format!("DELETE FROM documents WHERE id=?1 AND {ARCHIVED}"),
                [id],
            )
            .map(|n| n > 0)
            .map_err(error)
    }
    pub fn remove_document(&mut self, id: i64) -> Result<bool, MemoryError> {
        self.conn
            .execute("DELETE FROM documents WHERE id=?1", [id])
            .map(|n| n > 0)
            .map_err(error)
    }
}
fn selection_json(ids: &[i64]) -> Result<String, MemoryError> {
    validate_document_ids(ids)?;
    serde_json::to_string(ids).map_err(|e| MemoryError(e.to_string()))
}
pub fn validate_document_ids(ids: &[i64]) -> Result<(), MemoryError> {
    if ids.len() > MAX_SELECTED_DOCUMENTS
        || ids
            .iter()
            .enumerate()
            .any(|(i, id)| *id <= 0 || ids[..i].contains(id))
    {
        return Err(MemoryError(format!(
            "Select up to {MAX_SELECTED_DOCUMENTS} distinct documents."
        )));
    }
    Ok(())
}
fn passage_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Passage> {
    let document: i64 = r.get(0)?;
    let ordinal: i64 = r.get(1)?;
    let name: String = r.get(2)?;
    let text: String = r.get(5)?;
    let digest = pr3_core::trusted::Hash::of(&[name.as_bytes(), text.as_bytes()]).to_hex();
    Ok(Passage {
        source: format!("document:{document}:{ordinal}:{}", &digest[..32]),
        document,
        name,
        page: r.get(6)?,
        first_line: r.get::<_, u32>(3)? as usize,
        last_line: r.get::<_, u32>(4)? as usize,
        text,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reuse_needs_the_same_live_snapshot_and_file() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        let doc = db
            .index_file_snapshot("a.pdf", "body", b"one", None)
            .unwrap();
        let hash = Sha256::digest(b"one").into();
        assert_eq!(
            db.manual_snapshot(doc.id, "a.pdf", &hash)
                .unwrap()
                .unwrap()
                .bytes,
            4
        );
        assert!(
            db.manual_snapshot(doc.id, "b.pdf", &hash)
                .unwrap()
                .is_none()
        );
        assert!(
            db.manual_snapshot(doc.id, "a.pdf", &[0; 32])
                .unwrap()
                .is_none()
        );
        db.remove_document(doc.id).unwrap();
        assert!(
            db.manual_snapshot(doc.id, "a.pdf", &hash)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn legacy_openings_and_original_file_identity_survive_migration_and_restart() {
        let path =
            std::env::temp_dir().join(format!("pr3-legacy-document-{}.sqlite", std::process::id()));
        let old = rusqlite::Connection::open(&path).unwrap();
        for migration in &crate::MIGRATIONS[..12] {
            old.execute_batch(migration).unwrap();
        }
        old.pragma_update(None, "user_version", 12).unwrap();
        old.execute(
            "INSERT INTO documents(id,name,text) VALUES(1,'form.pdf','Dispute form')",
            [],
        )
        .unwrap();
        old.execute("INSERT INTO document_passages(document,ordinal,first_line,last_line,text,page) VALUES(1,1,1,1,'Dispute form',1)", []).unwrap();
        drop(old);
        let mut db = SqliteMemory::open(&path).unwrap();
        assert!(db.document_openings(&[1]).unwrap()[0].file_sha256.is_none());
        let a = db
            .index_file_snapshot("form.pdf", "Dispute form", b"abc", None)
            .unwrap();
        assert_ne!(a.id, 1);
        assert_eq!(
            a.id,
            db.index_file_snapshot("form.pdf", "Dispute form", b"abc", None)
                .unwrap()
                .id
        );
        let b = db
            .index_file_snapshot("form.pdf", "Dispute form", b"abd", None)
            .unwrap();
        assert_ne!(a.id, b.id);
        drop(db);
        let mut db = SqliteMemory::open(&path).unwrap();
        let docs = db.document_openings(&[a.id, b.id]).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(b"abc")),
            docs[0]
                .file_sha256
                .unwrap()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        assert_ne!(docs[0].file_sha256, docs[1].file_sha256);
        assert!(db.same_extracted_text(a.id, b.id).unwrap());
        assert_eq!(
            db.search_documents_in("Dispute", &[b.id]).unwrap()[0].document,
            b.id
        );
        db.remove_document(b.id).unwrap();
        assert!(db.search_documents_in("Dispute", &[a.id, b.id]).is_err());
        assert!(db.document_openings(&[a.id, b.id]).is_err());
        assert!(db.document_openings(&[1, 1]).is_err());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn search_quotes_unicode_and_deletion_survive_restart() {
        let dir = std::env::temp_dir().join(format!("pr3-docs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.sqlite");
        let mut db = SqliteMemory::open(&path).unwrap();
        let d = db
            .import_document(
                "permit.md",
                "# Permit\n\nThe new code is AZ-711.\nموعد التسليم الخميس",
            )
            .unwrap();
        assert_eq!(
            db.import_document(
                "permit.md",
                "# Permit\n\nThe new code is AZ-711.\nموعد التسليم الخميس"
            )
            .unwrap()
            .id,
            d.id
        );
        let hit = db.search_documents("AZ-711").unwrap().remove(0);
        assert_eq!(hit.first_line, 3);
        assert_eq!(hit.last_line, 4);
        assert_eq!(db.search_documents("الخميس").unwrap().len(), 1);
        assert!(db.search_documents("\" OR * NEAR(").is_ok());
        drop(db);
        let mut db = SqliteMemory::open(&path).unwrap();
        assert_eq!(
            db.document_passage(&hit.source).unwrap().unwrap().text,
            hit.text
        );
        assert!(db.remove_document(d.id).unwrap());
        drop(db);
        let mut db = SqliteMemory::open(&path).unwrap();
        assert!(db.search_documents("AZ-711").unwrap().is_empty());
        assert!(db.document_passage(&hit.source).unwrap().is_none());
        let new = db
            .import_document("permit.md", "Replacement code CT-992.")
            .unwrap();
        assert!(new.id > d.id);
        assert!(db.document_passage(&hit.source).unwrap().is_none());
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn source_ids_cannot_resolve_to_another_devices_document_with_the_same_row_id() {
        let mut a = SqliteMemory::open_in_memory().unwrap();
        let mut b = SqliteMemory::open_in_memory().unwrap();
        a.import_document("notice.txt", "The code is AA-111.")
            .unwrap();
        b.import_document("notice.txt", "The code is BB-222.")
            .unwrap();
        let source = a.search_documents("code").unwrap().remove(0).source;
        assert!(b.document_passage(&source).unwrap().is_none());
        assert!(a.document_passage("document:1:1").unwrap().is_none());
    }

    #[test]
    fn bounds_and_line_ranges_do_not_split_utf8_or_accept_paths() {
        let mut db = SqliteMemory::open_in_memory().unwrap();
        for (name, text) in [
            ("../secret.txt", "hello"),
            ("a.txt", "bad\x0cpage"),
            ("a.md", "a\0b"),
            ("a.md", ""),
        ] {
            assert!(db.import_document(name, text).is_err());
        }
        assert!(
            db.import_document("a.txt", &"a".repeat(MAX_DOCUMENT_BYTES + 1))
                .is_err()
        );
        db.import_document("long.txt", &format!("{}\nLAST", "🦀".repeat(2000)))
            .unwrap();
        let hit = db.search_documents("LAST").unwrap().remove(0);
        assert!(hit.text.ends_with("LAST"));
        assert_eq!(hit.last_line, 2);
    }
}
