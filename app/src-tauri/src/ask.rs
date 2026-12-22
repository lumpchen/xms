//! Questions about the user's documents, answered by a local model from the best-matching passages.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use xms_core::ask::{build_messages, parse_keywords, rewrite_messages, Passage};
use xms_core::embed::Embedder;
use xms_core::llm::Llm;
use xms_core::Library;

use crate::embed::{embed_model, EmbedConfig};
use crate::models::{local_model, models_dir, LlmConfig};
use crate::{err, remote, with_lib, AppState, CmdResult};

/// Longest answer, in tokens.
const MAX_ANSWER_TOKENS: usize = 700;
/// Longest list of extra search words, in tokens.
const MAX_KEYWORD_TOKENS: usize = 60;

pub static CANCEL: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
/// The loaded model, kept between questions (loading takes seconds).
static MODEL: Mutex<Option<(PathBuf, Arc<Llm>)>> = Mutex::new(None);
/// The loaded embedding model.
static EMBEDDER: Mutex<Option<(PathBuf, Arc<Embedder>)>> = Mutex::new(None);

#[derive(Serialize)]
pub struct LlmStatus {
    /// "local" or "api"
    backend: String,
    /// what answers: the model file, or the online model and where it lives
    label: String,
    /// questions can be asked now
    ready: bool,
    /// for an online model: the host the questions are sent to
    host: Option<String>,
    /// the folder local models are kept in
    dir: String,
}

#[tauri::command]
pub async fn llm_status(state: State<'_, AppState>) -> CmdResult<LlmStatus> {
    let dir = models_dir(&state);
    let _ = std::fs::create_dir_all(&dir);
    let cfg = with_lib(&state, |l| Ok(LlmConfig::load(l))).await?;
    let dir_s = dir.to_string_lossy().into_owned();
    Ok(if cfg.use_api() {
        LlmStatus { backend: "api".into(), label: cfg.api.model.clone(), ready: cfg.api.complete(), host: Some(cfg.api.host()), dir: dir_s }
    } else {
        let m = local_model(&cfg, &dir);
        LlmStatus { backend: "local".into(), label: m.as_ref().and_then(|p| p.file_stem()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), ready: m.is_some(), host: None, dir: dir_s }
    })
}

/// Lets go of the loaded model if it is `path` (Windows cannot delete a file that is in use).
pub fn forget_model(path: &std::path::Path) {
    if let Ok(mut slot) = MODEL.lock() {
        if slot.as_ref().is_some_and(|(p, _)| p == path) {
            *slot = None;
        }
    }
}

#[tauri::command]
pub fn ask_cancel() {
    CANCEL.store(true, Ordering::Relaxed);
}

/// The vector of `question` and the name of the model that made it, if an embedding model is on and the
/// documents already have vectors from it. Any trouble only means going without.
fn question_vector(lib: &Library, dir: &std::path::Path, question: &str) -> Option<(String, Vec<f32>)> {
    let cfg = EmbedConfig::load(lib);
    let path = embed_model(&cfg, dir).filter(|_| cfg.enabled)?;
    let name = path.file_stem()?.to_string_lossy().into_owned();
    if lib.embedding_counts(&name).ok()?.0 == 0 {
        return None;
    }
    let emb = {
        let mut slot = EMBEDDER.lock().ok()?;
        match slot.as_ref() {
            Some((p, e)) if *p == path => e.clone(),
            _ => {
                let e = Arc::new(Embedder::load(&path).ok()?);
                *slot = Some((path, e.clone()));
                e
            }
        }
    };
    let v = emb.embed(&[question.to_string()]).ok()?.pop()?;
    Some((name, v))
}

/// Lets go of the loaded embedding model if it is `path`.
pub fn forget_embedder(path: &std::path::Path) {
    if let Ok(mut slot) = EMBEDDER.lock() {
        if slot.as_ref().is_some_and(|(p, _)| p == path) {
            *slot = None;
        }
    }
}

/// The model that is set up to answer: a local one (loaded once and kept) or an online one.
pub struct Chatter {
    local: Option<Arc<Llm>>,
    api: crate::remote::ApiConfig,
}

impl Chatter {
    pub fn open(cfg: &LlmConfig, dir: &std::path::Path) -> Result<Self, String> {
        let local = if cfg.use_api() {
            None
        } else {
            let path = local_model(cfg, dir).ok_or_else(|| "还没有选择模型。请在“设置 → 模型”里下载或选择一个模型，或配置在线接口".to_string())?;
            let mut slot = MODEL.lock().map_err(err)?;
            Some(match slot.as_ref() {
                Some((p, m)) if *p == path => m.clone(),
                _ => {
                    let m = Arc::new(Llm::load(&path).map_err(err)?);
                    *slot = Some((path, m.clone()));
                    m
                }
            })
        };
        Ok(Self { local, api: cfg.api.clone() })
    }

    /// Runs the conversation; `send` gets the answer piece by piece and returns false to stop.
    pub fn chat(&self, messages: &[(String, String)], max: usize, send: &mut dyn FnMut(&str) -> bool) -> Result<String, String> {
        match &self.local {
            Some(llm) => llm.chat(messages, max, &CANCEL, send).map_err(err),
            None => remote::chat(&self.api, messages, max, &CANCEL, send).map_err(err),
        }
    }
}

#[derive(Serialize)]
pub struct Answer {
    passages: Vec<Passage>,
    text: String,
}

