use std::collections::HashSet;
use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::UNIX_EPOCH;

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use walkdir::{DirEntry, WalkDir};

use crate::db::Library;
use crate::extract::{self, Extracted};
use crate::model::ScanReport;

fn is_skipped_dir(e: &DirEntry) -> bool {
    if e.depth() == 0 || !e.file_type().is_dir() {
        return false;
    }
    is_skipped_dir_name(&e.file_name().to_string_lossy())
}

/// Editor lock/temp files (Office `~$x.docx`, LibreOffice `.~lock.x#`, Word `~WRL0001.tmp`, hidden
/// dotfiles, partial downloads): they exist only while a document is open and are not real documents.
pub fn is_temp_file_name(n: &str) -> bool {
    let l = n.to_lowercase();
    n.starts_with("~$")
        || n.starts_with("~WRL")
        || n.starts_with('.')
        || l.ends_with(".tmp")
        || l.ends_with(".crdownload")
        || l.ends_with(".part")
}

/// Directory names the scanner never descends into (also used to ignore file-watcher noise).
pub fn is_skipped_dir_name(n: &str) -> bool {
    n.starts_with('.')
        || matches!(n, "node_modules" | "target" | "__pycache__" | "venv" | "$RECYCLE.BIN" | "System Volume Information")
}

fn file_hash(path: &Path) -> Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Result of the slow per-file work (hash, text extraction, thumbnail), computed on a worker thread.
struct Processed {
    hash: String,
    ex: Extracted,
    status: String,
    error: Option<String>,
    thumb: Option<Vec<u8>>,
}

/// A PDF, PowerPoint, Word or Excel file up to this size (a quarter of it for the last two) is still drawn (thumbnail, preview) and has the text of its first
/// [`IndexLimits::partial_pages`] pages indexed; only its name and metadata count beyond that.
pub const MAX_PARTIAL_BYTES: i64 = 1024 * 1024 * 1024;

/// Where the indexing limits are kept in the `settings` table.
pub const INDEX_LIMITS_SETTING: &str = "index_limits";

/// Limits that decide which files are read whole and how much of a big file is indexed.
/// Stored in the library's settings; changing them resets the affected documents for the next scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexLimits {
    /// Files larger than this many MB are not read whole: the text of the first pages is indexed instead (or only the name).
    pub large_file_mb: u32,
    /// Pages of a big PDF/PPTX whose text is indexed; for docx/xlsx the beginning of the body is read instead.
    pub partial_pages: usize,
    /// MB of the body XML read for a big Word (docx) or Excel (xlsx) file.
    pub ooxml_head_mb: u32,
}

impl Default for IndexLimits {
    fn default() -> Self {
        // `XMS_LARGE_PAGES` still works as the default when no value has been saved in the settings
        let pages = std::env::var("XMS_LARGE_PAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        Self { large_file_mb: 64, partial_pages: pages.max(1), ooxml_head_mb: 8 }
    }
}

impl IndexLimits {
    pub const MAX_LARGE_FILE_MB: u32 = 10 * 1024;
    pub const MAX_PARTIAL_PAGES: usize = 10_000;
    pub const MAX_OOXML_HEAD_MB: u32 = 1024;

    pub fn large_file_bytes(&self) -> i64 {
        self.large_file_mb as i64 * 1024 * 1024
    }

    pub fn ooxml_head_bytes(&self) -> u64 {
        self.ooxml_head_mb as u64 * 1024 * 1024
    }

    /// Reject impossible values instead of storing them.
    pub fn validate(&self) -> Result<Self> {
        if !(1..=Self::MAX_LARGE_FILE_MB).contains(&self.large_file_mb) {
            anyhow::bail!("large file threshold must be between 1 and {} MB", Self::MAX_LARGE_FILE_MB);
        }
        if !(1..=Self::MAX_PARTIAL_PAGES).contains(&self.partial_pages) {
            anyhow::bail!("large file page count must be between 1 and {}", Self::MAX_PARTIAL_PAGES);
        }
        if !(1..=Self::MAX_OOXML_HEAD_MB).contains(&self.ooxml_head_mb) {
            anyhow::bail!("Word/Excel text size must be between 1 and {} MB", Self::MAX_OOXML_HEAD_MB);
        }
        Ok(*self)
    }
}

/// Is a file of this type and size read partly instead of not at all?
pub fn partial_ok_with(limits: &IndexLimits, ext: &str, size: i64) -> bool {
    // Word and Excel files are laid out whole to be drawn, which costs far more memory than their size: a lower limit
    let limit = if matches!(ext, "docx" | "xlsx") { MAX_PARTIAL_BYTES / 4 } else { MAX_PARTIAL_BYTES };
    matches!(ext, "pdf" | "pptx" | "docx" | "xlsx") && size > limits.large_file_bytes() && size <= limit
}

impl Library {
    /// The indexing limits saved in the settings, or the defaults.
    pub fn index_limits(&self) -> IndexLimits {
        self.get_setting(INDEX_LIMITS_SETTING)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<IndexLimits>(&s).ok())
            .and_then(|l| l.validate().ok())
            .unwrap_or_default()
    }

