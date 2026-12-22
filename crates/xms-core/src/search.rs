use anyhow::Result;
use rusqlite::{params_from_iter, types::Value};

use crate::db::{row_to_doc, Library, DOC_COLS, VISIBLE};
use crate::model::{SearchHit, SearchQuery};

/// Terms shorter than this cannot be served by the trigram index.
const MIN_FTS_CHARS: usize = 3;

fn fts_quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

fn like_escape(term: &str) -> String {
    let t = term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{t}%")
}

/// `text` with every case-insensitive occurrence of any of `terms` wrapped in `<mark>…</mark>`
/// (overlapping or touching matches become one mark).
fn mark_terms(text: &str, terms: &[&str]) -> String {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let chars: Vec<char> = text.chars().collect();
    let low: Vec<char> = chars.iter().map(|c| fold(*c)).collect();
    let mut on = vec![false; chars.len()];
    for t in terms {
        let tl: Vec<char> = t.chars().map(fold).collect();
        if tl.is_empty() || tl.len() > low.len() {
            continue;
        }
        for i in 0..=low.len() - tl.len() {
            if low[i..i + tl.len()] == tl[..] {
                on[i..i + tl.len()].iter_mut().for_each(|b| *b = true);
            }
        }
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut open = false;
    for (c, m) in chars.iter().zip(&on) {
        if *m != open {
            out.push_str(if *m { "<mark>" } else { "</mark>" });
            open = *m;
        }
        out.push(*c);
    }
    if open {
        out.push_str("</mark>");
    }
    out
}

/// How many documents the "recently added" and "recently accessed" views hold.
pub const RECENT_LIMIT: i64 = 200;

impl Library {
    /// Notes that the user looked at a document just now.
    pub fn touch_document(&self, id: i64) -> Result<()> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        self.conn.execute(
            "INSERT INTO recent_access (document_id, accessed_at) VALUES (?1, ?2)
             ON CONFLICT(document_id) DO UPDATE SET accessed_at = excluded.accessed_at",
            rusqlite::params![id, now],
        )?;
        self.conn.execute(
            "DELETE FROM recent_access WHERE document_id NOT IN (SELECT document_id FROM recent_access ORDER BY accessed_at DESC LIMIT ?1)",
            [RECENT_LIMIT],
        )?;
        Ok(())
    }

    /// Where a query matches in one document: the first page holding the whole phrase (line breaks
    /// counting as spaces), else the first page holding every term, else the first holding any term; the
    /// page index (from 0) is `None` for text without page marks. Also a snippet from there with the terms
    /// marked. Built here because the index's `snippet()` takes seconds on big documents with many terms.
    fn best_match(&self, id: i64, terms: &[&str]) -> Result<Option<(Option<usize>, String)>> {
        use rusqlite::OptionalExtension;
        let content: Option<String> =
            self.conn.query_row("SELECT content FROM doc_fts WHERE rowid = ?1", [id], |r| r.get(0)).optional()?;
        let Some(content) = content else { return Ok(None) };
        if terms.is_empty() {
            return Ok(None);
        }
        let paged = content.contains('\u{c}');
        let low: Vec<String> = terms.iter().map(|t| t.to_lowercase()).collect();
        let longest = low.iter().max_by_key(|t| t.chars().count()).cloned().unwrap_or_default();
        let phrase = low.join(" ");
        let pages: Vec<String> = content.split('\u{c}').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
        let lower: Vec<String> = pages.iter().map(|p| p.to_lowercase()).collect();
        let pick = lower
            .iter()
            .position(|p| p.contains(&phrase))
            .map(|i| (i, phrase.clone()))
            .or_else(|| lower.iter().position(|p| low.iter().all(|t| p.contains(t.as_str()))).map(|i| (i, longest.clone())))
            .or_else(|| lower.iter().position(|p| p.contains(longest.as_str())).map(|i| (i, longest.clone())));
        let Some((i, anchor)) = pick else { return Ok(None) };
        let chars: Vec<char> = pages[i].chars().collect();
        let low_chars: Vec<char> = lower[i].chars().collect();
        let a: Vec<char> = anchor.chars().collect();
        let at = if low_chars.len() == chars.len() {
            (0..=low_chars.len().saturating_sub(a.len())).find(|&k| low_chars[k..].starts_with(&a)).unwrap_or(0)
        } else {
            0
        };
        let from = at.saturating_sub(40);
        let to = (at + a.len() + 120).min(chars.len());
        let text: String = chars[from..to].iter().collect();
        let snippet = format!("{}{}{}", if from > 0 { "…" } else { "" }, mark_terms(&text, terms), if to < chars.len() { "…" } else { "" });
        Ok(Some((paged.then_some(i), snippet)))
    }

    /// Local full-text search over file names and extracted content.
    ///
    /// All whitespace-separated terms must match (AND). Substring semantics, so
    /// Chinese queries work without a tokenizer. Short terms (<3 chars) use a
    /// slower LIKE scan.
    pub fn search(&self, q: &SearchQuery) -> Result<Vec<SearchHit>> {
        let terms: Vec<&str> = q.text.split_whitespace().collect();
        let use_fts = !terms.is_empty() && terms.iter().all(|t| t.chars().count() >= MIN_FTS_CHARS);

        let mut params: Vec<Value> = Vec::new();
        let mut wheres: Vec<String> = Vec::new();
        let (from, snippet, mut order);
        let mut score_order: Option<String> = None;

        if terms.is_empty() {
            from = "documents d".to_string();
            snippet = "NULL".to_string();
            order = "d.indexed_at DESC, d.id DESC";
        } else if use_fts {
            from = "doc_fts f JOIN documents d ON d.id = f.rowid".to_string();
            // several terms: the snippet is built afterwards (see `best_match`)
            snippet = if terms.len() > 1 { "NULL".to_string() } else { "snippet(doc_fts, 1, '<mark>', '</mark>', '…', 16)".to_string() };
            // BM25, a hit in the name weighing five times one in the text.
            order = "bm25(doc_fts, 5.0, 1.0)";
            let m = terms.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" ");
            wheres.push("doc_fts MATCH ?".into());
            params.push(Value::Text(m));
        } else {
            from = "doc_fts f JOIN documents d ON d.id = f.rowid".to_string();
            snippet = "substr(f.content, max(instr(lower(f.content), lower(?)) - 30, 1), 120)".into();
            // Relevance without BM25 (which the index cannot give for short terms): per term, a name hit
            // counts 20 and each occurrence in the text 1 (up to 20, counted in the first 200 000 chars).
            let per_term = "(CASE WHEN instr(lower(f.name), lower(?)) > 0 THEN 20 ELSE 0 END
                 + MIN((length(substr(f.content, 1, 200000)) - length(replace(lower(substr(f.content, 1, 200000)), lower(?), ''))) / MAX(length(?), 1), 20))";
            score_order = Some(format!("({}) DESC, d.indexed_at DESC, d.id DESC", vec![per_term; terms.len()].join(" + ")));
            order = "";
            // snippet placeholder comes first in the SELECT list
            params.push(Value::Text(terms[0].to_string()));
            for t in &terms {
                wheres.push("(f.name LIKE ? ESCAPE '\\' OR f.content LIKE ? ESCAPE '\\')".into());
                params.push(Value::Text(like_escape(t)));
                params.push(Value::Text(like_escape(t)));
            }
        }

        wheres.push(VISIBLE.to_string());
        match q.scope.as_deref() {
            Some("added") => {
                wheres.push(format!("d.id IN (SELECT id FROM documents ORDER BY id DESC LIMIT {RECENT_LIMIT})"));
                if terms.is_empty() {
                    order = "d.id DESC";
                }
            }
            Some("accessed") => {
                wheres.push("d.id IN (SELECT document_id FROM recent_access)".into());
                if terms.is_empty() {
                    order = "(SELECT accessed_at FROM recent_access WHERE document_id = d.id) DESC";
                }
            }
            Some("duplicates") => {
                // files whose content hash is shared by another visible file (empty files and unhashed ones don't count)
                wheres.push(
                    "d.hash <> '' AND d.size > 0 AND d.hash IN (
                         SELECT x.hash FROM documents x
                         WHERE x.hash <> '' AND x.size > 0
                           AND EXISTS (SELECT 1 FROM sources s WHERE s.id = x.source_id AND s.removing = 0)
                         GROUP BY x.hash HAVING COUNT(*) > 1)"
                        .into(),
                );
                // biggest wasted space first; the copies of one file stay together
                order = "d.size DESC, d.hash, d.path";
                score_order = None;
            }
            // a processing state: "status:error", "status:pending"…
            Some(other) if other.starts_with("status:") => {
                wheres.push("d.status = ?".into());
                params.push(Value::Text(other["status:".len()..].to_string()));
            }
            _ => {}
        }
        if let Some(ext) = &q.ext {
            wheres.push("d.ext = ?".into());
            params.push(Value::Text(ext.trim_start_matches('.').to_lowercase()));
        }
        for tag in &q.tags {
            wheres.push(
                "EXISTS (SELECT 1 FROM document_tags dt JOIN tags t ON t.id = dt.tag_id
                         WHERE dt.document_id = d.id AND t.name = ?)"
                    .into(),
            );
            params.push(Value::Text(tag.clone()));
        }

        // An explicit sort replaces the relevance order (not the duplicates view, which keeps copies together).
        let dir = if q.desc { "DESC" } else { "ASC" };
        let sort_sql = match q.sort.as_deref() {
            _ if q.scope.as_deref() == Some("duplicates") => None,
            Some("name") => Some(format!("d.name COLLATE NOCASE {dir}, d.id")),
            Some("size") => Some(format!("d.size {dir}, d.name COLLATE NOCASE, d.id")),
            Some("mtime") => Some(format!("d.mtime {dir}, d.id")),
            Some("added") => Some(format!("d.indexed_at {dir}, d.id")),
            Some("type") => Some(format!("d.ext {dir}, d.name COLLATE NOCASE, d.id")),
            _ => None,
        };
        let order_sql = match &score_order {
            _ if sort_sql.is_some() => sort_sql.as_deref().unwrap(),
            Some(s) => {
                for t in &terms {
                    params.extend([Value::Text(t.to_string()), Value::Text(t.to_string()), Value::Text(t.to_string())]);
                }
                s.as_str()
            }
            None => order,
        };
        let limit = if q.limit == 0 { 50 } else { q.limit };
        params.push(Value::Integer(limit as i64));
        params.push(Value::Integer(q.offset as i64));

        let where_sql = if wheres.is_empty() { String::new() } else { format!("WHERE {}", wheres.join(" AND ")) };
        let sql = format!(
            "SELECT {DOC_COLS}, {snippet} FROM {from} {where_sql} ORDER BY {order_sql} LIMIT ? OFFSET ?"
        );

        let mut stmt = self.conn.prepare(&sql)?;
        let mut hits: Vec<SearchHit> = stmt
            .query_map(params_from_iter(params.iter()), |r| {
                Ok(SearchHit { doc: row_to_doc(r)?, snippet: r.get(16)?, page: None })
            })?
            .collect::<rusqlite::Result<_>>()?;
        for h in &mut hits {
            // The LIKE path's snippet is plain text: mark every term in it, as the index does for longer ones.
            if !use_fts {
                if let Some(s) = h.snippet.take() {
                    h.snippet = Some(mark_terms(&s, &terms));
                }
            }
            h.doc.tags = self.doc_tags(h.doc.id)?;
            let paged = matches!(h.doc.ext.as_str(), "pdf" | "docx" | "pptx" | "xlsx");
            if paged || terms.len() > 1 {
                if let Some((page, snippet)) = self.best_match(h.doc.id, &terms)? {
                    h.page = page.filter(|_| paged);
                    if terms.len() > 1 {
                        h.snippet = Some(snippet);
                    }
                }
            }
        }
        Ok(hits)
    }
}
