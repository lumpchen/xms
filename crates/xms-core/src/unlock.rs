//! Password-protected PDFs. A password the user types is used once to make a plain copy of the file; the copy
//! (never the password) is kept in memory for this run only, and the preview, the thumbnail, the text extraction
//! and the editor read it in place of the file on disk. Nothing about it is written to the library or to disk.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

fn store() -> &'static Mutex<HashMap<String, Arc<Vec<u8>>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<Vec<u8>>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// The unlocked copy of the file at `path` if it was unlocked in this run, else the file as it is on disk.
pub fn bytes_or_read(path: &Path) -> std::io::Result<Vec<u8>> {
    if let Some(b) = store().lock().ok().and_then(|m| m.get(&key(path)).cloned()) {
        return Ok(b.as_ref().clone());
    }
    std::fs::read(path)
}

pub fn is_unlocked(path: &Path) -> bool {
    store().lock().map(|m| m.contains_key(&key(path))).unwrap_or(false)
}

/// Why a file could not be unlocked.
#[derive(Debug, Clone, PartialEq)]
pub enum UnlockError {
    NotProtected,
    WrongPassword,
    /// The file restricts changes and the password given is only the open password, so a plain copy cannot be made.
    OwnerPasswordNeeded,
    Other(String),
}

impl std::fmt::Display for UnlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UnlockError::NotProtected => write!(f, "not-protected"),
            UnlockError::WrongPassword => write!(f, "wrong-password"),
            UnlockError::OwnerPasswordNeeded => write!(f, "owner-password-needed"),
            UnlockError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for UnlockError {}

/// Open the PDF at `path` with `password` and keep a plain (decrypted) copy in memory for this run.
#[cfg(feature = "pdf-edit")]
pub fn unlock_pdf(path: &Path, password: &str) -> Result<(), UnlockError> {
    use pdfcraft_engine as eng;
    let bytes = std::fs::read(path).map_err(|e| UnlockError::Other(e.to_string()))?;
    let mut s = eng::Session::new();
    let id = match s.open("document.pdf", None, Arc::new(bytes), Some(password)) {
        Ok(id) => id,
        Err(e) => {
            let m = e.to_string();
            return Err(if m.contains("incorrect") || m.contains("protected") { UnlockError::WrongPassword } else { UnlockError::Other(m) });
        }
    };
    if !s.get(id).map(|d| d.info.encrypted).unwrap_or(false) {
        return Err(UnlockError::NotProtected);
    }
    s.apply(id, eng::Edit::RemoveProtection).map_err(|_| UnlockError::OwnerPasswordNeeded)?;
    let plain = s.save_bytes(id).map_err(|e| UnlockError::Other(e.to_string()))?;
    if let Ok(mut m) = store().lock() {
        m.insert(key(path), plain);
    }
    Ok(())
}
