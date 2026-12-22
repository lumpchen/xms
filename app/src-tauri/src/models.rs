//! Which model answers questions: its configuration, the catalog of local models that can be
//! downloaded, and the downloads themselves.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use xms_core::Library;

use crate::remote::{self, ApiConfig};
use crate::{err, with_lib, AppState, CmdResult};

const SETTING: &str = "llm";
const DEFAULT_HF: &str = "https://huggingface.co";
/// A public mirror of Hugging Face for networks that cannot reach it (mainland China); same paths, same files.
pub const MIRROR_HF: &str = "https://hf-mirror.com";

/// What is saved (in the library's settings table).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// "local" or "api"
    #[serde(default = "local")]
    pub mode: String,
    /// the chosen `.gguf` file; none = the first one in the models folder
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub api: ApiConfig,
    /// where model files are downloaded from
    #[serde(default = "default_hf")]
    pub hf_endpoint: String,
}

fn local() -> String {
    "local".into()
}
fn default_hf() -> String {
    DEFAULT_HF.into()
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self { mode: local(), local_path: None, api: ApiConfig::default(), hf_endpoint: default_hf() }
    }
}

impl LlmConfig {
    pub fn load(lib: &Library) -> LlmConfig {
        lib.get_setting(SETTING).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    fn save(&self, lib: &Library) -> Result<()> {
        lib.set_setting(SETTING, &serde_json::to_string(self)?)
    }

    pub fn use_api(&self) -> bool {
        self.mode == "api"
    }
}

pub fn models_dir(state: &AppState) -> PathBuf {
    state.db.parent().map(|p| p.join("models")).unwrap_or_else(|| PathBuf::from("models"))
}

pub(crate) fn gguf_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")));
    files.sort();
    files
}

/// The local model file to run: the chosen one, else `XMS_LLM_MODEL`, else the first in the models folder.
pub fn local_model(cfg: &LlmConfig, dir: &Path) -> Option<PathBuf> {
    if let Some(p) = cfg.local_path.as_deref().map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Ok(p) = std::env::var("XMS_LLM_MODEL") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    gguf_files(dir).into_iter().next()
}

// ---- catalog ----

struct Entry {
    id: &'static str,
    name: &'static str,
    file: &'static str,
    /// path on the Hugging Face host
    path: &'static str,
    size: u64,
    desc: &'static str,
}

/// Instruction-tuned GGUF models that run on a CPU. Sizes are those of the files on the host.
const CATALOG: &[Entry] = &[
    Entry {
        id: "qwen2.5-1.5b",
        name: "Qwen2.5 1.5B Instruct (Q4_K_M)",
        file: "qwen2.5-1.5b-instruct-q4_k_m.gguf",
        path: "Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf",
        size: 1_117_320_736,
        desc: "最小最快，中文可用，适合简单问答",
    },
    Entry {
        id: "qwen2.5-3b",
        name: "Qwen2.5 3B Instruct (Q4_K_M)",
        file: "qwen2.5-3b-instruct-q4_k_m.gguf",
        path: "Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf",
        size: 2_104_932_768,
        desc: "速度和质量比较均衡，推荐",
    },
    Entry {
        id: "qwen2.5-7b",
        name: "Qwen2.5 7B Instruct (Q4_K_M)",
        file: "Qwen2.5-7B-Instruct-Q4_K_M.gguf",
        path: "bartowski/Qwen2.5-7B-Instruct-GGUF/resolve/main/Qwen2.5-7B-Instruct-Q4_K_M.gguf",
        size: 4_683_074_240,
        desc: "回答最好，但在 CPU 上较慢，需要约 8 GB 内存",
    },
];

#[derive(Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub desc: String,
    /// bytes of the whole file
    pub size: u64,
    pub downloaded: bool,
    /// full path when it is on disk
    pub path: Option<String>,
    /// this is the file that answers questions
    pub active: bool,
    /// not from the catalog: a file found in the models folder or chosen by the user
    pub custom: bool,
}

#[derive(Serialize)]
pub struct ModelList {
    dir: String,
    models: Vec<ModelInfo>,
}