    /// Save new indexing limits; documents whose result may change are queued for the next scan.
    /// Returns the saved limits and whether anything changed.
    pub fn set_index_limits(&mut self, limits: IndexLimits) -> Result<(IndexLimits, bool)> {
        let limits = limits.validate()?;
        let old = self.index_limits();
        self.set_setting(INDEX_LIMITS_SETTING, &serde_json::to_string(&limits)?)?;
        if old == limits {
            return Ok((limits, false));
        }
        // partial/too_large documents depend on every limit; documents above the new threshold may need to be
        // read partly now (or again with a different page count)
        self.conn.execute(
            "UPDATE documents SET status='pending', error=NULL WHERE status IN ('partial','too_large') OR size > ?1",
            params![limits.large_file_bytes()],
        )?;
        Ok((limits, true))
    }
}

fn process_file(path: &Path, ext: &str, size: i64, ocr: &extract::ocr::OcrConfig, limits: &IndexLimits) -> Processed {
    let hash = match file_hash(path) {
        Ok(h) => h,
        Err(e) => {
            return Processed {
                hash: String::new(),
                ex: Extracted::default(),
                status: "error".into(),
                error: Some(e.to_string()),
                thumb: None,
            }
        }
    };
    if partial_ok_with(limits, ext, size) {
        let n = limits.partial_pages;
        let head = limits.ooxml_head_mb;
        let ex = std::panic::catch_unwind(|| extract::extract_partial_with(path, ext, n, limits.ooxml_head_bytes())).unwrap_or_else(|_| Err(anyhow::anyhow!("extractor panicked")));
        // drawn all the same: the thumbnail and the preview read only what they show
        let thumb = crate::preview::thumbnail(path, ext);
        return match ex {
            Ok(ex) => Processed { hash, ex, status: "partial".into(), error: Some(format!("larger than {} MB; the text of the first {n} pages (docx/xlsx: the first {head} MB) is searchable", limits.large_file_mb)), thumb },
            Err(e) => Processed { hash, ex: Extracted::default(), status: "partial".into(), error: Some(format!("larger than {} MB; its text could not be read ({e}), only the file name is searchable, the preview works", limits.large_file_mb)), thumb },
        };
    }
    if size > limits.large_file_bytes() {
        return Processed {
            hash,
            ex: Extracted::default(),
            status: "too_large".into(),
            error: Some(format!("larger than {} MB; only the file name is searchable", limits.large_file_mb)),
            thumb: None,
        };
    }
    // Extractors parse untrusted files; contain panics from third-party parsers.
    let ex = std::panic::catch_unwind(|| extract::extract(path, ext, ocr))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("extractor panicked")));
    let (ex, status, error) = match ex {
        Ok(e) => {
            let s = e.status.to_string();
            (e, s, None)
        }
        Err(err) => (Extracted::default(), "error".to_string(), Some(err.to_string())),
    };
    let thumb = crate::preview::thumbnail(path, ext);
    Processed { hash, ex, status, error, thumb }
}

impl Library {
    /// Full scan: list files, then extract everything pending.
    pub fn scan_all(&mut self) -> Result<ScanReport> {
        self.scan_all_with(&mut |_| {})
    }

    /// Phase 1 for every source: walk the directories and register new/changed files
    /// (metadata only, status `pending`). Fast; documents are searchable by name right away.
    pub fn list_all_with(&mut self, progress: &mut dyn FnMut(&ScanReport)) -> Result<ScanReport> {
        let mut total = ScanReport::default();
        for s in self.list_sources()? {
            let base = total.clone();
            let r = self.list_source_with(s.id, &mut |cur| {
                progress(&ScanReport {
                    added: base.added + cur.added,
                    updated: base.updated + cur.updated,
                    unchanged: base.unchanged + cur.unchanged,
                    removed: base.removed + cur.removed,
                    failed: base.failed + cur.failed,
                })
            })?;
            total.added += r.added;
            total.updated += r.updated;
            total.unchanged += r.unchanged;
            total.removed += r.removed;
            total.failed += r.failed;
        }
        progress(&total);
        Ok(total)
    }

