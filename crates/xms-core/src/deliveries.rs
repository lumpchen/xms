//! Copies handed out with a forensic watermark, and who they went to: the delivery ID read from a leaked picture is
//! looked up here.

use anyhow::{anyhow, Result};
use rusqlite::OptionalExtension;
use serde::Serialize;

use crate::db::Library;

/// One copy of a document handed to one recipient.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Delivery {
    /// the ID hidden in the copy
    pub id: u32,
    /// the document the copy was made from
    pub document: String,
    pub recipient: String,
    pub note: String,
    /// the file made for the recipient
    pub output: String,
    pub created_at: i64,
    /// version of the watermark scheme the copy was made with (`forensic::ALGO_VERSION` then)
    pub algo: u32,
    /// texture strength it was made with
    pub strength: f32,
}

/// Key of the setting that holds the watermark key.
const KEY_SETTING: &str = "forensic_key";
/// First line of an exported key file.
const KEY_FILE_HEADER: &str = "xms-watermark-key v1";

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Delivery> {
    Ok(Delivery { id: r.get::<_, i64>(0)? as u32, document: r.get(1)?, recipient: r.get(2)?, note: r.get(3)?, output: r.get(4)?, created_at: r.get(5)?, algo: r.get::<_, i64>(6)? as u32, strength: r.get::<_, f64>(7)? as f32 })
}

impl Library {
    /// The secret the watermarks are made with, created on first use. Whoever has it can read (and forge) watermarks:
    /// it stays in this library.
    pub fn forensic_key(&self) -> Result<Vec<u8>> {
        if let Some(h) = self.get_setting(KEY_SETTING)? {
            if let Ok(k) = hex::decode(h.trim()) {
                if k.len() >= 16 {
                    return Ok(k);
                }
            }
        }
        let mut k = [0u8; 32];
        getrandom::getrandom(&mut k).map_err(|e| anyhow!("no random numbers: {e}"))?;
        self.set_setting(KEY_SETTING, &hex::encode(k))?;
        Ok(k.to_vec())
    }

    /// A short code that tells keys apart (the start of the key's SHA-256), safe to show.
    pub fn forensic_key_id(&self) -> Result<String> {
        use sha2::{Digest, Sha256};
        let d = Sha256::digest(self.forensic_key()?);
        Ok(hex::encode(&d[..4]).to_uppercase())
    }

    /// Writes the watermark key to `path` as a small text file, to keep safe. Whoever has the file can read and forge
    /// the library's watermarks.
    pub fn export_forensic_key(&self, path: &str) -> Result<()> {
        let key = self.forensic_key()?;
        std::fs::write(path, format!("{KEY_FILE_HEADER}\n{}\n", hex::encode(key)))?;
        Ok(())
    }

    /// Replaces the library's watermark key with the one in a file written by [`Library::export_forensic_key`].
    /// Watermarks made with the old key can no longer be read afterwards, so keep it first.
    pub fn import_forensic_key(&self, path: &str) -> Result<()> {
        let text = std::fs::read_to_string(path).map_err(|e| anyhow!("cannot read {path}: {e}"))?;
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        if lines.next() != Some(KEY_FILE_HEADER) {
            return Err(anyhow!("this is not an xms watermark key file"));
        }
        let key = lines.next().and_then(|h| hex::decode(h).ok()).filter(|k| (16..=64).contains(&k.len())).ok_or_else(|| anyhow!("the key in this file is damaged"))?;
        self.set_setting(KEY_SETTING, &hex::encode(key))?;
        Ok(())
    }

    /// Records a copy of `document` for `recipient` and returns it with its new ID.
    pub fn add_delivery(&self, document: &str, recipient: &str, note: &str, strength: f32) -> Result<Delivery> {
        if recipient.trim().is_empty() {
            return Err(anyhow!("who is the copy for?"));
        }
        self.conn.execute(
            "INSERT INTO deliveries (document, recipient, note, created_at, algo, strength) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![document, recipient.trim(), note, now(), crate::forensic::ALGO_VERSION as i64, strength as f64],
        )?;
        let id = self.conn.last_insert_rowid();
        if id <= 0 || id > u32::MAX as i64 {
            return Err(anyhow!("out of delivery numbers"));
        }
        Ok(self.get_delivery(id as u32)?.expect("just inserted"))
    }

