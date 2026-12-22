//! Question answering over the indexed documents: find the passages that bear on a question
//! (full-text index, no model needed) and turn them into a prompt for a local model.

use anyhow::Result;

use crate::chunks::{chunks, is_cjk};
use crate::db::Library;

/// A page (or the start of the text, for formats without pages) the answer should be drawn from.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Passage {
    pub doc_id: i64,
    pub name: String,
    /// page from 0, for formats that have pages
    pub page: Option<usize>,
    pub text: String,
}

/// Documents looked at, chunks kept from each, and the text sent to the model in all (kept well inside its context).
const DOCS_CONSIDERED: usize = 10;
const CHUNKS_PER_DOC: usize = 3;
const TOTAL_CHARS: usize = 5000;
const MAX_TERMS: usize = 24;
/// Chunks asked of the vector search.
const NEAREST: usize = 12;


/// Words of a question that say nothing about the subject.
const ZH_FILLER: &[&str] = &[
    "请问", "什么时候", "什么", "怎么样", "怎么", "如何", "为什么", "是否", "是不是", "有没有", "多少", "哪些", "哪个", "哪里", "几个", "能不能", "可以", "一下", "告诉我", "帮我", "吗", "呢", "的", "了", "是",
];
const EN_STOP: &[&str] = &[
    "the", "and", "for", "are", "was", "were", "what", "which", "who", "whom", "how", "why", "when", "where", "does", "did", "can", "could", "would", "should", "with", "from", "that", "this", "these", "those", "about", "into", "have", "has", "had", "its", "not", "you", "your", "please", "tell",
];

/// Search terms for a natural-language question: the Latin words that carry meaning, and every
/// three-character window of the Chinese runs (the index is a trigram one), and two-character runs
/// as they are. At most 14.
pub fn question_terms(question: &str) -> Vec<String> {
    let mut q = question.to_lowercase();
    for w in ZH_FILLER {
        q = q.replace(w, " ");
    }
    let mut out: Vec<String> = Vec::new();
    let mut push = |t: String| {
        if !out.contains(&t) {
            out.push(t);
        }
    };
    let chars: Vec<char> = q.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            let start = i;
            while i < chars.len() && is_cjk(chars[i]) {
                i += 1;
            }
            let run = &chars[start..i];
            if run.len() < 3 {
                // too short for the trigram index: kept for scoring pages, and for a scan when nothing else is left
                if run.len() == 2 {
                    push(run.iter().collect());
                }
            } else {
                for w in run.windows(3) {
                    push(w.iter().collect());
                }
            }
        } else if c.is_alphanumeric() {
            let start = i;
            while i < chars.len() && chars[i].is_alphanumeric() && !is_cjk(chars[i]) {
                i += 1;
            }
            let w: String = chars[start..i].iter().collect();
            if w.chars().count() >= 3 && !EN_STOP.contains(&w.as_str()) {
                push(w);
            }
        } else {
            i += 1;
        }
    }
    out.truncate(14);
    out
}

fn fts_quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

/// Extra search words from the model's answer to `rewrite_messages`: split at anything that is not part
/// of a word, bullets and numbering dropped, at most 8.
pub fn parse_keywords(answer: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in answer.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.')) {
        let w = w.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
        let n = w.chars().count();
        if n < 2 || n > 20 || w.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(w)) {
            out.push(w.to_string());
        }
        if out.len() == 8 {
            break;
        }
    }
    out
}

/// The chat messages that ask a model for search words that bridge the wording of `question` and of the documents.
pub fn rewrite_messages(question: &str) -> Vec<(String, String)> {
    let system = "你是检索助手。根据用户的问题，列出 6 到 10 个可能出现在相关文档原文中的检索词：\
        问题里的关键词，加上它们的同义词、近义词和文档里常用的正式说法。每个词 2 到 6 个字，不要写句子，\
        只输出检索词，用空格分隔，不要解释，不要编号。\
        例：问题“合同什么时候到期？”→ 合同 有效期 期限 到期 终止 续签 届满";
    vec![("system".into(), system.into()), ("user".into(), question.to_string())]
}

impl Library {
    /// The passages most likely to answer `question`.
    pub fn retrieve(&self, question: &str) -> Result<Vec<Passage>> {
        self.retrieve_with(question, &[], None)
    }

