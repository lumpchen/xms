use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Result};

/// Offline OCR through a local Tesseract binary. No network, no cloud.
#[derive(Debug, Clone)]
pub struct OcrConfig {
    pub tesseract: Option<PathBuf>,
    /// Tesseract language list, e.g. `chi_sim+eng`.
    pub langs: String,
    /// Use the built-in PaddleOCR models (feature `paddle-ocr`, model files present) before Tesseract.
    pub paddle: bool,
}

impl OcrConfig {
    /// Lookup order: `XMS_TESSERACT` env → `tesseract/` next to the executable
    /// (bundled with the installer) → PATH → default Windows install dir.
    pub fn detect() -> Self {
        let langs = std::env::var("XMS_OCR_LANGS").unwrap_or_else(|_| "chi_sim+eng".into());
        Self { tesseract: find_tesseract(), langs, paddle: paddle_present() }
    }

    pub fn disabled() -> Self {
        Self { tesseract: None, langs: "eng".into(), paddle: false }
    }

    pub fn available(&self) -> bool {
        self.tesseract.is_some() || self.paddle
    }

    pub fn ocr_image(&self, image: &Path) -> Result<String> {
        if self.paddle {
            if let Ok(t) = paddle_read(&std::fs::read(image)?) {
                if !t.trim().is_empty() || self.tesseract.is_none() {
                    return Ok(t);
                }
            }
        }
        let exe = self.tesseract.as_ref().ok_or_else(|| anyhow!("tesseract not available"))?;
        match self.run(exe, image, &self.langs) {
            Ok(t) => Ok(t),
            // missing language pack → retry English only
            Err(_) if self.langs != "eng" => self.run(exe, image, "eng"),
            Err(e) => Err(e),
        }
    }

    /// OCR an encoded image held in memory (a rendered PDF page): written to a temporary file for
    /// Tesseract and removed again.
    pub fn ocr_png(&self, png: &[u8]) -> Result<String> {
        if self.paddle {
            if let Ok(t) = paddle_read(png) {
                if !t.trim().is_empty() || self.tesseract.is_none() {
                    return Ok(t);
                }
            }
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let tmp = std::env::temp_dir().join(format!("xms-ocr-{}-{}.png", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&tmp, png)?;
        let r = self.ocr_image(&tmp);
        let _ = std::fs::remove_file(&tmp);
        r
    }

    fn run(&self, exe: &Path, image: &Path, langs: &str) -> Result<String> {
        let mut cmd = Command::new(exe);
        cmd.arg(image).arg("stdout").arg("-l").arg(langs);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        // Bundled installs keep tessdata next to the binary.
        if let Some(dir) = exe.parent() {
            let td = dir.join("tessdata");
            if td.is_dir() {
                cmd.env("TESSDATA_PREFIX", td);
            }
        }
        let out = cmd.output()?;
        if !out.status.success() {
            return Err(anyhow!("tesseract failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

#[cfg(feature = "paddle-ocr")]
fn paddle_present() -> bool {
    super::paddle::models_present()
}
#[cfg(not(feature = "paddle-ocr"))]
fn paddle_present() -> bool {
    false
}
#[cfg(feature = "paddle-ocr")]
fn paddle_read(encoded: &[u8]) -> Result<String> {
    super::paddle::engine().ok_or_else(|| anyhow!("paddle models not loaded"))?.read(encoded)
}
#[cfg(not(feature = "paddle-ocr"))]
fn paddle_read(_: &[u8]) -> Result<String> {
    Err(anyhow!("built without paddle-ocr"))
}

fn find_tesseract() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) { "tesseract.exe" } else { "tesseract" };
    if let Ok(p) = std::env::var("XMS_TESSERACT") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(me) = std::env::current_exe() {
        if let Some(dir) = me.parent() {
            // Windows/Linux installs and `tauri dev` keep resources next to the executable;
            // a macOS .app keeps them in Contents/Resources.
            for base in [dir.to_path_buf(), dir.join("..").join("Resources")] {
                let p = base.join("tesseract").join(exe_name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let p = dir.join(exe_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if cfg!(windows) {
        let p = PathBuf::from(r"C:\Program Files\Tesseract-OCR\tesseract.exe");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}