    /// The number the next delivery will get (names of files made before it is recorded).
    pub fn next_delivery_id(&self) -> Result<u32> {
        let seq: Option<i64> = self.conn.query_row("SELECT seq FROM sqlite_sequence WHERE name = 'deliveries'", [], |r| r.get(0)).optional()?;
        Ok(seq.unwrap_or(0) as u32 + 1)
    }

    /// Notes the file made for a delivery.
    pub fn set_delivery_output(&self, id: u32, output: &str) -> Result<()> {
        self.conn.execute("UPDATE deliveries SET output = ?1 WHERE id = ?2", rusqlite::params![output, id as i64])?;
        Ok(())
    }

    /// Forgets a delivery (a copy that could not be made).
    pub fn remove_delivery(&self, id: u32) -> Result<()> {
        self.conn.execute("DELETE FROM deliveries WHERE id = ?1", [id as i64])?;
        Ok(())
    }

    pub fn get_delivery(&self, id: u32) -> Result<Option<Delivery>> {
        Ok(self
            .conn
            .query_row("SELECT id, document, recipient, note, output, created_at, algo, strength FROM deliveries WHERE id = ?1", [id as i64], row)
            .optional()?)
    }

    /// Every delivery, the newest first.
    pub fn list_deliveries(&self) -> Result<Vec<Delivery>> {
        let mut st = self.conn.prepare("SELECT id, document, recipient, note, output, created_at, algo, strength FROM deliveries ORDER BY id DESC")?;
        let rows = st.query_map([], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// What a leaked picture turned out to be.
#[derive(Debug, Clone, Serialize)]
pub struct Trace {
    pub detection: crate::forensic::Detection,
    /// who the copy went to; none when the ID is not in this library (a different library, or a forged mark)
    pub delivery: Option<Delivery>,
}

impl Library {
    /// Reads the delivery ID from a grey picture and finds the copy it belongs to.
    pub fn trace_luma(&self, luma: &[f32], w: usize, h: usize) -> Result<Option<Trace>> {
        let key = self.forensic_key()?;
        let Some(detection) = crate::forensic::detect(luma, w, h, &key) else { return Ok(None) };
        let delivery = self.get_delivery(detection.id)?;
        Ok(Some(Trace { detection, delivery }))
    }
}

#[cfg(feature = "pdf-edit")]
impl Library {
    /// Makes a copy of the PDF `src` for `recipient` in `out_dir`, with a watermark that names the delivery, and
    /// records it. `src` is not changed.
    pub fn deliver_pdf(&self, src: &std::path::Path, recipient: &str, note: &str, out_dir: &std::path::Path, strength: f32) -> Result<Delivery> {
        let key = self.forensic_key()?;
        let name = src.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "copy".into());
        let d = self.add_delivery(&src.to_string_lossy(), recipient, note, strength)?;
        let who: String = recipient.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let out = out_dir.join(format!("{name}.{who}.{}.pdf", d.id));
        let made = std::fs::create_dir_all(out_dir).map_err(anyhow::Error::from).and_then(|_| crate::pdf_edit::forensic_copy(src, &out, d.id, &key, strength));
        if let Err(e) = made {
            let _ = self.remove_delivery(d.id);
            return Err(e);
        }
        self.set_delivery_output(d.id, &out.to_string_lossy())?;
        Ok(self.get_delivery(d.id)?.expect("just inserted"))
    }

    /// Makes a copy of what the open session shows (edits included) for one recipient at `out`, records it, and puts
    /// the session back as it was, so the next recipient starts from the same document.
    pub fn deliver_session(&self, s: &mut crate::pdf_edit::EditSession, recipient: &str, note: &str, out: &std::path::Path, strength: f32) -> Result<Delivery> {
        let key = self.forensic_key()?;
        let d = self.add_delivery(s.source(), recipient, note, strength)?;
        let base = s.revision();
        let made = crate::pdf_edit::forensic_apply(s, d.id, &key, strength).and_then(|_| s.save_as(&out.to_string_lossy()));
        while s.revision() != base && s.can_undo() {
            s.undo();
        }
        if let Err(e) = made {
            let _ = self.remove_delivery(d.id);
            return Err(e);
        }
        self.set_delivery_output(d.id, &out.to_string_lossy())?;
        Ok(self.get_delivery(d.id)?.expect("just inserted"))
    }

    /// One watermarked copy per `(recipient, note)` of what the session shows, into `out_dir`
    /// (`<name>.<recipient>.<id>.pdf`). A recipient whose copy fails is reported and the others still get theirs.
    pub fn deliver_batch(&self, s: &mut crate::pdf_edit::EditSession, recipients: &[(String, String)], out_dir: &std::path::Path, strength: f32) -> Result<Vec<Result<Delivery>>> {
        std::fs::create_dir_all(out_dir)?;
        let stem = std::path::Path::new(s.source()).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "copy".into());
        let mut out = Vec::new();
        for (who, note) in recipients {
            let safe: String = who.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
            // the ID is part of the name and only known once recorded: name the file after the next free number
            let next = self.next_delivery_id()?;
            let path = out_dir.join(format!("{stem}.{safe}.{next}.pdf"));
            out.push(self.deliver_session(s, who, note, &path, strength));
        }
        Ok(out)
    }

    /// Reads the delivery ID from a picture file (PNG, JPEG, …) and finds the copy it belongs to.
    pub fn trace_image(&self, path: &std::path::Path) -> Result<Option<Trace>> {
        let img = image::open(path).map_err(|e| anyhow!("cannot read {}: {e}", path.display()))?.to_luma8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let luma: Vec<f32> = img.as_raw().iter().map(|v| *v as f32).collect();
        self.trace_luma(&luma, w, h)
    }

    /// Traces a leaked file: a picture (screenshot) directly, a PDF page by page (rendered, as a screenshot would be)
    /// until a watermark is read.
    pub fn trace_file(&self, path: &std::path::Path) -> Result<Option<Trace>> {
        let is_pdf = path.extension().map(|e| e.to_string_lossy().eq_ignore_ascii_case("pdf")).unwrap_or(false);
        if !is_pdf {
            return self.trace_image(path);
        }
        // rendered uncached: a cache keyed by session and revision would hand back another file's page
        let bytes = std::fs::read(path)?;
        let pages = crate::pdf_edit::EditSession::open(0, &path.to_string_lossy())?.page_count()?;
        for page in 0..pages {
            let png = crate::preview::pdf::render_page_png(&bytes, page, 1.5)?;
            let img = image::load_from_memory(&png)?.to_luma8();
            let (w, h) = (img.width() as usize, img.height() as usize);
            let luma: Vec<f32> = img.as_raw().iter().map(|v| *v as f32).collect();
            if let Some(t) = self.trace_luma(&luma, w, h)? {
                return Ok(Some(t));
            }
        }
        Ok(None)
    }
}

/// A small PNG of a file given to the leak tracer: the first page of a PDF, or the picture itself (shrunk to fit
/// 1000 pixels). For showing what is being checked.
#[cfg(feature = "pdf-edit")]
pub fn trace_preview(path: &std::path::Path) -> Result<Vec<u8>> {
    let is_pdf = path.extension().map(|e| e.to_string_lossy().eq_ignore_ascii_case("pdf")).unwrap_or(false);
    if is_pdf {
        // rendered uncached, like in `trace_file`
        return crate::preview::pdf::render_page_png(&std::fs::read(path)?, 0, 1.0);
    }
    let mut img = image::open(path).map_err(|e| anyhow!("cannot read {}: {e}", path.display()))?;
    if img.width().max(img.height()) > 1000 {
        img = img.resize(1000, 1000, image::imageops::FilterType::Triangle);
    }
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)?;
    Ok(out)
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn the_watermark_key_is_exported_and_imported() {
        let a = Library::open_in_memory().unwrap();
        let b = Library::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("xms-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("key.txt");
        a.export_forensic_key(file.to_str().unwrap()).unwrap();
        assert_ne!(a.forensic_key().unwrap(), b.forensic_key().unwrap());
        b.import_forensic_key(file.to_str().unwrap()).unwrap();
        assert_eq!(a.forensic_key().unwrap(), b.forensic_key().unwrap());
        assert_eq!(a.forensic_key_id().unwrap(), b.forensic_key_id().unwrap());
        // anything else is refused and the key stays
        let bad = dir.join("bad.txt");
        std::fs::write(&bad, "hello\n00").unwrap();
        assert!(b.import_forensic_key(bad.to_str().unwrap()).is_err());
        std::fs::write(&bad, format!("{KEY_FILE_HEADER}\nzz\n")).unwrap();
        assert!(b.import_forensic_key(bad.to_str().unwrap()).is_err());
        assert_eq!(a.forensic_key().unwrap(), b.forensic_key().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