pub(crate) fn file_size(p: &Path) -> u64 {
    std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

#[tauri::command]
pub async fn list_models(state: State<'_, AppState>) -> CmdResult<ModelList> {
    let dir = models_dir(&state);
    let _ = std::fs::create_dir_all(&dir);
    let cfg = with_lib(&state, |l| Ok(LlmConfig::load(l))).await?;
    let active = local_model(&cfg, &dir);
    let is_active = |p: &Path| active.as_deref() == Some(p);
    let mut models = Vec::new();
    let mut known: Vec<PathBuf> = Vec::new();
    for e in CATALOG {
        let p = dir.join(e.file);
        let have = p.is_file() && file_size(&p) == e.size;
        if have {
            known.push(p.clone());
        }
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
    // other files: in the models folder, or chosen from elsewhere
    let mut others = gguf_files(&dir);
    if let Some(p) = cfg.local_path.as_deref().map(PathBuf::from).filter(|p| p.is_file()) {
        others.push(p);
    }
    for p in others {
        // a catalog file that is incomplete is not listed twice
        if known.contains(&p) || CATALOG.iter().any(|e| p == dir.join(e.file)) || models.iter().any(|m| m.path.as_deref() == Some(&*p.to_string_lossy())) {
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
    Ok(ModelList { dir: dir.to_string_lossy().into_owned(), models })
}

// ---- config commands ----

#[derive(Serialize)]
pub struct ApiView {
    provider: String,
    base_url: String,
    model: String,
    has_key: bool,
}

#[derive(Serialize)]
pub struct ConfigView {
    mode: String,
    local_path: Option<String>,
    api: ApiView,
    hf_endpoint: String,
}

fn view(c: &LlmConfig) -> ConfigView {
    ConfigView {
        mode: c.mode.clone(),
        local_path: c.local_path.clone(),
        api: ApiView { provider: c.api.provider.clone(), base_url: c.api.base_url.clone(), model: c.api.model.clone(), has_key: !c.api.key.is_empty() },
        hf_endpoint: c.hf_endpoint.clone(),
    }
}

#[derive(Deserialize)]
pub struct ApiInput {
    provider: String,
    base_url: String,
    model: String,
    /// none keeps the saved key; an empty string removes it
    key: Option<String>,
}

#[derive(Deserialize)]
pub struct ConfigInput {
    mode: String,
    local_path: Option<String>,
    api: ApiInput,
    hf_endpoint: String,
}

#[tauri::command]
pub async fn get_llm_config(state: State<'_, AppState>) -> CmdResult<ConfigView> {
    with_lib(&state, |l| Ok(view(&LlmConfig::load(l)))).await
}

#[tauri::command]
pub async fn set_llm_config(state: State<'_, AppState>, config: ConfigInput) -> CmdResult<ConfigView> {
    with_lib(&state, move |l| {
        let old = LlmConfig::load(l);
        let hf = config.hf_endpoint.trim().trim_end_matches('/');
        let c = LlmConfig {
            mode: if config.mode == "api" { "api".into() } else { local() },
            local_path: config.local_path.filter(|p| !p.trim().is_empty()),
            api: ApiConfig {
                provider: config.api.provider,
                base_url: config.api.base_url.trim().to_string(),
                model: config.api.model.trim().to_string(),
                key: config.api.key.map(|k| k.trim().to_string()).unwrap_or(old.api.key),
            },
            hf_endpoint: if hf.is_empty() { default_hf() } else { hf.to_string() },
        };
        c.save(l)?;
        Ok(view(&c))
    })
    .await
}

/// Checks an online model's address, key and name with one tiny request; returns the reply.
#[tauri::command]
pub async fn test_api(state: State<'_, AppState>, api: ApiInput) -> CmdResult<String> {
    let saved = with_lib(&state, |l| Ok(LlmConfig::load(l).api.key)).await?;
    let cfg = ApiConfig { provider: api.provider, base_url: api.base_url, model: api.model, key: api.key.unwrap_or(saved) };
    tauri::async_runtime::spawn_blocking(move || remote::test(&cfg)).await.map_err(err)?.map_err(err)
}

// ---- downloads ----

static DOWNLOADS: Mutex<Option<HashMap<String, Arc<AtomicBool>>>> = Mutex::new(None);

fn partial_name(file: &str) -> String {
    format!("{file}.part")
}

/// Downloads a catalog model into the models folder, resuming a partial file. Progress is sent as the
/// event `model-download` `{ id, done, total }`; returns when the file is complete.
#[tauri::command]
pub async fn download_model(app: AppHandle, state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let entry = CATALOG.iter().find(|e| e.id == id).ok_or("unknown model")?;
    let dir = models_dir(&state);
    let hf = with_lib(&state, |l| Ok(LlmConfig::load(l).hf_endpoint)).await?;
    fetch(app, id, hf, entry.path, dir, entry.file, entry.size).await
}

/// Downloads `path` (on the Hugging Face host `hf`) as `dir/file`; `id` names the download in progress
/// events and for `cancel_download`.
pub async fn fetch(app: AppHandle, id: String, hf: String, path: &'static str, dir: PathBuf, file: &'static str, size: u64) -> CmdResult<()> {
    let cancel = {
        let mut g = DOWNLOADS.lock().map_err(err)?;
        let map = g.get_or_insert_with(HashMap::new);
        if map.contains_key(&id) {
            return Err("正在下载".into());
        }
        let c = Arc::new(AtomicBool::new(false));
        map.insert(id.clone(), c.clone());
        c
    };
    // The chosen host first; if it cannot be reached (Hugging Face is often blocked in mainland China) the mirror
    // and then the official host are tried. A partly downloaded file carries over: the bytes are the same.
    let mut hosts: Vec<String> = Vec::new();
    for h in [hf.trim().trim_end_matches('/'), MIRROR_HF, DEFAULT_HF] {
        if !h.is_empty() && !hosts.iter().any(|x| x == h) {
            hosts.push(h.to_string());
        }
    }
    let urls: Vec<String> = hosts.iter().map(|h| format!("{h}/{path}")).collect();
    let key = id.clone();
    let r = tauri::async_runtime::spawn_blocking(move || {
        let mut last = anyhow!("无法连接下载地址");
        for url in &urls {
            match download(&app, &key, url, &dir, file, size, &cancel) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(e);
                    }
                    last = e;
                }
            }
        }
        Err(last)
    })
    .await
    .map_err(err);
    if let Ok(mut g) = DOWNLOADS.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(&id);
        }
    }
    r?.map_err(err)
}

