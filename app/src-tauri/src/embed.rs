//! The embedding model: which one is used, its downloads, and the background job that gives every
//! chunk of text a vector (so that questions can later be matched by meaning, not only by words).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use xms_core::embed::Embedder;
use xms_core::Library;

use crate::models::{fetch, file_size, gguf_files, models_dir, LlmConfig, ModelInfo};
use crate::{err, with_lib, AppState, CmdResult};

const SETTING: &str = "embed";
/// Chunks embedded per step (and per progress report).
const BATCH: usize = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedConfig {
    /// make vectors (when there is a model)
    #[serde(default = "yes")]
    pub enabled: bool,
    /// the chosen `.gguf` file; none = the first one in the embedding folder
    #[serde(default)]
    pub path: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for EmbedConfig {
    fn default() -> Self {
        Self { enabled: true, path: None }
    }
}

impl EmbedConfig {
    pub fn load(lib: &Library) -> Self {
        lib.get_setting(SETTING).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn save(&self, lib: &Library) -> anyhow::Result<()> {
        lib.set_setting(SETTING, &serde_json::to_string(self)?)
    }
}

/// Embedding models live apart from the chat models, which are found by looking in the models folder.
pub fn embed_dir(state: &AppState) -> PathBuf {
    models_dir(state).join("embed")
}

/// The embedding model file to run: the chosen one, else the first in the folder.
pub fn embed_model(cfg: &EmbedConfig, dir: &Path) -> Option<PathBuf> {
    cfg.path.as_deref().map(PathBuf::from).filter(|p| p.is_file()).or_else(|| gguf_files(dir).into_iter().next())
}

struct Entry {
    id: &'static str,
    name: &'static str,
    file: &'static str,
    path: &'static str,
    size: u64,
    desc: &'static str,
}

/// Sizes are those of the files on the host.
const CATALOG: &[Entry] = &[
    Entry {
        id: "bge-m3",
        name: "BGE-M3 (Q8_0)",
        file: "bge-m3-q8_0.gguf",
        path: "ggml-org/bge-m3-Q8_0-GGUF/resolve/main/bge-m3-q8_0.gguf",
        size: 634_553_760,
        desc: "中英文都好，支持长文本，推荐",
    },
    Entry {
        id: "bge-small-zh",
        name: "BGE-small-zh v1.5 (Q8_0)",
        file: "bge-small-zh-v1.5-q8_0.gguf",
        path: "CompendiumLabs/bge-small-zh-v1.5-gguf/resolve/main/bge-small-zh-v1.5-q8_0.gguf",
        size: 26_472_640,
        desc: "很小很快，只适合中文文档",
    },
];

#[derive(Serialize)]
pub struct EmbedList {
    dir: String,
    models: Vec<ModelInfo>,
}

#[tauri::command]
pub async fn list_embed_models(state: State<'_, AppState>) -> CmdResult<EmbedList> {
    let dir = embed_dir(&state);
    let _ = std::fs::create_dir_all(&dir);
    let cfg = with_lib(&state, |l| Ok(EmbedConfig::load(l))).await?;
    let active = embed_model(&cfg, &dir);
    let is_active = |p: &Path| active.as_deref() == Some(p);
    let mut models = Vec::new();
    for e in CATALOG {
        let p = dir.join(e.file);
        let have = p.is_file() && file_size(&p) == e.size;
        models.push(ModelInfo {
            id: e.id.into(),
            name: e.name.into(),
            desc: e.desc.into(),
            size: e.size,
            downloaded: have,
            path: have.then(|| p.to_string_lossy().into_owned()),
            active: have && is_active(&p),
            custom: false,
        });
    }
    let mut others = gguf_files(&dir);
    if let Some(p) = cfg.path.as_deref().map(PathBuf::from).filter(|p| p.is_file()) {
        others.push(p);
    }
    for p in others {
        if CATALOG.iter().any(|e| p == dir.join(e.file)) || models.iter().any(|m| m.path.as_deref() == Some(&*p.to_string_lossy())) {
            continue;
        }
        models.push(ModelInfo {
            id: p.to_string_lossy().into_owned(),
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            desc: p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(),
            size: file_size(&p),
            downloaded: true,
            path: Some(p.to_string_lossy().into_owned()),
            active: is_active(&p),
            custom: true,
        });
    }
    Ok(EmbedList { dir: dir.to_string_lossy().into_owned(), models })
}

#[tauri::command]
pub async fn get_embed_config(state: State<'_, AppState>) -> CmdResult<EmbedConfig> {
    with_lib(&state, |l| Ok(EmbedConfig::load(l))).await
}

#[tauri::command]
pub async fn set_embed_config(app: AppHandle, state: State<'_, AppState>, config: EmbedConfig) -> CmdResult<EmbedConfig> {
    let config = EmbedConfig { path: config.path.filter(|p| !p.trim().is_empty()), ..config };
    let c = config.clone();
    with_lib(&state, move |l| c.save(l)).await?;
    restart(&app, state.db.clone());
    Ok(config)
}

#[tauri::command]
pub async fn download_embed_model(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let e = CATALOG.iter().find(|e| e.id == id).ok_or("unknown model")?;
    let hf = with_lib(&state, |l| Ok(LlmConfig::load(l).hf_endpoint)).await?;
    fetch(app.clone(), id, hf, e.path, embed_dir(&state), e.file, e.size).await?;
    restart(&app, state.db.clone());
    Ok(())
}

#[tauri::command]
pub async fn delete_embed_model(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let dir = embed_dir(&state);
    let p = PathBuf::from(&path);
    if p.parent() != Some(dir.as_path()) || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")) {
        return Err("只能删除模型文件夹里的模型".into());
    }
    // the job may have the file open (Windows cannot delete it then)
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || stop_and_wait()).await.map_err(err)?;
    crate::ask::forget_embedder(&p);
    std::fs::remove_file(&p).map_err(err)?;
    let _ = std::fs::remove_file(p.with_extension("gguf.part"));
    spawn(&app, db);
    Ok(())
}

