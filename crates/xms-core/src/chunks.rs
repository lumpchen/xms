//! The text of every document cut into chunks (a few sentences each) and kept in the `chunks` table:
//! the units that answering a question searches, and that get an embedding vector later.

use anyhow::Result;
use rusqlite::params;

use crate::ask::Passage;
use crate::db::Library;

/// A chunk is about this long, never cut inside a sentence unless the sentence is longer than `UNIT_MAX`.
pub(crate) const CHUNK_CHARS: usize = 450;
pub(crate) const UNIT_MAX: usize = 300;
const OVERLAP_MAX: usize = 120;
/// Cosine similarity under which a chunk is not offered as related to a question, and how far below the
/// closest one a chunk may be (models differ in how similar unrelated texts look, so the gap matters more).
const MIN_SIMILARITY: f32 = 0.3;
const SIMILARITY_GAP: f32 = 0.12;

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

/// Sentences or clauses of `text` (whitespace already collapsed), each at most `UNIT_MAX` chars.
fn units(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut n = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        n += 1;
        let end = matches!(c, '。' | '！' | '？' | '；' | '!' | '?' | ';') || (c == '.' && chars.get(i + 1).is_none_or(|n| n.is_whitespace()));
        if end || n >= UNIT_MAX {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
            n = 0;
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// `text` cut into chunks of about `CHUNK_CHARS` chars at sentence ends; a chunk starts with the last
/// sentence of the one before when that is short, so an answer on the border is not cut in two.
pub fn chunks(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    let mut last = String::new();
    let sep = |a: &str, b: &str| if a.chars().last().is_some_and(|c| !is_cjk(c) && !"。！？；，、".contains(c)) && b.chars().next().is_some_and(|c| !is_cjk(c)) { " " } else { "" };
    for u in units(text) {
        let ul = u.chars().count();
        if !cur.is_empty() && cur_len + ul > CHUNK_CHARS {
            out.push(std::mem::take(&mut cur));
            cur_len = 0;
            if last.chars().count() <= OVERLAP_MAX {
                cur = last.clone();
                cur_len = cur.chars().count();
            }
        }
        let s = sep(&cur, &u);
        cur.push_str(s);
        cur.push_str(&u);
        cur_len += s.len() + ul;
        last = u;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The chunks of a document's text as (page from 0 or None for formats without pages, number within the page, text).
pub(crate) fn chunk_rows(content: &str) -> Vec<(Option<usize>, usize, String)> {
    let paged = content.contains('\u{c}');
    let mut rows = Vec::new();
    for (i, page) in content.split('\u{c}').enumerate() {
        let text = page.split_whitespace().collect::<Vec<_>>().join(" ");
        for (k, c) in chunks(&text).into_iter().enumerate() {
            rows.push((paged.then_some(i), k, c));
        }
    }
    rows
}

/// Replaces the chunks of document `id` with those of `content`.
pub(crate) fn store_chunks(conn: &rusqlite::Connection, id: i64, content: &str) -> Result<()> {
    conn.execute("DELETE FROM chunks WHERE document_id = ?1", [id])?;
    let mut st = conn.prepare_cached("INSERT INTO chunks(document_id, page, seq, text) VALUES (?1, ?2, ?3, ?4)")?;
    for (page, seq, text) in chunk_rows(content) {
        st.execute(params![id, page.map(|p| p as i64), seq as i64, text])?;
    }
    Ok(())
}

/// A vector as the bytes kept in the database (f32, little endian).
pub fn encode_vec(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// The vector in bytes made by `encode_vec`.
pub fn decode_vec(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

impl Library {
    /// Chunks the documents indexed before chunks were kept (or whose chunks went missing), at most
    /// `limit` documents at a time, in small transactions. Returns how many documents were done.
    pub fn backfill_chunks(&self, limit: usize) -> Result<usize> {
        Ok(self.backfill_chunks_after(0, limit)?.0)
    }

    /// Like [`Library::backfill_chunks`] but only looks at documents with an id above `after`, and also
    /// returns the last id it handled. A document whose text yields no chunk stays "missing" forever, so
    /// callers that loop must continue from that id instead of asking again from the start (which never ends).
    pub fn backfill_chunks_after(&self, after: i64, limit: usize) -> Result<(usize, i64)> {
        let ids: Vec<i64> = {
            let mut st = self.conn.prepare(
                "SELECT d.id FROM documents d WHERE d.status = 'ok' AND d.id > ?2
                 AND NOT EXISTS (SELECT 1 FROM chunks c WHERE c.document_id = d.id)
                 AND EXISTS (SELECT 1 FROM doc_fts f WHERE f.rowid = d.id AND f.content <> '')
                 ORDER BY d.id LIMIT ?1",
            )?;
            let rows = st.query_map(params![limit as i64, after], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for id in &ids {
            let content: String = self.conn.query_row("SELECT content FROM doc_fts WHERE rowid = ?1", [id], |r| r.get(0))?;
            let tx = self.conn.unchecked_transaction()?;
            store_chunks(&tx, *id, &content)?;
            tx.commit()?;
        }
        Ok((ids.len(), ids.last().copied().unwrap_or(after)))
    }

    /// Up to `limit` chunks that have no vector from `model` yet: (chunk id, text).
    pub fn chunks_to_embed(&self, model: &str, limit: usize) -> Result<Vec<(i64, String)>> {
        let mut st = self.conn.prepare(
            "SELECT c.id, c.text FROM chunks c WHERE c.vec IS NULL OR c.model IS NOT ?1 ORDER BY c.id LIMIT ?2",
        )?;
        let rows = st.query_map(params![model, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Keeps the vectors `model` made for chunks (chunk id, vector).
    pub fn store_vectors(&self, model: &str, vectors: &[(i64, Vec<f32>)]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut st = tx.prepare_cached("UPDATE chunks SET model = ?2, vec = ?3 WHERE id = ?1")?;
            for (id, v) in vectors {
                st.execute(params![id, model, encode_vec(v)])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The `k` chunks whose vector from `model` is closest to `query` (a unit vector), closest first, with
    /// their similarity; chunks that are hardly related (below `MIN_SIMILARITY`, or `SIMILARITY_GAP` below the closest) are left out.
    pub fn nearest_chunks(&self, model: &str, query: &[f32], k: usize) -> Result<Vec<(f32, Passage)>> {
        let sql = format!(
            "SELECT c.document_id, d.name, c.page, c.text, c.vec FROM chunks c JOIN documents d ON d.id = c.document_id
             WHERE c.model = ?1 AND c.vec IS NOT NULL AND d.status = 'ok' AND {}",
            crate::db::VISIBLE
        );
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query([model])?;
        // (similarity, row) of the best so far, best first
        let mut best: Vec<(f32, Passage)> = Vec::with_capacity(k + 1);
        while let Some(r) = rows.next()? {
            let blob: Vec<u8> = r.get(4)?;
            if blob.len() != query.len() * 4 {
                continue;
            }
            let sim: f32 = blob.chunks_exact(4).zip(query).map(|(c, q)| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) * q).sum();
            if sim < MIN_SIMILARITY || (best.len() == k && sim <= best[k - 1].0) {
                continue;
            }
            let page: Option<i64> = r.get(2)?;
            let p = Passage { doc_id: r.get(0)?, name: r.get(1)?, page: page.map(|p| p as usize), text: r.get(3)? };
            let at = best.iter().position(|(s, _)| sim > *s).unwrap_or(best.len());
            best.insert(at, (sim, p));
            best.truncate(k);
        }
        if let Some(top) = best.first().map(|b| b.0) {
            best.retain(|(s, _)| *s >= top - SIMILARITY_GAP);
        }
        Ok(best)
    }

    /// Every chunk holding a vector from `model`: (chunk id, text, vector bytes; see `decode_vec`).
    pub fn all_vectors(&self, model: &str) -> Result<Vec<(i64, String, Vec<u8>)>> {
        let mut st = self.conn.prepare("SELECT id, text, vec FROM chunks WHERE model = ?1 AND vec IS NOT NULL")?;
        let rows = st.query_map([model], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// (chunks with a vector from `model`, all chunks).
    pub fn embedding_counts(&self, model: &str) -> Result<(usize, usize)> {
        let (done, all): (i64, i64) = self.conn.query_row(
            "SELECT COALESCE(SUM(vec IS NOT NULL AND model = ?1), 0), COUNT(*) FROM chunks",
            [model],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((done as usize, all as usize))
    }

    /// Documents with text that are not chunked yet.
    pub fn count_unchunked(&self) -> Result<usize> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM documents d WHERE d.status = 'ok'
             AND NOT EXISTS (SELECT 1 FROM chunks c WHERE c.document_id = d.id)
             AND EXISTS (SELECT 1 FROM doc_fts f WHERE f.rowid = d.id AND f.content <> '')",
            [],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_end_at_sentences_and_overlap_by_one() {
        let text: String = (1..=120).map(|i| format!("这是第{i}句话，内容比较长一些。")).collect();
        let cs = chunks(&text);
        assert!(cs.len() > 2 && cs.iter().all(|c| c.chars().count() <= CHUNK_CHARS + 40), "{}", cs.len());
        assert!(cs.iter().all(|c| c.ends_with('。')));
        // the last sentence of a chunk opens the next
        let body = cs[0].trim_end_matches('。');
        let tail = &cs[0][body.rfind('。').map(|i| i + '。'.len_utf8()).unwrap_or(0)..];
        assert!(cs[1].starts_with(tail), "{tail} / {}", cs[1]);
        assert_eq!(chunks("   ").len(), 0);
    }

    #[test]
    fn a_very_long_sentence_is_cut() {
        let cs = chunks(&"字".repeat(1000));
        assert!(cs.len() >= 2 && cs.iter().all(|c| c.chars().count() <= CHUNK_CHARS + UNIT_MAX));
    }

    #[test]
    fn rows_carry_the_page_of_paged_text_only() {
        let r = chunk_rows("第一页。\u{c}第二页。");
        assert_eq!(r.iter().map(|(p, k, _)| (*p, *k)).collect::<Vec<_>>(), [(Some(0), 0), (Some(1), 0)]);
        let r = chunk_rows("没有分页。");
        assert_eq!(r.iter().map(|(p, k, _)| (*p, *k)).collect::<Vec<_>>(), [(None, 0)]);
    }

    #[test]
    fn documents_without_chunks_are_caught_up() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "第一句话。第二句话。").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
        lib.scan_source(sid).unwrap();
        // as a database from before chunks were kept
        lib.conn.execute("DELETE FROM chunks", []).unwrap();
        assert_eq!(lib.count_unchunked().unwrap(), 1);
        assert_eq!(lib.backfill_chunks(10).unwrap(), 1);
        assert_eq!(lib.table_row_count("chunks").unwrap(), 1);
        assert_eq!(lib.count_unchunked().unwrap(), 0);
        assert_eq!(lib.backfill_chunks(10).unwrap(), 0);
    }

    #[test]
    fn vectors_round_trip_and_are_counted_per_model() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "第一句话。第二句话。").unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
        lib.scan_source(sid).unwrap();
        assert_eq!(lib.embedding_counts("m1").unwrap(), (0, 1));
        let todo = lib.chunks_to_embed("m1", 10).unwrap();
        assert_eq!(todo.len(), 1);
        lib.store_vectors("m1", &[(todo[0].0, vec![0.5, -1.0, 2.0])]).unwrap();
        assert_eq!(lib.embedding_counts("m1").unwrap(), (1, 1));
        assert!(lib.chunks_to_embed("m1", 10).unwrap().is_empty());
        // another model starts again
        assert_eq!(lib.embedding_counts("m2").unwrap(), (0, 1));
        assert_eq!(lib.chunks_to_embed("m2", 10).unwrap().len(), 1);
        let blob: Vec<u8> = lib.conn.query_row("SELECT vec FROM chunks", [], |r| r.get(0)).unwrap();
        assert_eq!(decode_vec(&blob), [0.5, -1.0, 2.0]);
    }

    #[test]
    fn the_nearest_chunks_are_found_by_vector_and_the_unrelated_left_out() {
        let dir = tempfile::tempdir().unwrap();
        for (n, t) in [("a.txt", "甲的内容。"), ("b.txt", "乙的内容。"), ("c.txt", "丙的内容。")] {
            std::fs::write(dir.path().join(n), t).unwrap();
        }
        let mut lib = Library::open_in_memory().unwrap();
        let sid = lib.add_source(dir.path().to_str().unwrap(), &["txt".to_string()]).unwrap();
        lib.scan_source(sid).unwrap();
        let todo = lib.chunks_to_embed("m", 10).unwrap();
        let vec_of = |t: &str| match t {
            "甲的内容。" => vec![1.0, 0.0],
            "乙的内容。" => vec![0.95, 0.312],
            _ => vec![0.0, 1.0],
        };
        let rows: Vec<(i64, Vec<f32>)> = todo.iter().map(|(id, t)| (*id, vec_of(t))).collect();
        lib.store_vectors("m", &rows).unwrap();
        let hits = lib.nearest_chunks("m", &[1.0, 0.0], 5).unwrap();
        assert_eq!(hits.iter().map(|(_, p)| p.name.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        assert!((hits[1].0 - 0.95).abs() < 1e-6);
        assert_eq!(lib.nearest_chunks("m", &[1.0, 0.0], 1).unwrap().len(), 1);
        // 甲 (0.6 against the closest 0.82) is too far below the closest and is dropped
        assert_eq!(lib.nearest_chunks("m", &[0.6, 0.8], 5).unwrap().iter().map(|(_, p)| p.name.as_str()).collect::<Vec<_>>(), ["b.txt", "c.txt"]);
        // another model's vectors are not compared, nor ones of another size
        assert!(lib.nearest_chunks("other", &[1.0, 0.0], 5).unwrap().is_empty());
        assert!(lib.nearest_chunks("m", &[1.0, 0.0, 0.0], 5).unwrap().is_empty());
    }
}
