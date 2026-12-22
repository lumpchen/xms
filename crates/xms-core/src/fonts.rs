//! Extra font folders the user adds. The fonts in them are given to the document renderers (Word and PowerPoint
//! previews), so a document that asks for a font the system lacks can be drawn with it. The folder list is
//! kept in the library's `settings` table.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use serde::Serialize;

use crate::db::Library;

const SETTING: &str = "font_dirs";
const EXTS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
/// A font file larger than this is skipped (collections of CJK fonts are the big ones).
const MAX_FILE_BYTES: u64 = 96 * 1024 * 1024;
const MAX_DEPTH: usize = 3;
const MAX_FILES: usize = 4000;

/// What was found in one of the folders.
#[derive(Debug, Clone, Serialize)]
pub struct FontDirStatus {
    pub path: String,
    pub exists: bool,
    /// Font files found (any depth up to three levels).
    pub files: usize,
}

/// Files already handed to the renderers; reading them again would only be repeated work.
static LOADED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

fn is_font_file(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if out.len() >= MAX_FILES {
            return;
        }
        if p.is_dir() {
            if depth < MAX_DEPTH {
                collect(&p, depth + 1, out);
            }
        } else if is_font_file(&p) {
            out.push(p);
        }
    }
}

/// Hand the fonts in `dirs` to the renderers. Fonts already given are not read again; fonts of a folder that was
/// removed from the list stay available until the app restarts. Returns what each folder holds.
pub fn apply(dirs: &[String]) -> Vec<FontDirStatus> {
    let mut status = Vec::new();
    let mut added_any = false;
    for d in dirs {
        let dir = Path::new(d);
        let mut files = Vec::new();
        if dir.is_dir() {
            collect(dir, 0, &mut files);
        }
        status.push(FontDirStatus { path: d.clone(), exists: dir.is_dir(), files: files.len() });
        for f in files {
            let fresh = LOADED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(f.clone());
            if !fresh {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&f) else { continue };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = std::fs::read(&f) else { continue };
            added_any |= give(&f, bytes);
        }
    }
    if added_any {
        // pages already laid out used the old font set
        crate::preview::clear_parsed();
    }
    status
}

#[allow(unused_variables)]
fn give(path: &Path, bytes: Vec<u8>) -> bool {
    let mut added = false;
    #[cfg(feature = "word-preview")]
    {
        let name = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        added |= wordcraft_fonts::FontDb::global().add_document_fonts(vec![(bytes.clone(), name)]) > 0;
    }
    #[cfg(feature = "pptx-preview")]
    {
        added |= deckcraft_fonts::FontDb::global().add_font(bytes) > 0;
    }
    added
}

/// Every font family the document renderers can draw with now: the bundled fonts, the installed system fonts and
/// the ones from the user's folders. Sorted, one entry per name (case aside). The first call scans the system
/// fonts, which can take a moment.
pub fn available_families() -> Vec<String> {
    #[allow(unused_mut)]
    let mut all: Vec<String> = Vec::new();
    #[cfg(feature = "word-preview")]
    all.extend(wordcraft_fonts::FontDb::global().families());
    #[cfg(feature = "pptx-preview")]
    all.extend(deckcraft_fonts::FontDb::global().families());
    all.retain(|f| !f.trim().is_empty());
    all.sort_by_key(|a| a.to_lowercase());
    all.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    all
}

impl Library {
    /// The font folders the user added, in the order they were added.
    pub fn font_dirs(&self) -> Result<Vec<String>> {
        Ok(self.get_setting(SETTING)?.map(|v| v.lines().map(str::to_string).filter(|d| !d.is_empty()).collect()).unwrap_or_default())
    }

    /// Replace the folder list (duplicates dropped), keep it and load the fonts in it.
    pub fn set_font_dirs(&self, dirs: Vec<String>) -> Result<Vec<FontDirStatus>> {
        let mut seen = HashSet::new();
        let dirs: Vec<String> = dirs.into_iter().map(|d| d.trim().to_string()).filter(|d| !d.is_empty() && seen.insert(d.to_lowercase())).collect();
        self.set_setting(SETTING, &dirs.join("
"))?;
        Ok(apply(&dirs))
    }

    /// Load the fonts of the saved folders (at start-up).
    pub fn apply_saved_fonts(&self) -> Result<Vec<FontDirStatus>> {
        Ok(apply(&self.font_dirs()?))
    }

    /// The saved folders with what each holds now.
    pub fn font_dir_status(&self) -> Result<Vec<FontDirStatus>> {
        Ok(self
            .font_dirs()?
            .into_iter()
            .map(|d| {
                let dir = Path::new(&d);
                let mut files = Vec::new();
                if dir.is_dir() {
                    collect(dir, 0, &mut files);
                }
                FontDirStatus { exists: dir.is_dir(), files: files.len(), path: d }
            })
            .collect())
    }
}
