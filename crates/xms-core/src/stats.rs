//! Counts of what is indexed, per folder: for the settings page that shows the state of the library.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::OptionalExtension;

use crate::db::Library;
use crate::model::{BigFile, FailedFile, SourceStats, Tally};

const FAILED_SHOWN: i64 = 20;

impl Library {
    /// How many (visible) documents there are of each format, most first.
    pub fn format_counts(&self) -> Result<Vec<(String, i64)>> {
        let sql = format!("SELECT d.ext, COUNT(*) FROM documents d WHERE {} GROUP BY d.ext ORDER BY COUNT(*) DESC, d.ext", crate::db::VISIBLE);
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// How many (visible) documents are in each processing state, most first.
    pub fn status_counts(&self) -> Result<Vec<(String, i64)>> {
        let sql = format!("SELECT d.status, COUNT(*) FROM documents d WHERE {} GROUP BY d.status ORDER BY COUNT(*) DESC", crate::db::VISIBLE);
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Statistics of every folder (not those being removed), in the order of `list_sources`.
    pub fn source_stats(&self) -> Result<Vec<SourceStats>> {
        let mut formats: HashMap<i64, Vec<Tally>> = HashMap::new();
        {
            let mut st = self.conn.prepare("SELECT source_id, ext, COUNT(*), COALESCE(SUM(size), 0) FROM documents GROUP BY source_id, ext ORDER BY COUNT(*) DESC, ext")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, Tally { key: r.get(1)?, files: r.get(2)?, bytes: r.get(3)? })))?;
            for row in rows {
                let (sid, t) = row?;
                formats.entry(sid).or_default().push(t);
            }
        }
        let mut statuses: HashMap<i64, Vec<Tally>> = HashMap::new();
        {
            let mut st = self.conn.prepare("SELECT source_id, status, COUNT(*), COALESCE(SUM(size), 0) FROM documents GROUP BY source_id, status ORDER BY COUNT(*) DESC")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, Tally { key: r.get(1)?, files: r.get(2)?, bytes: r.get(3)? })))?;
            for row in rows {
                let (sid, t) = row?;
                statuses.entry(sid).or_default().push(t);
            }
        }
        let mut out = Vec::new();
        for s in self.list_sources()? {
            let formats = formats.remove(&s.id).unwrap_or_default();
            let largest = self
                .conn
                .query_row("SELECT id, name, size FROM documents WHERE source_id = ?1 ORDER BY size DESC LIMIT 1", [s.id], |r| Ok(BigFile { id: r.get(0)?, name: r.get(1)?, size: r.get(2)? }))
                .optional()?;
            let failed = {
                let mut st = self.conn.prepare("SELECT id, name, error FROM documents WHERE source_id = ?1 AND status = 'error' ORDER BY indexed_at DESC, id DESC LIMIT ?2")?;
                let rows = st.query_map(rusqlite::params![s.id, FAILED_SHOWN], |r| Ok(FailedFile { id: r.get(0)?, name: r.get(1)?, error: r.get(2)? }))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            out.push(SourceStats {
                source_id: s.id,
                files: formats.iter().map(|t| t.files).sum(),
                bytes: formats.iter().map(|t| t.bytes).sum(),
                formats,
                statuses: statuses.remove(&s.id).unwrap_or_default(),
                largest,
                failed,
            });
        }
        Ok(out)
    }
}
