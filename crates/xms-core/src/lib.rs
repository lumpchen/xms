//! xms-core: offline personal document indexing engine.
//!
//! Collect files from user-chosen folders, extract metadata + text (with optional
//! Tesseract OCR), tag them, and search them — all against one local SQLite file.

pub mod ai_edit;
pub mod ask;
pub mod chunks;
pub mod db;
pub mod extract;
pub mod unlock;
pub mod fonts;
pub mod history;
pub mod deliveries;
pub mod forensic;
#[cfg(feature = "llm")]
pub mod embed;
#[cfg(feature = "llm")]
pub mod llm;
pub mod model;
#[cfg(feature = "word-preview")]
pub mod docx_edit;
#[cfg(feature = "pptx-preview")]
pub mod pptx_edit;
#[cfg(feature = "pptx-preview")]
pub mod pptx_show;
#[cfg(feature = "pdf-edit")]
pub mod pdf_edit;
pub mod preview;
pub(crate) mod scan;
mod search;
mod stats;
mod tags;

pub use db::Library;
pub use scan::{is_skipped_dir_name, is_temp_file_name, IndexLimits};
pub use model::*;
