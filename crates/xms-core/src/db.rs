use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::extract::ocr::OcrConfig;
use crate::model::{Document, Source};

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS sources (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    extensions TEXT NOT NULL,
    -- 1 while the folder is being removed: hidden everywhere, rows purged in the background
    removing INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS documents (
    id INTEGER PRIMARY KEY,
    source_id INTEGER NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
    path TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL,
    ext TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    hash TEXT NOT NULL,
    title TEXT,
    author TEXT,
    created TEXT,
    modified TEXT,
    pages INTEGER,
    status TEXT NOT NULL,
    error TEXT,
    indexed_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_documents_source ON documents(source_id);
CREATE INDEX IF NOT EXISTS idx_documents_hash ON documents(hash);

CREATE TABLE IF NOT EXISTS tags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color TEXT
);

CREATE TABLE IF NOT EXISTS document_tags (
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);

-- When a document was last looked at (selected or opened), for the "recently accessed" view.
CREATE TABLE IF NOT EXISTS recent_access (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    accessed_at INTEGER NOT NULL
);

-- User settings kept with the library (key -> JSON value), such as the extra font folders.
-- Questions asked in Q&A with their answers, and the searches typed.
CREATE TABLE IF NOT EXISTS ask_history (
    id INTEGER PRIMARY KEY,
    question TEXT NOT NULL,
    answer TEXT NOT NULL,
    passages TEXT NOT NULL,
    backend TEXT NOT NULL DEFAULT 'local',
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS search_history (
    query TEXT PRIMARY KEY,
    last_at INTEGER NOT NULL,
    uses INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Copies handed out with a forensic watermark: the ID in the picture of a copy, and who it went to.
CREATE TABLE IF NOT EXISTS deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    document TEXT NOT NULL,
    recipient TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT '',
    output TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    algo INTEGER NOT NULL DEFAULT 1,
    strength REAL NOT NULL DEFAULT 0
);

-- Small PNG preview per document (first page/slide), generated at scan time.
CREATE TABLE IF NOT EXISTS thumbnails (
    document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    png BLOB NOT NULL
);

-- rowid == documents.id. Trigram tokenizer gives substring matching that also works
-- for CJK text (which has no word boundaries). Queries with terms shorter than 3
-- characters fall back to LIKE (see search.rs).
CREATE VIRTUAL TABLE IF NOT EXISTS doc_fts USING fts5(
    name, content, tokenize = 'trigram'
);

-- The text of each document cut into chunks of a few sentences (see chunks.rs); `vec` is the chunk's
-- embedding, made by `model`, once there is one. They go with their document (ON DELETE CASCADE).
CREATE TABLE IF NOT EXISTS chunks (
    id INTEGER PRIMARY KEY,
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page INTEGER,
    seq INTEGER NOT NULL,
    text TEXT NOT NULL,
    model TEXT,
    vec BLOB
);
CREATE INDEX IF NOT EXISTS idx_chunks_document ON chunks(document_id);
"#;

/// SQL condition (for a query aliasing documents as `d`) that hides documents of folders being removed.
pub(crate) const VISIBLE: &str = "EXISTS (SELECT 1 FROM sources s WHERE s.id = d.source_id AND s.removing = 0)";

pub(crate) const DOC_COLS: &str = "d.id, d.source_id, d.path, d.name, d.ext, d.size, d.mtime, \
     d.hash, d.title, d.author, d.created, d.modified, d.pages, d.status, d.error, d.indexed_at";

pub(crate) fn row_to_doc(row: &Row) -> rusqlite::Result<Document> {
    Ok(Document {
        id: row.get(0)?,
        source_id: row.get(1)?,
        path: row.get(2)?,
        name: row.get(3)?,
        ext: row.get(4)?,
        size: row.get(5)?,
        mtime: row.get(6)?,
        hash: row.get(7)?,
        title: row.get(8)?,
        author: row.get(9)?,
        created: row.get(10)?,
        modified: row.get(11)?,
        pages: row.get(12)?,
        status: row.get(13)?,
        error: row.get(14)?,
        indexed_at: row.get(15)?,
        tags: Vec::new(),
    })
}

/// A local document library: one SQLite file holding sources, documents,
/// extracted text (FTS) and tags. Everything runs offline.
pub struct Library {
    pub(crate) conn: Connection,
    pub(crate) ocr: OcrConfig,
    /// When set to true, a running scan stops as soon as it can (see [`Library::set_cancel_flag`]).
    pub(crate) cancel: Arc<AtomicBool>,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // Several connections (UI commands, scanner, watcher) share the file; wait for a
        // competing writer instead of failing at once with "database is locked".
        conn.busy_timeout(Duration::from_secs(30))?;
        conn.execute_batch(SCHEMA)?;
        // databases created before the `removing` column existed
        let has_removing: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('sources') WHERE name = 'removing'")?
            .exists([])?;
        if !has_removing {
            conn.execute_batch("ALTER TABLE sources ADD COLUMN removing INTEGER NOT NULL DEFAULT 0")?;
        }
        // deliveries made before the algorithm version and strength were recorded
        let has_algo: bool = conn.prepare("SELECT 1 FROM pragma_table_info('deliveries') WHERE name = 'algo'")?.exists([])?;
        if !has_algo {
            conn.execute_batch("ALTER TABLE deliveries ADD COLUMN algo INTEGER NOT NULL DEFAULT 1; ALTER TABLE deliveries ADD COLUMN strength REAL NOT NULL DEFAULT 0;")?;
        }
        // the text of PDF, Word and PowerPoint files gained page marks (form feeds): index those files again
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 5 {
            conn.execute_batch(
                "UPDATE documents SET status = 'pending', hash = '' WHERE ext IN ('pdf', 'docx', 'pptx', 'xlsx') AND status = 'ok';
                 PRAGMA user_version = 5;",
            )?;
        }
        Ok(Self { conn, ocr: OcrConfig::detect(), cancel: Arc::new(AtomicBool::new(false)) })
    }

    /// Share a flag with this library: setting it to true makes scans stop early.
    pub fn set_cancel_flag(&mut self, flag: Arc<AtomicBool>) {
        self.cancel = flag;
    }

    pub fn ocr_config(&self) -> &OcrConfig {
        &self.ocr
    }

    pub fn set_ocr_config(&mut self, ocr: OcrConfig) {
        self.ocr = ocr;
    }

    // ---- sources ----

    pub fn add_source(&self, path: &str, extensions: &[String]) -> Result<i64> {
        let exts: Vec<String> = extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        if exts.is_empty() {
            return Err(anyhow!("at least one extension is required"));
        }
        self.conn.execute(
            "INSERT INTO sources(path, extensions) VALUES (?1, ?2)
             ON CONFLICT(path) DO UPDATE SET extensions = excluded.extensions",
            params![path, exts.join(",")],
        )?;
        Ok(self.conn.query_row("SELECT id FROM sources WHERE path = ?1", [path], |r| r.get(0))?)
    }

    /// Sets which file types a folder collects. Files of the types left out stay on disk; they leave the index
    /// at the next scan, and the types added come in with it.
    pub fn set_source_extensions(&self, id: i64, extensions: &[String]) -> Result<()> {
        let mut exts: Vec<String> = extensions.iter().map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect();
        exts.sort();
        exts.dedup();
        if exts.is_empty() {
            return Err(anyhow!("at least one file type is required"));
        }
        let n = self.conn.execute("UPDATE sources SET extensions = ?2 WHERE id = ?1 AND removing = 0", params![id, exts.join(",")])?;
        if n == 0 {
            return Err(anyhow!("folder {id} not found"));
        }
        Ok(())
    }

    pub fn list_sources(&self) -> Result<Vec<Source>> {
        let mut stmt = self.conn.prepare("SELECT id, path, extensions FROM sources WHERE removing = 0 ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            let exts: String = r.get(2)?;
            Ok(Source {
                id: r.get(0)?,
                path: r.get(1)?,
                extensions: exts.split(',').map(String::from).collect(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_source(&self, id: i64) -> Result<Source> {
        self.list_sources()?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| anyhow!("source {id} not found"))
    }

    /// Remove a folder and everything indexed from it, immediately (blocks until done).
    /// Large libraries should prefer [`Library::mark_source_removed`] + [`Library::purge_removed_sources`].
    pub fn remove_source(&self, id: i64) -> Result<()> {
        self.mark_source_removed(id)?;
        self.purge_removed_sources(&mut |_| {})
    }

    /// Instantly hide a folder and its documents (one tiny UPDATE). The rows are deleted by
    /// [`Library::purge_removed_sources`], which can run later in the background.
    pub fn mark_source_removed(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE sources SET removing = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Delete the rows of every folder marked as removed, in small batches so other writers are
    /// never locked out for long. `progress` receives the number of documents deleted so far.
    pub fn purge_removed_sources(&self, progress: &mut dyn FnMut(usize)) -> Result<()> {
        const BATCH: i64 = 2000;
        let mut deleted = 0usize;
        let ids: Vec<i64> = {
            let mut stmt = self.conn.prepare("SELECT id FROM sources WHERE removing = 1")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for sid in ids {
            loop {
                let tx = self.conn.unchecked_transaction()?;
                let n = tx.execute(
                    "DELETE FROM doc_fts WHERE rowid IN (SELECT id FROM documents WHERE source_id = ?1 LIMIT ?2)",
                    params![sid, BATCH],
                )? as i64;
                // thumbnails and tag links go with their document (ON DELETE CASCADE)
                tx.execute(
                    "DELETE FROM documents WHERE id IN (SELECT id FROM documents WHERE source_id = ?1 LIMIT ?2)",
                    params![sid, BATCH],
                )?;
                let left: i64 =
                    tx.query_row("SELECT COUNT(*) FROM documents WHERE source_id = ?1", [sid], |r| r.get(0))?;
                if left == 0 {
                    tx.execute("DELETE FROM sources WHERE id = ?1", [sid])?;
                }
                tx.commit()?;
                deleted += n as usize;
                progress(deleted);
                if left == 0 {
                    break;
                }
                // let a waiting writer (tagging, adding a folder) in between batches
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }

    /// Raw row count of one of the library tables (for tests and diagnostics).
    #[doc(hidden)]
    pub fn table_row_count(&self, table: &str) -> Result<i64> {
        const TABLES: [&str; 7] = ["sources", "documents", "doc_fts", "thumbnails", "tags", "document_tags", "chunks"];
        if !TABLES.contains(&table) {
            return Err(anyhow!("unknown table {table}"));
        }
        Ok(self.conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
    }

    /// Whether any folder is waiting to be purged (e.g. the app quit mid-removal).
    pub fn has_removed_sources(&self) -> Result<bool> {
        Ok(self.conn.prepare("SELECT 1 FROM sources WHERE removing = 1")?.exists([])?)
    }

    // ---- documents ----

    /// Marks a document to be read again by the next scan (after a password unlocked it, say).
    pub fn requeue_document(&self, id: i64) -> Result<()> {
        self.conn.execute("UPDATE documents SET status='pending', error=NULL WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn get_document(&self, id: i64) -> Result<Option<Document>> {
        let sql = format!("SELECT {DOC_COLS} FROM documents d WHERE d.id = ?1");
        let doc = self.conn.query_row(&sql, [id], row_to_doc).optional()?;
        match doc {
            Some(mut d) => {
                d.tags = self.doc_tags(d.id)?;
                Ok(Some(d))
            }
            None => Ok(None),
        }
    }

    pub fn list_documents(&self, limit: usize, offset: usize) -> Result<Vec<Document>> {
        let sql = format!(
            "SELECT {DOC_COLS} FROM documents d WHERE {VISIBLE} ORDER BY d.indexed_at DESC, d.id DESC LIMIT ?1 OFFSET ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut docs: Vec<Document> = stmt
            .query_map([limit as i64, offset as i64], row_to_doc)?
            .collect::<rusqlite::Result<_>>()?;
        for d in &mut docs {
            d.tags = self.doc_tags(d.id)?;
        }
        Ok(docs)
    }

    /// Full extracted text of a document (for the preview / detail pane).
    pub fn get_content(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT content FROM doc_fts WHERE rowid = ?1", [id], |r| r.get(0))
            .optional()?)
    }

    /// The indexed text of the document split into pages (form feeds separate pages/slides).
    pub fn get_content_pages(&self, id: i64) -> Result<Vec<String>> {
        let Some(content) = self.get_content(id)? else { return Ok(Vec::new()); };
        if content.is_empty() {
            return Ok(Vec::new());
        }
        Ok(content.split('\u{c}').map(str::to_string).collect())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute("INSERT INTO settings(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [key, value])?;
        Ok(())
    }

    pub fn count_documents(&self) -> Result<i64> {
        let sql = format!("SELECT COUNT(*) FROM documents d WHERE {VISIBLE}");
        Ok(self.conn.query_row(&sql, [], |r| r.get(0))?)
    }

    /// Cached first-page thumbnail (PNG), if one could be generated for this file type.
    pub fn get_thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT png FROM thumbnails WHERE document_id = ?1", [id], |r| r.get(0))
            .optional()?)
    }

    /// Drops a document from the index (the file itself is not touched).
    pub fn delete_document(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM doc_fts WHERE rowid = ?1", [id])?;
        self.conn.execute("DELETE FROM documents WHERE id = ?1", [id])?;
        Ok(())
    }

    pub(crate) fn doc_tags(&self, doc_id: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.name FROM tags t JOIN document_tags dt ON dt.tag_id = t.id
             WHERE dt.document_id = ?1 ORDER BY t.name",
        )?;
        let names = stmt.query_map([doc_id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(names)
    }
}