    /// [`Library::scan_all`], calling `progress` with the running totals while listing files.
    pub fn scan_all_with(&mut self, progress: &mut dyn FnMut(&ScanReport)) -> Result<ScanReport> {
        let mut total = self.list_all_with(progress)?;
        total.failed += self.process_pending(&mut |_, _| {})?;
        progress(&total);
        Ok(total)
    }

    /// Incrementally (re)index one source: new/changed files are extracted,
    /// untouched files (same size + mtime) are skipped, vanished files are dropped.
    pub fn scan_source(&mut self, source_id: i64) -> Result<ScanReport> {
        self.scan_source_with(source_id, &mut |_| {})
    }

    /// [`Library::scan_source`], calling `progress` with the running totals while listing files.
    pub fn scan_source_with(&mut self, source_id: i64, progress: &mut dyn FnMut(&ScanReport)) -> Result<ScanReport> {
        let mut report = self.list_source_with(source_id, progress)?;
        report.failed += self.process_pending(&mut |_, _| {})?;
        self.backfill_chunks(usize::MAX)?;
        Ok(report)
    }

    /// Phase 1 for one source (see [`Library::list_all_with`]).
    pub fn list_source_with(&mut self, source_id: i64, progress: &mut dyn FnMut(&ScanReport)) -> Result<ScanReport> {
        let mut visited = 0usize;
        let src = self.get_source(source_id)?;
        let limits = self.index_limits();
        let exts: HashSet<&str> = src.extensions.iter().map(String::as_str).collect();
        let mut report = ScanReport::default();
        let mut seen: HashSet<String> = HashSet::new();

        let mut pending_writes = 0usize;
        // A file that was left waiting for OCR is read again once Tesseract is there.
        let ocr_ready = self.ocr.available();
        self.conn.execute_batch("BEGIN")?;
        let walked = (|| -> Result<()> {
            let tx = &self.conn;
            let walker = WalkDir::new(&src.path).follow_links(false).into_iter().filter_entry(|e| !is_skipped_dir(e));
            for entry in walker {
                if self.cancel.load(Ordering::Relaxed) {
                    break;
                }
                // commit in batches so other writers (add/remove folder, tagging) are never locked out for long
                if pending_writes >= 500 {
                    tx.execute_batch("COMMIT; BEGIN")?;
                    pending_writes = 0;
                }
                let entry = match entry {
                    Ok(e) => e,
                    Err(_) => {
                        report.failed += 1;
                        continue;
                    }
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                let ext = entry
                    .path()
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                if !exts.contains(ext.as_str()) {
                    continue;
                }
                if is_temp_file_name(&entry.file_name().to_string_lossy()) {
                    continue;
                }
                let path = entry.path().to_string_lossy().to_string();
                seen.insert(path.clone());
                visited += 1;
                if visited % 200 == 0 {
                    progress(&report);
                }

                let Ok(meta) = entry.metadata() else {
                    report.failed += 1;
                    continue;
                };
                let size = meta.len() as i64;
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);

                let existing: Option<(i64, i64, i64, String)> = tx
                    .query_row("SELECT id, size, mtime, status FROM documents WHERE path = ?1", [&path], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                    .optional()?;
                let name = entry.file_name().to_string_lossy().to_string();
                match existing {
                    Some((id, s, m, ref st)) if s == size && m == mtime && ocr_ready && (st == "needs_ocr" || st == "ocr_unavailable") => {
                        tx.execute("UPDATE documents SET status='pending', error=NULL WHERE id=?1", [id])?;
                        report.updated += 1;
                        pending_writes += 1;
                    }
                    Some((id, s, m, ref st)) if s == size && m == mtime && st == "too_large" && partial_ok_with(&limits, &ext, size) => {
                        // left alone by an older version that did not read big files at all
                        tx.execute("UPDATE documents SET status='pending', error=NULL WHERE id=?1", [id])?;
                        report.updated += 1;
                        pending_writes += 1;
                    }
                    Some((_, s, m, _)) if s == size && m == mtime => {
                        // unchanged; a still-pending row (interrupted earlier run) is picked up by phase 2
                        report.unchanged += 1;
                    }
                    Some((id, ..)) => {
                        tx.execute(
                            "UPDATE documents SET name=?2, ext=?3, size=?4, mtime=?5, hash='', status='pending',
                             error=NULL, indexed_at=?6 WHERE id=?1",
                            params![id, name, ext, size, mtime, now()],
                        )?;
                        tx.execute("DELETE FROM doc_fts WHERE rowid = ?1", [id])?;
                        tx.execute("INSERT INTO doc_fts(rowid, name, content) VALUES (?1, ?2, '')", params![id, name])?;
                        report.updated += 1;
                        pending_writes += 1;
                    }
                    None => {
                        tx.execute(
                            "INSERT INTO documents(source_id, path, name, ext, size, mtime, hash, status, indexed_at)
                             VALUES (?1,?2,?3,?4,?5,?6,'','pending',?7)",
                            params![source_id, path, name, ext, size, mtime, now()],
                        )?;
                        let id = tx.last_insert_rowid();
                        tx.execute("INSERT INTO doc_fts(rowid, name, content) VALUES (?1, ?2, '')", params![id, name])?;
                        report.added += 1;
                        pending_writes += 1;
                    }
                }
            }
            Ok(())
        })();
        self.conn.execute_batch(if walked.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
        walked?;
        if self.cancel.load(Ordering::Relaxed) {
            // incomplete walk: `seen` is partial, so don't treat unseen files as deleted
            return Ok(report);
        }

        // drop documents whose files are gone
        let stale: Vec<i64> = {
            let mut stmt = self.conn.prepare("SELECT id, path FROM documents WHERE source_id = ?1")?;
            let rows = stmt.query_map([source_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let mut v = Vec::new();
            for row in rows {
                let (id, p) = row?;
                if !seen.contains(&p) {
                    v.push(id);
                }
            }
            v
        };
        for id in stale {
            self.delete_document(id)?;
            report.removed += 1;
        }
        Ok(report)
    }

    /// Number of documents still waiting for phase 2.
    pub fn count_pending(&self) -> Result<usize> {
        Ok(self.conn.query_row("SELECT COUNT(*) FROM documents WHERE status = 'pending'", [], |r| r.get::<_, i64>(0))? as usize)
    }

    /// Phase 2: hash, extract text/metadata and render thumbnails for every `pending` document,
    /// on a pool of worker threads; this thread owns the database and stores results as they arrive.
    /// `progress(done, total)` is called after each document. Returns the number of failures.
    pub fn process_pending(&mut self, progress: &mut dyn FnMut(usize, usize)) -> Result<usize> {
        let pending: Vec<(i64, String, String, String, i64)> = {
            let mut stmt =
                self.conn.prepare("SELECT id, path, ext, name, size FROM documents d WHERE status = 'pending'
                 AND EXISTS (SELECT 1 FROM sources s WHERE s.id = d.source_id AND s.removing = 0) ORDER BY size, id")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let total = pending.len();
        if total == 0 {
            return Ok(0);
        }
        progress(0, total);

        let ocr = self.ocr.clone();
        let limits = self.index_limits();
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 8);
        let cancel_flag = self.cancel.clone();
        let next = AtomicUsize::new(0);
        let (tx, rx) = mpsc::sync_channel::<(usize, Processed)>(workers * 2);
        let mut failed = 0usize;
        let mut first_err: Option<anyhow::Error> = None;

        std::thread::scope(|s| {
            for _ in 0..workers {
                let tx = tx.clone();
                let (pending, next, ocr, cancel, limits) = (&pending, &next, &ocr, &cancel_flag, &limits);
                s.spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= pending.len() || cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let (_, path, ext, _, size) = &pending[i];
                    let p = process_file(Path::new(path), ext, *size, ocr, limits);
                    if tx.send((i, p)).is_err() {
                        break;
                    }
                });
            }
            drop(tx);

            let mut done = 0usize;
            for (i, p) in rx {
                let (id, _, _, name, _) = &pending[i];
                if p.status == "error" {
                    failed += 1;
                }
                if let Err(e) = self.store_processed(*id, name, &p) {
                    failed += 1;
                    first_err.get_or_insert(e);
                }
                done += 1;
                progress(done, total);
            }
        });

        match first_err {
            // a storage error (disk full, db locked...) is worth surfacing; per-file errors are not
            Some(e) if failed >= total => Err(e),
            _ => Ok(failed),
        }
    }

    fn store_processed(&mut self, id: i64, name: &str, p: &Processed) -> Result<()> {
        let ex = &p.ex;
        let tx = self.conn.transaction()?;
        let updated = tx.execute(
            "UPDATE documents SET hash=?2, title=?3, author=?4, created=?5, modified=?6, pages=?7,
             status=?8, error=?9, indexed_at=?10 WHERE id=?1",
            params![id, p.hash, ex.title, ex.author, ex.created, ex.modified, ex.pages, p.status, p.error, now()],
        )?;
        if updated == 0 {
            // the document was purged while we were extracting it: don't leave orphan index rows
            return Ok(());
        }
        // Index the title alongside the file name so title searches hit.
        let searchable_name = match &ex.title {
            Some(t) if !t.is_empty() => format!("{name} {t}"),
            _ => name.to_string(),
        };
        tx.execute("DELETE FROM doc_fts WHERE rowid = ?1", [id])?;
        tx.execute(
            "INSERT INTO doc_fts(rowid, name, content) VALUES (?1, ?2, ?3)",
            params![id, searchable_name, ex.text],
        )?;
        crate::chunks::store_chunks(&tx, id, &ex.text)?;
        tx.execute("DELETE FROM thumbnails WHERE document_id = ?1", [id])?;
        if let Some(png) = &p.thumb {
            tx.execute("INSERT INTO thumbnails(document_id, png) VALUES (?1, ?2)", params![id, png])?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Can the document be drawn on demand: any size up to the configured large file threshold, big PDF and PowerPoint files too.
pub fn can_preview_with(limits: &IndexLimits, ext: &str, size: i64) -> bool {
    size <= limits.large_file_bytes() || partial_ok_with(limits, ext, size)
}

#[cfg(test)]
mod index_limit_tests {
    use super::*;

    #[test]
    fn limits_apply_by_type_and_size() {
        let d = IndexLimits { large_file_mb: 64, partial_pages: 30, ooxml_head_mb: 8 };
        let mb = 1024 * 1024;
        assert!(!partial_ok_with(&d, "pdf", 64 * mb));
        assert!(partial_ok_with(&d, "pdf", 65 * mb));
        assert!(partial_ok_with(&d, "pptx", 65 * mb));
        assert!(partial_ok_with(&d, "docx", 100 * mb));
        assert!(!partial_ok_with(&d, "docx", 300 * mb)); // Word/Excel partial cap is a quarter
        assert!(!partial_ok_with(&d, "pdf", 1024 * mb + 1));
        assert!(!partial_ok_with(&d, "txt", 65 * mb));
        assert!(can_preview_with(&d, "pdf", 64 * mb));
        assert!(can_preview_with(&d, "pdf", 1024 * mb));
        assert!(!can_preview_with(&d, "pdf", 1024 * mb + 1));
        let lower = IndexLimits { large_file_mb: 16, ..d };
        assert!(partial_ok_with(&lower, "pdf", 17 * mb));
        assert!(!can_preview_with(&d, "txt", 65 * mb));
    }

    #[test]
    fn limits_are_validated_and_saved() {
        let mut lib = Library::open_in_memory().unwrap();
        assert_eq!(lib.index_limits(), IndexLimits::default());
        assert!(lib.set_index_limits(IndexLimits { large_file_mb: 0, ..IndexLimits::default() }).is_err());
        assert!(lib.set_index_limits(IndexLimits { partial_pages: 0, ..IndexLimits::default() }).is_err());
        assert!(lib.set_index_limits(IndexLimits { ooxml_head_mb: 0, ..IndexLimits::default() }).is_err());
        assert_eq!(lib.index_limits(), IndexLimits::default());
        let saved = IndexLimits { large_file_mb: 120, partial_pages: 12, ooxml_head_mb: 4 };
        let (out, changed) = lib.set_index_limits(saved).unwrap();
        assert!(changed);
        assert_eq!(out, saved);
        assert_eq!(lib.index_limits(), saved);
        assert!(!lib.set_index_limits(saved).unwrap().1);
    }

    #[test]
    fn changing_limits_queues_affected_documents() {
        let mut lib = Library::open_in_memory().unwrap();
        let src = lib.add_source("/tmp/docs", &["pdf".into()]).unwrap();
        let mb = 1024 * 1024;
        let add = |lib: &Library, name: &str, size: i64, status: &str| {
            lib.conn
                .execute(
                    "INSERT INTO documents(source_id, path, name, ext, size, mtime, hash, status, indexed_at)
                     VALUES (?1, ?2, ?3, 'pdf', ?4, 0, '', ?5, 0)",
                    params![src, format!("/tmp/docs/{name}"), name, size, status],
                )
                .unwrap();
        };
        add(&lib, "small.pdf", 10 * mb, "ok");
        add(&lib, "big-ok.pdf", 100 * mb, "ok");
        add(&lib, "big-partial.pdf", 100 * mb, "partial");
        add(&lib, "huge.pdf", 300 * mb, "too_large");
        let status = |lib: &Library, name: &str| -> String {
            lib.conn.query_row("SELECT status FROM documents WHERE name = ?1", [name], |r| r.get(0)).unwrap()
        };
        // lowering the threshold re-queues the large ok document too; small one stays untouched
        let new = IndexLimits { large_file_mb: 50, partial_pages: 10, ooxml_head_mb: 8 };
        assert!(lib.set_index_limits(new).unwrap().1);
        assert_eq!(status(&lib, "small.pdf"), "ok");
        assert_eq!(status(&lib, "big-ok.pdf"), "pending");
        assert_eq!(status(&lib, "big-partial.pdf"), "pending");
        assert_eq!(status(&lib, "huge.pdf"), "pending");
        // saving the same values again does not queue anything
        for (name, st) in [("big-ok.pdf", "ok"), ("big-partial.pdf", "partial"), ("huge.pdf", "too_large")] {
            lib.conn.execute("UPDATE documents SET status = ?2 WHERE name = ?1", params![name, st]).unwrap();
        }
        assert!(!lib.set_index_limits(new).unwrap().1);
        assert_eq!(status(&lib, "big-ok.pdf"), "ok");
        assert_eq!(status(&lib, "big-partial.pdf"), "partial");
        assert_eq!(status(&lib, "huge.pdf"), "too_large");
        // raising the threshold above 100 MB re-queues partial/too_large, big-ok stays ok
        let higher = IndexLimits { large_file_mb: 200, ..new };
        assert!(lib.set_index_limits(higher).unwrap().1);
        assert_eq!(status(&lib, "big-ok.pdf"), "ok");
        assert_eq!(status(&lib, "big-partial.pdf"), "pending");
        assert_eq!(status(&lib, "huge.pdf"), "pending");
    }
}

#[cfg(test)]
mod partial_tests {
    /// Needs a big deck: `XMS_BIG_FILE=path cargo test -- --ignored big_deck`.
    #[test]
    #[ignore]
    fn big_deck() {
        let Ok(p) = std::env::var("XMS_BIG_FILE") else { return };
        let p = std::path::Path::new(&p);
        let ext = p.extension().unwrap().to_string_lossy().to_lowercase();
        let size = std::fs::metadata(p).unwrap().len() as i64;
        assert!(super::partial_ok_with(&super::IndexLimits::default(), &ext, size), "size {size}");
        let t = std::time::Instant::now();
        let ex = crate::extract::extract_partial(p, &ext, 30).unwrap();
        println!("text {} chars, pages {:?}, title {:?}, {:?}", ex.text.len(), ex.pages, ex.title, t.elapsed());
        let t = std::time::Instant::now();
        let th = crate::preview::thumbnail(p, &ext);
        println!("thumbnail {:?} bytes, {:?}", th.as_ref().map(|v| v.len()), t.elapsed());
        assert!(th.is_some() && ex.pages.unwrap_or(0) > 0);
    }
}

#[cfg(test)]
mod source_types_tests {
    use crate::Library;

    fn docs(lib: &Library) -> i64 {
        lib.conn.query_row("SELECT COUNT(*) FROM documents", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn leaving_a_type_out_of_a_folder_takes_its_files_out_of_the_index() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "alpha").unwrap();
        std::fs::write(dir.path().join("b.md"), "beta").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".into(), "md".into()]).unwrap();
        lib.scan_source(sid).unwrap();
        assert_eq!(docs(&lib), 2);
        lib.set_source_extensions(sid, &["txt".into()]).unwrap();
        lib.scan_source(sid).unwrap();
        assert_eq!(docs(&lib), 1);
        // the file itself is still there, and comes back when the type does
        assert!(dir.path().join("b.md").exists());
        lib.set_source_extensions(sid, &["txt".into(), ".MD".into()]).unwrap();
        lib.scan_source(sid).unwrap();
        assert_eq!(docs(&lib), 2);
        assert!(lib.set_source_extensions(sid, &[]).is_err());
    }
}