#[tauri::command]
pub fn cancel_download(id: String) {
    if let Ok(g) = DOWNLOADS.lock() {
        if let Some(c) = g.as_ref().and_then(|m| m.get(&id)) {
            c.store(true, Ordering::Relaxed);
        }
    }
}

fn download(app: &AppHandle, id: &str, url: &str, dir: &Path, file: &str, size: u64, cancel: &AtomicBool) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let dest = dir.join(file);
    let part = dir.join(partial_name(file));
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0).min(size);
    let emit = |done: u64| {
        let _ = app.emit("model-download", serde_json::json!({ "id": id, "done": done, "total": size }));
    };
    if have < size {
        let mut req = remote::agent().get(url);
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let mut resp = req.call().map_err(|e| anyhow!("无法连接下载地址：{e}"))?;
        let status = resp.status().as_u16();
        let resumed = status == 206;
        if status != 200 && status != 206 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            return Err(remote::http_error(status, &text));
        }
        let mut out = std::fs::OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(&part)?;
        let mut done = if resumed { have } else { 0 };
        let mut reader = resp.body_mut().as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut last = Instant::now() - Duration::from_secs(1);
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(anyhow!("已取消"));
            }
            let n = reader.read(&mut buf).map_err(|e| anyhow!("下载中断：{e}"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            if last.elapsed() >= Duration::from_millis(250) {
                emit(done);
                last = Instant::now();
            }
        }
        out.flush()?;
    }
    let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if got != size {
        return Err(anyhow!("下载的文件大小不对（{got} / {size} 字节），可以再点一次继续下载"));
    }
    std::fs::rename(&part, &dest)?;
    emit(size);
    Ok(())
}

/// Deletes a downloaded model file (a catalog one, or one in the models folder).
#[tauri::command]
pub async fn delete_model(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let dir = models_dir(&state);
    let p = PathBuf::from(&path);
    // only files inside the models folder: a model chosen from elsewhere is only forgotten, never deleted
    if p.parent() != Some(dir.as_path()) || !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gguf")) {
        return Err("只能删除模型文件夹里的模型".into());
    }
    std::fs::remove_file(&p).map_err(err)?;
    let _ = std::fs::remove_file(p.with_extension("gguf.part"));
    // the loaded copy, if it was this one, is released
    crate::ask::forget_model(&p);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_unique_ids_files_and_known_sizes() {
        for (i, a) in CATALOG.iter().enumerate() {
            assert!(a.size > 100_000_000 && a.file.ends_with(".gguf") && a.path.ends_with(a.file), "{}", a.id);
            for b in &CATALOG[i + 1..] {
                assert!(a.id != b.id && a.file != b.file);
            }
        }
    }

    #[test]
    fn the_chosen_file_wins_then_the_first_in_the_folder() {
        let d = std::env::temp_dir().join(format!("xms-models-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("b.gguf"), b"x").unwrap();
        std::fs::write(d.join("a.gguf"), b"x").unwrap();
        std::fs::write(d.join("c.txt"), b"x").unwrap();
        let mut cfg = LlmConfig::default();
        assert_eq!(local_model(&cfg, &d), Some(d.join("a.gguf")));
        cfg.local_path = Some(d.join("b.gguf").to_string_lossy().into_owned());
        assert_eq!(local_model(&cfg, &d), Some(d.join("b.gguf")));
        cfg.local_path = Some("missing.gguf".into());
        assert_eq!(local_model(&cfg, &d), Some(d.join("a.gguf")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_saved_config_survives_the_round_trip_and_old_ones_still_load() {
        let lib = Library::open_in_memory().unwrap();
        assert_eq!(LlmConfig::load(&lib).mode, "local");
        let mut c = LlmConfig::default();
        c.mode = "api".into();
        c.api = ApiConfig { provider: "deepseek".into(), base_url: "https://api.deepseek.com".into(), model: "deepseek-chat".into(), key: "k".into() };
        c.save(&lib).unwrap();
        let back = LlmConfig::load(&lib);
        assert!(back.use_api() && back.api.key == "k" && back.hf_endpoint == DEFAULT_HF);
        lib.set_setting(SETTING, r#"{"mode":"api"}"#).unwrap();
        assert!(LlmConfig::load(&lib).use_api());
    }
}
