//! What the user asked and searched for, kept in the library so a question or search can be found and reused.

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use crate::db::Library;

/// One answered question: the answer and the passages it was drawn from are kept as they were shown.
#[derive(Debug, Clone, Serialize)]
pub struct AskEntry {
    pub id: i64,
    pub question: String,
    pub answer: String,
    /// the passages as JSON (the same shape the Q&A dialog receives)
    pub passages: serde_json::Value,
    pub backend: String,
    pub created_at: i64,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// `text` as a LIKE pattern that matches it anywhere (the wildcards in it match themselves).
fn contains(text: &str) -> String {
    let mut p = String::from("%");
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            p.push('\\');
        }
        p.push(c);
    }
    p.push('%');
    p
}

/// Questions kept at most (the oldest go first) and searches kept at most.
const MAX_ASKS: i64 = 500;
const MAX_SEARCHES: i64 = 200;

impl Library {
    pub fn add_ask(&self, question: &str, answer: &str, passages: &serde_json::Value, backend: &str) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO ask_history (question, answer, passages, backend, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![question, answer, passages.to_string(), backend, now()],
        )?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("DELETE FROM ask_history WHERE id NOT IN (SELECT id FROM ask_history ORDER BY id DESC LIMIT ?1)", [MAX_ASKS])?;
        Ok(id)
    }

    /// Newest first; `filter` keeps the entries whose question or answer contains it.
    pub fn list_asks(&self, filter: &str, limit: i64) -> Result<Vec<AskEntry>> {
        let f = filter.trim();
        let mut st = self.conn.prepare(
            "SELECT id, question, answer, passages, backend, created_at FROM ask_history
             WHERE ?1 = '' OR question LIKE ?2 ESCAPE '\\' OR answer LIKE ?2 ESCAPE '\\'
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![f, contains(f), limit.clamp(1, 500)], |r| {
            let passages: String = r.get(3)?;
            Ok(AskEntry {
                id: r.get(0)?,
                question: r.get(1)?,
                answer: r.get(2)?,
                passages: serde_json::from_str(&passages).unwrap_or(serde_json::Value::Array(vec![])),
                backend: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_ask(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM ask_history WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_asks(&self) -> Result<()> {
        self.conn.execute("DELETE FROM ask_history", [])?;
        Ok(())
    }

    /// Remembers a search; the same text again only moves it to the top.
    pub fn add_search(&self, query: &str) -> Result<()> {
        let q = query.trim();
        if q.chars().count() < 2 || q.len() > 200 {
            return Ok(());
        }
        self.conn.execute(
            // last_at is a running count, not a time: searches typed within one second still keep their order
            "INSERT INTO search_history (query, last_at, uses) VALUES (?1, (SELECT COALESCE(MAX(last_at), 0) + 1 FROM search_history), 1)
             ON CONFLICT(query) DO UPDATE SET last_at = (SELECT MAX(last_at) + 1 FROM search_history), uses = uses + 1",
            params![q],
        )?;
        self.conn.execute("DELETE FROM search_history WHERE query NOT IN (SELECT query FROM search_history ORDER BY last_at DESC LIMIT ?1)", [MAX_SEARCHES])?;
        Ok(())
    }

    /// Latest first; `filter` keeps the searches that contain it.
    pub fn list_searches(&self, filter: &str, limit: i64) -> Result<Vec<String>> {
        let f = filter.trim();
        let mut st = self.conn.prepare("SELECT query FROM search_history WHERE ?1 = '' OR query LIKE ?2 ESCAPE '\\' ORDER BY last_at DESC, rowid DESC LIMIT ?3")?;
        let rows = st.query_map(params![f, contains(f), limit.clamp(1, 200)], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_search(&self, query: &str) -> Result<()> {
        self.conn.execute("DELETE FROM search_history WHERE query = ?1", [query])?;
        Ok(())
    }

    pub fn clear_searches(&self) -> Result<()> {
        self.conn.execute("DELETE FROM search_history", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::db::Library;

    #[test]
    fn questions_and_searches_are_kept_found_and_removed() {
        let lib = Library::open_in_memory().unwrap();
        let p = serde_json::json!([{ "doc_id": 1, "name": "a.pdf", "page": null, "text": "x" }]);
        let a = lib.add_ask("合同的有效期是多久？", "三年。[1]", &p, "local").unwrap();
        lib.add_ask("Who is Josef Veider?", "A man.", &p, "local").unwrap();
        assert_eq!(lib.list_asks("", 10).unwrap().len(), 2);
        assert_eq!(lib.list_asks("", 10).unwrap()[0].question, "Who is Josef Veider?", "newest first");
        assert_eq!(lib.list_asks("有效期", 10).unwrap().len(), 1, "found by the question");
        assert_eq!(lib.list_asks("三年", 10).unwrap().len(), 1, "found by the answer");
        assert_eq!(lib.list_asks("100%", 10).unwrap().len(), 0, "a wildcard matches only itself");
        assert_eq!(lib.list_asks("", 10).unwrap()[1].passages[0]["name"], "a.pdf");
        lib.delete_ask(a).unwrap();
        assert_eq!(lib.list_asks("", 10).unwrap().len(), 1);

        lib.add_search("合同").unwrap();
        lib.add_search("invoice").unwrap();
        lib.add_search("合同").unwrap();
        lib.add_search("x").unwrap(); // too short
        assert_eq!(lib.list_searches("", 10).unwrap(), ["合同", "invoice"], "a repeat moves to the top, once");
        assert_eq!(lib.list_searches("inv", 10).unwrap(), ["invoice"]);
        lib.delete_search("invoice").unwrap();
        lib.clear_searches().unwrap();
        assert!(lib.list_searches("", 10).unwrap().is_empty());
    }
}