    /// Like `retrieve`, also searching for `extra` words (synonyms of the question's, say) and, given
    /// `query` (the embedding model's name and the question's vector), for the chunks whose meaning is
    /// closest. The two lists are merged by rank, so a chunk that both find comes first.
    pub fn retrieve_with(&self, question: &str, extra: &[String], query: Option<(&str, &[f32])>) -> Result<Vec<Passage>> {
        let by_words = self.keyword_passages(question, extra)?;
        let Some((model, vec)) = query else {
            return Ok(fit(by_words));
        };
        let by_meaning = self.nearest_chunks(model, vec, NEAREST)?;
        if by_meaning.is_empty() {
            return Ok(fit(by_words));
        }
        // reciprocal rank fusion: each list gives 1 / (60 + rank)
        let mut merged: Vec<(f64, Passage)> = Vec::new();
        let mut add = |rank: usize, p: Passage| {
            let w = 1.0 / (60.0 + rank as f64);
            match merged.iter_mut().find(|(_, q)| q.doc_id == p.doc_id && q.page == p.page && q.text == p.text) {
                Some((s, _)) => *s += w,
                None => merged.push((w, p)),
            }
        };
        for (r, p) in by_words.into_iter().enumerate() {
            add(r, p);
        }
        for (r, (_, p)) in by_meaning.into_iter().enumerate() {
            add(r, p);
        }
        merged.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(fit(merged.into_iter().map(|(_, p)| p).collect()))
    }

    /// The passages of one document that bear on `question`. A question that asks for the whole (a summary, an
    /// outline) or that names nothing the document holds gets passages spread over the whole document, in order;
    /// any other gets the chunks holding the most of its words, in the order they stand in the document.
    pub fn document_passages(&self, id: i64, question: &str) -> Result<Vec<Passage>> {
        let Some(doc) = self.get_document(id)? else { return Ok(vec![]) };
        let content = self.get_content(id)?.unwrap_or_default();
        let paged = content.contains('\u{c}');
        let terms = question_terms(question);
        // (score, page, chunk text), in document order
        let mut all: Vec<(usize, usize, String)> = Vec::new();
        let pages: Vec<&str> = content.split('\u{c}').collect();
        let header = running_header(&pages);
        for (i, page) in pages.iter().enumerate() {
            let page = match &header {
                Some(h) => strip_header(page, h),
                None => page,
            };
            let text = page.split_whitespace().collect::<Vec<_>>().join(" ");
            for chunk in chunks(&text) {
                let low = chunk.to_lowercase();
                let score = terms.iter().filter(|t| low.contains(t.as_str())).count();
                all.push((score, i, chunk));
            }
        }
        let hits = all.iter().filter(|c| c.0 > 0).count();
        let mut picked: Vec<usize> = Vec::new();
        let mut total = 0;
        if is_overview(question) || hits < 2 {
            // the start of every page, thinned evenly when they do not all fit
            let mut firsts: Vec<usize> = Vec::new();
            let mut last_page = usize::MAX;
            for (k, c) in all.iter().enumerate() {
                if c.1 != last_page {
                    last_page = c.1;
                    firsts.push(k);
                }
            }
            // a page that holds little (a cover, a divider) tells the model nothing: leave it out unless nothing else is left
            let rich: Vec<usize> = firsts.iter().copied().filter(|&k| all[k].2.chars().count() >= 150).collect();
            if !rich.is_empty() {
                firsts = rich;
            }
            let each = firsts.iter().map(|&k| all[k].2.chars().count()).max().unwrap_or(1).max(1);
            let room = (TOTAL_CHARS / each).max(1);
            let step = firsts.len().div_ceil(room).max(1);
            picked = firsts.into_iter().step_by(step).collect();
        } else {
            let mut order: Vec<usize> = (0..all.len()).filter(|&k| all[k].0 > 0).collect();
            order.sort_by(|&a, &b| all[b].0.cmp(&all[a].0).then(a.cmp(&b)));
            for k in order {
                let n = all[k].2.chars().count();
                if total + n > TOTAL_CHARS && !picked.is_empty() {
                    continue;
                }
                total += n;
                picked.push(k);
            }
            picked.sort();
        }
        Ok(picked.into_iter().map(|k| Passage { doc_id: id, name: doc.name.clone(), page: paged.then_some(all[k].1), text: all[k].2.clone() }).collect())
    }