/// Answer `question`. The passages are sent first (event `ask-sources`), then the answer piece by piece
/// (event `ask-token`); both carry `id` so the page can ignore a question it has moved on from.
#[tauri::command]
pub async fn ask(app: AppHandle, state: State<'_, AppState>, id: u64, question: String, lang: String) -> CmdResult<Answer> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("上一个问题还在回答中".into());
    }
    CANCEL.store(false, Ordering::Relaxed);
    let db = state.db.clone();
    let dir = models_dir(&state);
    let r = tauri::async_runtime::spawn_blocking(move || -> Result<Answer, String> {
        let lib = Library::open(&db).map_err(err)?;
        let cfg = LlmConfig::load(&lib);
        // the model that answers also rewrites the question into search words
        let model = Chatter::open(&cfg, &dir)?;
        let chat = |messages: &[(String, String)], max: usize, send: &mut dyn FnMut(&str) -> bool| model.chat(messages, max, send);
        // a failed rewrite only costs the extra words
        let keywords = chat(&rewrite_messages(&question), MAX_KEYWORD_TOKENS, &mut |_| true).map(|a| parse_keywords(&a)).unwrap_or_default();
        // the question's vector, when the documents have vectors from an embedding model
        let query = question_vector(&lib, &dir.join("embed"), &question);
        let _ = app.emit("ask-keywords", serde_json::json!({ "id": id, "keywords": keywords, "semantic": query.is_some() }));
        let passages = lib.retrieve_with(&question, &keywords, query.as_ref().map(|(m, v)| (m.as_str(), v.as_slice()))).map_err(err)?;
        drop(lib);
        let _ = app.emit("ask-sources", serde_json::json!({ "id": id, "passages": passages }));
        if passages.is_empty() {
            return Ok(Answer { passages, text: String::new() });
        }
        let messages = build_messages(&question, &passages, &lang);
        let text = chat(&messages, MAX_ANSWER_TOKENS, &mut |piece| {
            let _ = app.emit("ask-token", serde_json::json!({ "id": id, "text": piece }));
            true
        })?;
        // kept so the question can be found and reused later (a stopped or empty answer is not worth keeping)
        if !text.trim().is_empty() && !CANCEL.load(Ordering::Relaxed) {
            if let Ok(lib) = Library::open(&db) {
                let backend = if cfg.use_api() { "api" } else { "local" };
                let _ = lib.add_ask(&question, &text, &serde_json::json!(passages), backend);
            }
        }
        Ok(Answer { passages, text })
    })
    .await
    .map_err(err);
    BUSY.store(false, Ordering::SeqCst);
    r?
}

/// Answer `question` from document `doc_id` alone (the chat beside an open document). Events as for `ask`.
#[tauri::command]
pub async fn ask_document(app: AppHandle, state: State<'_, AppState>, id: u64, doc_id: i64, question: String, lang: String) -> CmdResult<Answer> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("上一个问题还在回答中".into());
    }
    CANCEL.store(false, Ordering::Relaxed);
    let db = state.db.clone();
    let dir = models_dir(&state);
    let r = tauri::async_runtime::spawn_blocking(move || -> Result<Answer, String> {
        let lib = Library::open(&db).map_err(err)?;
        let cfg = LlmConfig::load(&lib);
        let model = Chatter::open(&cfg, &dir)?;
        let passages = lib.document_passages(doc_id, &question).map_err(err)?;
        drop(lib);
        let _ = app.emit("ask-sources", serde_json::json!({ "id": id, "passages": passages }));
        if passages.is_empty() {
            return Ok(Answer { passages, text: String::new() });
        }
        let text = model.chat(&build_messages(&question, &passages, &lang), MAX_ANSWER_TOKENS, &mut |piece| {
            let _ = app.emit("ask-token", serde_json::json!({ "id": id, "text": piece }));
            true
        })?;
        Ok(Answer { passages, text })
    })
    .await
    .map_err(err);
    BUSY.store(false, Ordering::SeqCst);
    r?
}

// ---- history ----

/// Past questions with their answers, newest first; `filter` keeps those whose question or answer contains it.
#[tauri::command]
pub async fn ask_history(state: State<'_, AppState>, filter: String, limit: i64) -> CmdResult<Vec<xms_core::history::AskEntry>> {
    with_lib(&state, move |l| l.list_asks(&filter, limit)).await
}

#[tauri::command]
pub async fn ask_history_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    with_lib(&state, move |l| l.delete_ask(id)).await
}

#[tauri::command]
pub async fn ask_history_clear(state: State<'_, AppState>) -> CmdResult<()> {
    with_lib(&state, |l| l.clear_asks()).await
}

/// Recent searches, latest first; `filter` keeps those that contain it.
#[tauri::command]
pub async fn search_history(state: State<'_, AppState>, filter: String, limit: i64) -> CmdResult<Vec<String>> {
    with_lib(&state, move |l| l.list_searches(&filter, limit)).await
}

#[tauri::command]
pub async fn search_history_add(state: State<'_, AppState>, query: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.add_search(&query)).await
}

#[tauri::command]
pub async fn search_history_delete(state: State<'_, AppState>, query: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.delete_search(&query)).await
}

#[tauri::command]
pub async fn search_history_clear(state: State<'_, AppState>) -> CmdResult<()> {
    with_lib(&state, |l| l.clear_searches()).await
}
