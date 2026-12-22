use serde::{Deserialize, Serialize};

/// Extensions collected by default when a source does not specify its own list.
pub const DEFAULT_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "txt", "md", "csv",
    "log", "json", "png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: i64,
    pub path: String,
    pub extensions: Vec<String>,
}

/// Extraction status of a document.
/// `ok` | `needs_ocr` | `ocr_unavailable` | `unsupported` | `error`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: i64,
    pub source_id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub mtime: i64,
    pub hash: String,
    pub title: Option<String>,
    pub author: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub pages: Option<i64>,
    pub status: String,
    pub error: Option<String>,
    pub indexed_at: i64,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    pub count: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchQuery {
    pub text: String,
    /// Document must carry all of these tags.
    pub tags: Vec<String>,
    pub ext: Option<String>,
    /// `added`: only the most recently added documents, newest first when there is no search text;
    /// `accessed`: only documents opened or looked at lately, the latest first.
    pub scope: Option<String>,
    pub limit: usize,
    pub offset: usize,
    /// `name`, `size`, `mtime`, `type` or `added`; `None` (or `relevance`) keeps the default order
    /// (best match first, newest first without search text).
    #[serde(default)]
    pub sort: Option<String>,
    /// Reverse the direction of `sort` (which otherwise runs A→Z, small→large, oldest→newest).
    #[serde(default)]
    pub desc: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub doc: Document,
    /// Matched excerpt; the FTS path wraps matches in `<mark>…</mark>`.
    pub snippet: Option<String>,
    /// For a PDF, Word or PowerPoint file, the page (from 0) of the first match of the search text, when the index knows its pages.
    #[serde(default)]
    pub page: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScanReport {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub failed: usize,
}

/// How many files (and how many bytes) of one kind: a format (`pdf`) or a status (`error`).
#[derive(Debug, Clone, Serialize)]
pub struct Tally {
    pub key: String,
    pub files: i64,
    pub bytes: i64,
}

/// The largest file of a folder.
#[derive(Debug, Clone, Serialize)]
pub struct BigFile {
    pub id: i64,
    pub name: String,
    pub size: i64,
}

/// A file that could not be read.
#[derive(Debug, Clone, Serialize)]
pub struct FailedFile {
    pub id: i64,
    pub name: String,
    pub error: Option<String>,
}

/// What a folder holds: its files by format and by processing status, the largest one, the failures.
#[derive(Debug, Clone, Serialize)]
pub struct SourceStats {
    pub source_id: i64,
    pub files: i64,
    pub bytes: i64,
    /// by file extension, most files first
    pub formats: Vec<Tally>,
    /// by status (`ok`, `pending`, `error`, `needs_ocr`, `ocr_unavailable`, `unsupported`, `too_large`)
    pub statuses: Vec<Tally>,
    pub largest: Option<BigFile>,
    /// the latest failures, at most 20 (the count is in `statuses`)
    pub failed: Vec<FailedFile>,
}