    /// The chunks that hold the question's words, best first: the best documents by relevance are cut
    /// into chunks and those holding the most of the terms kept; words of the question itself count double.
    fn keyword_passages(&self, question: &str, extra: &[String]) -> Result<Vec<Passage>> {
        let asked = question_terms(question);
        let mut terms = asked.clone();
        for w in extra {
            for t in question_terms(w) {
                if !terms.contains(&t) {
                    terms.push(t);
                }
            }
        }
        terms.truncate(MAX_TERMS);
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let long: Vec<&String> = terms.iter().filter(|t| t.chars().count() >= 3).collect();
        let short: Vec<&String> = terms.iter().filter(|t| t.chars().count() < 3).collect();
        let mut docs: Vec<(i64, String, String)> = Vec::new();
        if !long.is_empty() {
            let sql = format!("SELECT d.id, d.name, f.content FROM doc_fts f JOIN documents d ON d.id = f.rowid WHERE doc_fts MATCH ?1 ORDER BY bm25(doc_fts, 5.0, 1.0) LIMIT {DOCS_CONSIDERED}");
            let q = long.iter().map(|t| fts_quote(t)).collect::<Vec<_>>().join(" OR ");
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map([q], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                docs.push(row?);
            }
        }
        if docs.is_empty() && !short.is_empty() {
            // the index cannot look up words of under three characters: a scan, newest documents first
            let like = |t: &String| format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
            let wheres = short.iter().map(|_| "f.content LIKE ? ESCAPE '\\'").collect::<Vec<_>>().join(" OR ");
            let sql = format!("SELECT d.id, d.name, f.content FROM doc_fts f JOIN documents d ON d.id = f.rowid WHERE {wheres} ORDER BY d.indexed_at DESC LIMIT {DOCS_CONSIDERED}");
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map(rusqlite::params_from_iter(short.iter().map(|t| like(t))), |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                docs.push(row?);
            }
        }
        // (score, rank of the document, passage)
        let mut found: Vec<(usize, usize, Passage)> = Vec::new();
        for (rank, (doc_id, name, content)) in docs.into_iter().enumerate() {
            let paged = content.contains('\u{c}');
            // (score, page, chunk number, text)
            let mut best: Vec<(usize, usize, usize, String)> = Vec::new();
            for (i, page) in content.split('\u{c}').enumerate() {
                let text = page.split_whitespace().collect::<Vec<_>>().join(" ");
                if text.is_empty() {
                    continue;
                }
                for (k, chunk) in chunks(&text).into_iter().enumerate() {
                    let low = chunk.to_lowercase();
                    let score: usize = terms.iter().filter(|t| low.contains(t.as_str())).map(|t| if asked.contains(t) { 2 } else { 1 }).sum();
                    if score > 0 {
                        best.push((score, i, k, chunk));
                    }
                }
            }
            best.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            for (score, i, _, text) in best.into_iter().take(CHUNKS_PER_DOC) {
                found.push((score, rank, Passage { doc_id, name: name.clone(), page: paged.then_some(i), text }));
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(found.into_iter().map(|(_, _, p)| p).collect())
    }
}

/// The line that opens most pages (a running title such as "Financial Report of the company IBM on 2011"), by its
/// letters and digits alone, so that text read from a scan with its spaces missing still matches.
fn running_header(pages: &[&str]) -> Option<String> {
    let key = |l: &str| l.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect::<String>();
    let mut count: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for p in pages {
        if let Some(l) = p.lines().map(str::trim).find(|l| !l.is_empty()) {
            let k = key(l);
            if k.chars().count() >= 8 {
                *count.entry(k).or_default() += 1;
            }
        }
    }
    count.into_iter().filter(|(_, n)| *n >= 3 && *n * 3 >= pages.len()).max_by_key(|(_, n)| *n).map(|(k, _)| k)
}

/// `page` without its first line when that line is the running header `header` (see [`running_header`]).
fn strip_header<'a>(page: &'a str, header: &str) -> &'a str {
    let trimmed = page.trim_start();
    let (first, rest) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
    let k: String = first.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect();
    if k == header { rest } else { page }
}

/// A question about the document as a whole rather than about something in it.
fn is_overview(question: &str) -> bool {
    let q = question.to_lowercase();
    ["summar", "overview", "outline", "key point", "main point", "tl;dr", "tldr", "what is this", "what's this", "总结", "概括", "摘要", "概述", "主要内容", "讲什么", "讲了什么", "大意", "要点", "梗概", "归纳"].iter().any(|w| q.contains(w))
}

