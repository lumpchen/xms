use anyhow::{anyhow, Result};
use rusqlite::params;

use crate::db::Library;
use crate::model::Tag;

impl Library {
    /// Create a tag, or return the existing one (names are case-insensitive).
    /// Use `/` in names for hierarchy, e.g. `finance/invoice`.
    pub fn create_tag(&self, name: &str, color: Option<&str>) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() {
            return Err(anyhow!("tag name must not be empty"));
        }
        self.conn.execute(
            "INSERT INTO tags(name, color) VALUES (?1, ?2)
             ON CONFLICT(name) DO UPDATE SET color = COALESCE(excluded.color, tags.color)",
            params![name, color],
        )?;
        Ok(self.conn.query_row("SELECT id FROM tags WHERE name = ?1", [name], |r| r.get(0))?)
    }

    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.id, t.name, t.color, COUNT(dt.document_id)
             FROM tags t
             LEFT JOIN document_tags dt ON dt.tag_id = t.id
                  AND EXISTS (SELECT 1 FROM documents d JOIN sources s ON s.id = d.source_id
                              WHERE d.id = dt.document_id AND s.removing = 0)
             GROUP BY t.id ORDER BY t.name",
        )?;
        let tags = stmt
            .query_map([], |r| {
                Ok(Tag { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, count: r.get(3)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tags)
    }

    pub fn delete_tag(&self, tag_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM tags WHERE id = ?1", [tag_id])?;
        Ok(())
    }

    pub fn tag_document(&self, doc_id: i64, tag_name: &str) -> Result<()> {
        let tag_id = self.create_tag(tag_name, None)?;
        self.conn.execute(
            "INSERT OR IGNORE INTO document_tags(document_id, tag_id) VALUES (?1, ?2)",
            params![doc_id, tag_id],
        )?;
        Ok(())
    }

    pub fn untag_document(&self, doc_id: i64, tag_name: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM document_tags WHERE document_id = ?1
             AND tag_id = (SELECT id FROM tags WHERE name = ?2)",
            params![doc_id, tag_name],
        )?;
        Ok(())
    }
}
