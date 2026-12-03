//! Folder permission tokens and indexing checkpoints belong to this device only.
use crate::{SqliteMemory, error};
use pr3_memory::MemoryError;
use rusqlite::params;
use std::collections::{HashMap, HashSet};

pub struct DocumentFolder {
    pub id: i64,
    pub grant: String,
    pub label: String,
}
impl SqliteMemory {
    pub fn document_folders(&self) -> Result<Vec<DocumentFolder>, MemoryError> {
        self.conn
            .prepare("SELECT id,grant,label FROM document_folders ORDER BY id")
            .map_err(error)?
            .query_map([], |r| {
                Ok(DocumentFolder {
                    id: r.get(0)?,
                    grant: r.get(1)?,
                    label: r.get(2)?,
                })
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)
    }
    pub fn allow_document_folder(&mut self, grant: &str, label: &str) -> Result<(), MemoryError> {
        self.conn.execute("INSERT INTO document_folders(grant,label) VALUES(?1,?2) ON CONFLICT(grant) DO NOTHING", params![grant,label]).map_err(error)?;
        Ok(())
    }
    /// Stop reads, even from an in-flight scan, by deleting the grant. Keep the
    /// last indexed snapshots available for search and explicit user removal.
    pub fn forget_document_folder(&mut self, id: i64) -> Result<(), MemoryError> {
        let tx = self.conn.transaction().map_err(error)?;
        tx.execute("UPDATE documents SET manual=1 WHERE id IN (SELECT document FROM document_files WHERE folder=?1)",[id]).map_err(error)?;
        tx.execute("DELETE FROM document_folders WHERE id=?1", [id])
            .map_err(error)?;
        tx.commit().map_err(error)
    }
    pub fn folder_checkpoints(&self, folder: i64) -> Result<HashMap<String, String>, MemoryError> {
        self.conn
            .prepare("SELECT path,stamp FROM document_files WHERE folder=?1")
            .map_err(error)?
            .query_map([folder], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(error)?
            .collect::<Result<HashMap<_, _>, _>>()
            .map_err(error)
    }
    pub fn skip_folder_file(
        &mut self,
        folder: i64,
        path: &str,
        stamp: &str,
    ) -> Result<(), MemoryError> {
        self.conn.execute("INSERT INTO document_files(folder,path,stamp,document) VALUES(?1,?2,?3,NULL) ON CONFLICT(folder,path) DO UPDATE SET stamp=excluded.stamp,document=NULL",params![folder,path,stamp]).map_err(error)?;
        Ok(())
    }
    /// Only a complete walk can establish that a previously seen file is gone.
    pub fn finish_folder_scan(
        &mut self,
        folder: i64,
        missing: &HashSet<String>,
    ) -> Result<(), MemoryError> {
        let tx = self.conn.transaction().map_err(error)?;
        for path in missing {
            tx.execute(
                "DELETE FROM document_files WHERE folder=?1 AND path=?2",
                params![folder, path],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)
    }
}