/// The best of `passages` (in order) that fit in what is sent to the model.
fn fit(passages: Vec<Passage>) -> Vec<Passage> {
    let mut total = 0;
    let mut out = Vec::new();
    for p in passages {
        let n = p.text.chars().count();
        if total + n > TOTAL_CHARS && !out.is_empty() {
            continue;
        }
        total += n;
        out.push(p);
    }
    out
}

/// The chat messages (role, text) that ask the model `question` about `passages`, to be answered in
/// the interface language `lang` ("en" for English, anything else Chinese).
pub fn build_messages(question: &str, passages: &[Passage], lang: &str) -> Vec<(String, String)> {
    let en = lang == "en";
    let system = if en {
        "You are a document Q&A assistant. Answer only from the sources the user provides; do not use outside knowledge. \
         If the sources do not contain the answer, reply \"No relevant content was found in the documents.\" \
         Be concise, and after each sentence you use, cite the source by its number in brackets, such as [1]. \
         Always write your answer in English, even when the sources or the question are in another language: translate what you quote, and never write Chinese."
    } else {
        "你是文档问答助手。只根据用户提供的资料回答问题，不要使用资料以外的知识。\
         如果资料里没有答案，就回答“资料中没有找到相关内容”。\
         回答要简洁，并在用到的句子后用 [编号] 标注来源，例如 [1]。\
         无论资料或问题是什么语言，答案都必须用简体中文书写：引用的内容要翻译成中文，不要写英文句子（人名、产品名等专有名词可保留原文）。"
    };
    let mut user = String::from(if en { "Sources:\n" } else { "资料：\n" });
    for (i, p) in passages.iter().enumerate() {
        let at = p.page.map(|n| if en { format!(", page {}", n + 1) } else { format!("，第 {} 页", n + 1) }).unwrap_or_default();
        user.push_str(&format!("[{}] 《{}》{}\n{}\n\n", i + 1, p.name, at, p.text));
    }
    // a question about the whole: the sources are only samples of it (and text read from a scan can be rough)
    if is_overview(question) {
        user.push_str(&if en {
            "(These are excerpts taken from across the document, and scanned text may be rough. Summarize what they say; do not refuse because they are partial.)\n".to_string()
        } else {
            "（以上是从整份文档各处摘出的片段，扫描文字可能有些错乱。请概括这些片段讲了什么，不要因为片段不完整就拒绝回答。）\n".to_string()
        });
    }
    // a small model forgets the language it was told at the start: say it again next to the question
    if en {
        user.push_str(&format!("Question: {question}\n(Write the answer in English only, and cite the source number such as [1] after each sentence.)"));
    } else {
        user.push_str(&format!("问题：{question}\n（答案只能用简体中文书写，并在每句话后用 [编号] 标注来源，例如 [1]。）"));
    }
    vec![("system".into(), system.into()), ("user".into(), user)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_drop_filler_and_window_chinese_runs() {
        let t = question_terms("请问合同的有效期是什么时候？");
        assert_eq!(t, ["合同", "有效期"]);
        let t = question_terms("项目预算审批流程");
        assert_eq!(t, ["项目预", "目预算", "预算审", "算审批", "审批流", "批流程"]);
    }

    #[test]
    fn terms_keep_latin_words_without_stop_words() {
        assert_eq!(question_terms("What is the signature dictionary?"), ["signature", "dictionary"]);
    }

    #[test]
    fn overview_questions_are_recognised() {
        assert!(is_overview("Summarize this document"));
        assert!(is_overview("帮我总结一下"));
        assert!(!is_overview("What does SpyCloud say?"));
    }

    #[test]
    fn keywords_are_split_and_cleaned() {
        let k = parse_keywords("1. 有效期、期限，到期日\n- term; validity period 3");
        assert_eq!(k, ["有效期", "期限", "到期日", "term", "validity", "period"]);
        assert!(parse_keywords("").is_empty());
    }

    #[test]
    fn a_running_title_is_found_even_without_spaces_and_left_off_the_pages() {
        let pages = ["Financial Report of the company IBM on 2011\nA letter", "FinancialReportofthecompanyIBMon2011\nCash flow", "Financial Report of thecompany IBMon2011\nRoad map", "Cover only"];
        let h = running_header(&pages).expect("the title opens most pages");
        assert_eq!(strip_header(pages[1], &h).trim(), "Cash flow");
        assert_eq!(strip_header(pages[3], &h), "Cover only");
    }
}