#[derive(Serialize)]
pub struct EmbedStatus {
    /// the model that makes vectors, when there is one and it is switched on
    model: Option<String>,
    done: usize,
    total: usize,
    running: bool,
}

#[tauri::command]
pub async fn embed_status(state: State<'_, AppState>) -> CmdResult<EmbedStatus> {
    let dir = embed_dir(&state);
    with_lib(&state, move |l| {
        let cfg = EmbedConfig::load(l);
        let name = if cfg.enabled { embed_model(&cfg, &dir).and_then(|p| p.file_stem().map(|n| n.to_string_lossy().into_owned())) } else { None };
        let (done, total) = match &name {
            Some(n) => l.embedding_counts(n)?,
            None => (0, 0),
        };
        Ok(EmbedStatus { model: name, done, total, running: RUNNING.load(Ordering::SeqCst) })
    })
    .await
}

// ---- the background job ----

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

/// Starts the job unless it is running: it ends when every chunk has a vector.
pub fn spawn(app: &AppHandle, db: PathBuf) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&app, &db)));
        RUNNING.store(false, Ordering::SeqCst);
        let msg = match r {
            Ok(Ok(())) => None,
            Ok(Err(e)) => Some(e.to_string()),
            Err(_) => Some("embedding crashed".to_string()),
        };
        let _ = app.emit("embed-finished", serde_json::json!({ "error": msg }));
    });
}

fn stop_and_wait() {
    STOP.store(true, Ordering::SeqCst);
    for _ in 0..600 {
        if !RUNNING.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The model or its setting changed: stop the job, then start it again.
pub fn restart(app: &AppHandle, db: PathBuf) {
    let app = app.clone();
    std::thread::spawn(move || {
        stop_and_wait();
        spawn(&app, db);
    });
}

fn run(app: &AppHandle, db: &Path) -> anyhow::Result<()> {
    let lib = Library::open(db)?;
    let cfg = EmbedConfig::load(&lib);
    let dir = db.parent().map(|p| p.join("models").join("embed")).unwrap_or_default();
    let Some(path) = embed_model(&cfg, &dir).filter(|_| cfg.enabled) else {
        return Ok(());
    };
    if lib.chunks_to_embed(&path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), 1)?.is_empty() {
        return Ok(());
    }
    let emb = Embedder::load(&path)?;
    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        let todo = lib.chunks_to_embed(&emb.name, BATCH)?;
        if todo.is_empty() {
            break;
        }
        let texts: Vec<String> = todo.iter().map(|(_, t)| t.clone()).collect();
        let vecs = emb.embed(&texts)?;
        let rows: Vec<(i64, Vec<f32>)> = todo.iter().map(|(id, _)| *id).zip(vecs).collect();
        lib.store_vectors(&emb.name, &rows)?;
        let (done, total) = lib.embedding_counts(&emb.name)?;
        let _ = app.emit("embed-progress", serde_json::json!({ "done": done, "total": total }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_unique_ids_and_files() {
        for (i, a) in CATALOG.iter().enumerate() {
            assert!(a.size > 10_000_000 && a.file.ends_with(".gguf") && a.path.ends_with(a.file), "{}", a.id);
            for b in &CATALOG[i + 1..] {
                assert!(a.id != b.id && a.file != b.file);
            }
        }
    }

    #[test]
    fn the_config_defaults_to_on_and_old_values_load() {
        let lib = Library::open_in_memory().unwrap();
        assert!(EmbedConfig::load(&lib).enabled);
        lib.set_setting(SETTING, r#"{"enabled":false}"#).unwrap();
        let c = EmbedConfig::load(&lib);
        assert!(!c.enabled && c.path.is_none());
    }

    #[test]
    fn the_chosen_file_wins_then_the_first_in_the_folder() {
        let d = std::env::temp_dir().join(format!("xms-embed-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("b.gguf"), b"x").unwrap();
        std::fs::write(d.join("a.gguf"), b"x").unwrap();
        let mut cfg = EmbedConfig::default();
        assert_eq!(embed_model(&cfg, &d), Some(d.join("a.gguf")));
        cfg.path = Some(d.join("b.gguf").to_string_lossy().into_owned());
        assert_eq!(embed_model(&cfg, &d), Some(d.join("b.gguf")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
