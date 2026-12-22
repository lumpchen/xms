//! xms desktop shell: thin Tauri commands over `xms-core`.
//!
//! Every command opens its own `Library` (SQLite connection) on the worker pool, so a long
//! scan on its own thread never blocks searching or previewing (the database runs in WAL mode).

use std::path::PathBuf;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use xms_core::docx_edit::{DocxSession, DocxState};
use xms_core::pptx_edit::{PptxSession, PptxState};
use xms_core::pptx_show::{ShowInfo, ShowSession, ShowWorker};
use xms_core::pdf_edit::{AddSpec, EditSession};
use xms_core::{Document, IndexLimits, Library, ScanReport, SearchHit, SearchQuery, Source, Tag, DEFAULT_EXTENSIONS};

mod ask;
mod edit_ai;
mod embed;
mod models;
mod remote;
mod watch;

pub(crate) struct AppState {
    pub(crate) db: PathBuf,
    scanning: AtomicBool,
    /// a change arrived while scanning: scan again once this one finishes
    dirty: AtomicBool,
    /// a background purge of removed folders is running
    purging: AtomicBool,
    /// asks a running scan to stop (set while a folder is being removed)
    cancel: Arc<AtomicBool>,
    pub(crate) watch: watch::Watch,
    /// open PDF page-editing sessions, by id
    edits: Mutex<HashMap<u64, Arc<Mutex<EditSession>>>>,
    edit_seq: AtomicU64,
    /// open Word text-editing sessions, by id (ids come from `edit_seq`)
    docx_edits: Mutex<HashMap<u64, Arc<Mutex<DocxSession>>>>,
    pptx_edits: Mutex<HashMap<u64, Arc<Mutex<PptxSession>>>>,
    shows: Mutex<HashMap<u64, Arc<ShowWorker>>>,
}

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Run `f` with a fresh library connection on a blocking worker thread.
async fn with_lib<T, F>(state: &State<'_, AppState>, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Library) -> anyhow::Result<T> + Send + 'static,
{
    let db = state.db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut lib = Library::open(&db).map_err(err)?;
        f(&mut lib).map_err(err)
    })
    .await
    .map_err(err)?
}

// ---- fonts ----

#[tauri::command]
async fn get_font_dirs(state: State<'_, AppState>) -> CmdResult<Vec<xms_core::fonts::FontDirStatus>> {
    with_lib(&state, |l| l.font_dir_status()).await
}

/// A short code that identifies the watermark key (so two keys can be told apart without showing them).
#[tauri::command]
async fn forensic_key_id(state: State<'_, AppState>) -> CmdResult<String> {
    with_lib(&state, |l| l.forensic_key_id()).await
}

/// Saves the watermark key to a file.
#[tauri::command]
async fn export_forensic_key(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.export_forensic_key(&path)).await
}

/// Replaces the watermark key with the one in a file.
#[tauri::command]
async fn import_forensic_key(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.import_forensic_key(&path)).await
}

/// The font families available for drawing documents.
#[tauri::command]
async fn list_fonts() -> CmdResult<Vec<String>> {
    tauri::async_runtime::spawn_blocking(xms_core::fonts::available_families).await.map_err(err)
}

/// Replace the user's font folders and load the fonts in them.
#[tauri::command]
async fn set_font_dirs(state: State<'_, AppState>, dirs: Vec<String>) -> CmdResult<Vec<xms_core::fonts::FontDirStatus>> {
    with_lib(&state, move |l| l.set_font_dirs(dirs)).await
}

// ---- sources ----

#[tauri::command]
async fn list_sources(state: State<'_, AppState>) -> CmdResult<Vec<Source>> {
    with_lib(&state, |l| l.list_sources()).await
}

#[tauri::command]
async fn add_source(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult<i64> {
    let exts: Vec<String> = DEFAULT_EXTENSIONS.iter().map(|s| s.to_string()).collect();
    let id = with_lib(&state, move |l| l.add_source(&path, &exts)).await?;
    watch::rewatch(&app);
    Ok(id)
}

/// The file types a folder collects unless told otherwise (the ones the folder settings offer).
#[tauri::command]
fn default_extensions() -> Vec<String> {
    DEFAULT_EXTENSIONS.iter().map(|s| s.to_string()).collect()
}

// ---- indexing limits ----

/// The limits that decide which files are read whole and how much of a big file is indexed.
#[tauri::command]
async fn get_index_limits(state: State<'_, AppState>) -> CmdResult<IndexLimits> {
    with_lib(&state, |l| Ok(l.index_limits())).await
}

/// Saves new indexing limits and rescans affected documents (the ones already indexed under the old limits).
#[tauri::command]
async fn set_index_limits(app: AppHandle, state: State<'_, AppState>, limits: IndexLimits) -> CmdResult<IndexLimits> {
    let (saved, changed) = with_lib(&state, move |l| l.set_index_limits(limits)).await?;
    if changed {
        trigger_scan(&app);
    }
    Ok(saved)
}

/// Chooses the file types a folder collects, then scans so the index follows.
#[tauri::command]
async fn set_source_extensions(app: AppHandle, state: State<'_, AppState>, id: i64, extensions: Vec<String>) -> CmdResult<()> {
    with_lib(&state, move |l| l.set_source_extensions(id, &extensions)).await?;
    trigger_scan(&app);
    Ok(())
}

#[tauri::command]
async fn remove_source(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    // Instant: the folder and its documents disappear from every view at once...
    with_lib(&state, move |l| l.mark_source_removed(id)).await?;
    watch::rewatch(&app);
    // ...and the rows are deleted in the background, in small batches.
    start_purge(&app);
    Ok(())
}

/// Delete the rows of folders marked as removed on a background thread (one at a time).
/// A running scan is paused meanwhile and resumed afterwards.
fn start_purge(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.purging.swap(true, Ordering::SeqCst) {
        return; // the running purge loop will pick the new folder up
    }
    let was_scanning = state.scanning.load(Ordering::SeqCst);
    state.cancel.store(true, Ordering::SeqCst);
    let db = state.db.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        let run = || -> anyhow::Result<()> {
            let lib = Library::open(&db)?;
            loop {
                lib.purge_removed_sources(&mut |_| {})?;
                if !lib.has_removed_sources()? {
                    return Ok(());
                }
            }
        };
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
        let st = app.state::<AppState>();
        st.cancel.store(false, Ordering::SeqCst);
        st.purging.store(false, Ordering::SeqCst);
        let _ = app.emit("sources-purged", ());
        if was_scanning {
            trigger_scan(&app);
        }
    });
}

// ---- scanning (background) ----

/// Clears the "scanning" flag even if the scan thread panics.
struct ScanGuard(AppHandle);
impl Drop for ScanGuard {
    fn drop(&mut self) {
        // normal exits reset the flag themselves (see `begin_scan`); this covers a panic
        if std::thread::panicking() {
            self.0.state::<AppState>().scanning.store(false, Ordering::SeqCst);
        }
    }
}

/// Starts a scan on its own thread. Returns false if one is already running.
/// Emits `scan-started`, `scan-progress` (ScanReport), then `scan-finished` or `scan-error`.
#[tauri::command]
fn start_scan(app: AppHandle) -> bool {
    // if a scan is already running, queue another one right after it (e.g. a folder was added meanwhile)
    trigger_scan(&app);
    true
}

/// Called by the file watcher: scan now, or right after the running scan if there is one.
pub(crate) fn trigger_scan(app: &AppHandle) {
    if !begin_scan(app) {
        app.state::<AppState>().dirty.store(true, Ordering::SeqCst);
    }
}

fn begin_scan(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    if state.scanning.swap(true, Ordering::SeqCst) {
        return false;
    }
    let db = state.db.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        let _guard = ScanGuard(app.clone());
        loop {
            run_scan(&app, &db);
            let st = app.state::<AppState>();
            st.scanning.store(false, Ordering::SeqCst);
            // changes that arrived mid-scan: go again (unless another scan already took over)
            if st.dirty.swap(false, Ordering::SeqCst) && !st.scanning.swap(true, Ordering::SeqCst) {
                continue;
            }
            break;
        }
    });
    true
}

fn run_scan(app: &AppHandle, db: &std::path::Path) {
    {
        let _ = app.emit("scan-started", ());
        let run = || -> anyhow::Result<ScanReport> {
            let mut lib = Library::open(db)?;
            lib.set_cancel_flag(app.state::<AppState>().cancel.clone());
            // phase 1: list files (documents become searchable by name), phase 2: extract in parallel
            let mut report = lib.list_all_with(&mut |r| {
                let _ = app.emit("scan-progress", r);
            }).map_err(|e| e.context("while listing files"))?;
            let _ = app.emit("scan-listed", report.clone());
            report.failed += lib.process_pending(&mut |done, total| {
                if done == total || done % 5 == 0 {
                    let _ = app.emit("index-progress", serde_json::json!({ "done": done, "total": total }));
                }
            }).map_err(|e| e.context("while indexing the pending documents"))?;
            // documents indexed before chunks were kept get them now, a few hundred at a time
            let cancel = app.state::<AppState>().cancel.clone();
            // (continue after the last id: a document that yields no chunk would otherwise be picked again forever)
            let mut after = 0i64;
            while !cancel.load(Ordering::Relaxed) {
                let (n, last) = lib.backfill_chunks_after(after, 200).map_err(|e| anyhow::Error::from(e).context("while building chunks"))?;
                if n == 0 {
                    break;
                }
                after = last;
            }
            Ok(report)
        };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
            Ok(Ok(report)) => {
                let _ = app.emit("scan-finished", report);
                // new text needs vectors
                embed::spawn(app, db.to_path_buf());
            }
            Ok(Err(e)) => {
                let _ = app.emit("scan-error", format!("{e:#}"));
            }
            Err(_) => {
                let _ = app.emit("scan-error", "scan crashed".to_string());
            }
        }
    }
}

#[tauri::command]
fn is_scanning(state: State<'_, AppState>) -> bool {
    state.scanning.load(Ordering::SeqCst)
}

// ---- documents & search ----

#[tauri::command]
async fn search(
    state: State<'_, AppState>,
    text: String,
    tags: Vec<String>,
    ext: Option<String>,
    scope: Option<String>,
    limit: usize,
    offset: usize,
    sort: Option<String>,
    desc: Option<bool>,
) -> CmdResult<Vec<SearchHit>> {
    with_lib(&state, move |l| {
        l.search(&SearchQuery { text, tags, ext, scope, limit, offset, sort, desc: desc.unwrap_or(false) })
    })
    .await
}

/// The user looked at a document: it goes to the top of "recently accessed".
#[tauri::command]
async fn touch_document(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    with_lib(&state, move |l| l.touch_document(id)).await
}

/// Per folder: files by format and by status, the largest file, the failures.
#[tauri::command]
async fn source_stats(state: State<'_, AppState>) -> CmdResult<Vec<xms_core::SourceStats>> {
    with_lib(&state, |l| l.source_stats()).await
}

/// Documents per format, for the type filter.
#[tauri::command]
async fn format_counts(state: State<'_, AppState>) -> CmdResult<Vec<(String, i64)>> {
    with_lib(&state, |l| l.format_counts()).await
}

/// Documents per processing state, most first.
#[tauri::command]
async fn status_counts(state: State<'_, AppState>) -> CmdResult<Vec<(String, i64)>> {
    with_lib(&state, |l| l.status_counts()).await
}

#[tauri::command]
async fn count_documents(state: State<'_, AppState>) -> CmdResult<i64> {
    with_lib(&state, |l| l.count_documents()).await
}

#[tauri::command]
async fn get_document(state: State<'_, AppState>, id: i64) -> CmdResult<Option<Document>> {
    with_lib(&state, move |l| l.get_document(id)).await
}

/// Extracted text, capped so a huge file doesn't flood the UI.
#[tauri::command]
async fn get_content(state: State<'_, AppState>, id: i64) -> CmdResult<String> {
    with_lib(&state, move |l| {
        let mut t = l.get_content(id)?.unwrap_or_default();
        if t.len() > 20_000 {
            let mut cut = 20_000;
            while !t.is_char_boundary(cut) {
                cut -= 1;
            }
            t.truncate(cut);
        }
        Ok(t)
    })
    .await
}

/// The full indexed text of a document, one string per page/slide (for find inside the preview).
#[tauri::command]
async fn get_content_pages(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<String>> {
    with_lib(&state, move |l| l.get_content_pages(id)).await
}

// ---- previews (raw PNG bytes; empty = none) ----

#[tauri::command]
async fn get_thumbnail(state: State<'_, AppState>, id: i64) -> CmdResult<Response> {
    let png = with_lib(&state, move |l| l.get_thumbnail(id)).await?;
    Ok(Response::new(png.unwrap_or_default()))
}

#[tauri::command]
async fn page_layer(state: State<'_, AppState>, id: i64, page: usize) -> CmdResult<xms_core::preview::layer::PageLayer> {
    with_lib(&state, move |l| l.page_layer(id, page)).await
}

#[tauri::command]
async fn grid_meta(state: State<'_, AppState>, id: i64) -> CmdResult<Vec<xms_core::preview::grid::SheetMeta>> {
    with_lib(&state, move |l| l.grid_meta(id)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn grid_cells(
    state: State<'_, AppState>,
    id: i64,
    sheet: usize,
    r0: u32,
    r1: u32,
    c0: u32,
    c1: u32,
) -> CmdResult<Vec<xms_core::preview::grid::GridCell>> {
    with_lib(&state, move |l| l.grid_cells(id, sheet, r0, r1, c0, c1)).await
}

/// Cells in a workbook whose displayed text matches `query` (for find in the grid preview).
#[tauri::command]
async fn grid_find(state: State<'_, AppState>, id: i64, query: String, case_sensitive: bool) -> CmdResult<Vec<xms_core::preview::grid::GridMatch>> {
    with_lib(&state, move |l| l.grid_find(id, &query, case_sensitive)).await
}

#[tauri::command]
async fn render_preview(state: State<'_, AppState>, id: i64, page: usize, scale: f64) -> CmdResult<Response> {
    let png = with_lib(&state, move |l| l.render_preview(id, page, scale)).await?;
    Ok(Response::new(png))
}

/// Save a Word, PowerPoint or Excel document as a PDF file.
#[tauri::command]
async fn export_pdf(state: State<'_, AppState>, id: i64, path: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.export_pdf(id, std::path::Path::new(&path))).await
}

// ---- tags ----

#[tauri::command]
async fn list_tags(state: State<'_, AppState>) -> CmdResult<Vec<Tag>> {
    with_lib(&state, |l| l.list_tags()).await
}

#[tauri::command]
async fn tag_document(state: State<'_, AppState>, id: i64, name: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.tag_document(id, &name)).await
}

#[tauri::command]
async fn untag_document(state: State<'_, AppState>, id: i64, name: String) -> CmdResult<()> {
    with_lib(&state, move |l| l.untag_document(id, &name)).await
}

#[tauri::command]
async fn delete_tag(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    with_lib(&state, move |l| l.delete_tag(id)).await
}

// ---- opening files (by document id only, never an arbitrary path from the UI) ----

async fn doc_path(state: &State<'_, AppState>, id: i64) -> CmdResult<String> {
    with_lib(state, move |l| Ok(l.get_document(id)?.map(|d| d.path))).await?.ok_or_else(|| "document not found".to_string())
}

#[tauri::command]
async fn open_document(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let path = doc_path(&state, id).await?;
    let _ = with_lib(&state, move |l| l.touch_document(id)).await;
    app.opener().open_path(path, None::<&str>).map_err(err)
}

#[tauri::command]
async fn reveal_document(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let path = doc_path(&state, id).await?;
    app.opener().reveal_item_in_dir(path).map_err(err)
}

/// Moves the file of document `id` to the system trash (the recycle bin on Windows) and drops it from the index.
/// A file that is already gone is only dropped; one that cannot be moved stays indexed.
#[tauri::command]
async fn trash_document(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    let path = std::path::PathBuf::from(doc_path(&state, id).await?);
    if path.exists() {
        let p = path.clone();
        tauri::async_runtime::spawn_blocking(move || trash::delete(&p)).await.map_err(err)?.map_err(err)?;
    }
    with_lib(&state, move |l| l.delete_document(id)).await
}

/// Moves the files of several documents to the trash, one by one. Returns the ids that are gone and a line for each
/// one that could not be moved (those stay indexed).
#[tauri::command]
async fn trash_documents(state: State<'_, AppState>, ids: Vec<i64>) -> CmdResult<(Vec<i64>, Vec<String>)> {
    let mut gone = Vec::new();
    let mut failed = Vec::new();
    for id in ids {
        let path = match doc_path(&state, id).await {
            Ok(p) => std::path::PathBuf::from(p),
            Err(_) => {
                gone.push(id);
                continue;
            }
        };
        let moved = if path.exists() {
            let p = path.clone();
            tauri::async_runtime::spawn_blocking(move || trash::delete(&p).map_err(err)).await.map_err(err)?
        } else {
            Ok(())
        };
        match moved {
            Ok(()) => match with_lib(&state, move |l| l.delete_document(id)).await {
                Ok(()) => gone.push(id),
                Err(e) => failed.push(format!("{}: {e}", path.display())),
            },
            Err(e) => failed.push(format!("{}: {e}", path.display())),
        }
    }
    Ok((gone, failed))
}

/// Opens a PDF copy this app just saved in the default viewer (only PDF files).
#[tauri::command]
fn open_copy(app: AppHandle, path: String) -> CmdResult<()> {
    if !std::path::Path::new(&path).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Err("只能打开 PDF 副本".into());
    }
    app.opener().open_path(path, None::<&str>).map_err(err)
}

/// Shows a file in the system's file manager (a copy this app just saved).
#[tauri::command]
fn reveal_path(app: AppHandle, path: String) -> CmdResult<()> {
    app.opener().reveal_item_in_dir(path).map_err(err)
}

// ---- Word text editing (an in-memory copy; the result is saved as a new .docx) ----

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DocxEdit {
    session: u64,
    #[serde(flatten)]
    state: DocxState,
}

fn docx_session_of(state: &State<'_, AppState>, id: u64) -> CmdResult<Arc<Mutex<DocxSession>>> {
    state.docx_edits.lock().map_err(err)?.get(&id).cloned().ok_or_else(|| "the editing session has ended".to_string())
}

async fn with_docx<T, F>(state: &State<'_, AppState>, id: u64, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut DocxSession) -> anyhow::Result<T> + Send + 'static,
{
    let session = docx_session_of(state, id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = session.lock().map_err(err)?;
        f(&mut s).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn docx_open(state: State<'_, AppState>, id: i64) -> CmdResult<DocxEdit> {
    let path = doc_path(&state, id).await?;
    if !path.to_lowercase().ends_with(".docx") {
        return Err("only .docx files can be edited".into());
    }
    let sid = state.edit_seq.fetch_add(1, Ordering::SeqCst);
    let (s, st) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let mut s = DocxSession::open(&path)?;
        let st = s.state();
        Ok((s, st))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    state.docx_edits.lock().map_err(err)?.insert(sid, Arc::new(Mutex::new(s)));
    Ok(DocxEdit { session: sid, state: st })
}

#[tauri::command]
async fn docx_close(state: State<'_, AppState>, session: u64) -> CmdResult<()> {
    state.docx_edits.lock().map_err(err)?.remove(&session);
    Ok(())
}

/// Runs `f` on the session and returns its new state.
async fn docx_do(state: &State<'_, AppState>, session: u64, f: impl FnOnce(&mut DocxSession) -> anyhow::Result<()> + Send + 'static) -> CmdResult<DocxEdit> {
    with_docx(state, session, move |s| {
        f(s)?;
        Ok(DocxEdit { session, state: s.state() })
    })
    .await
}

/// A click (or, with `extend`, a drag) at a point of a page, in points.
#[tauri::command]
async fn docx_click(state: State<'_, AppState>, session: u64, page: usize, x: f32, y: f32, extend: bool) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| {
        s.click(page, x, y, extend);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn docx_select_word(state: State<'_, AppState>, session: u64, page: usize, x: f32, y: f32) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| {
        s.select_word(page, x, y);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn docx_select_all(state: State<'_, AppState>, session: u64) -> CmdResult<DocxEdit> {
    docx_do(&state, session, |s| {
        s.select_all();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn docx_type(state: State<'_, AppState>, session: u64, text: String) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.type_text(&text)).await
}

#[tauri::command]
async fn docx_key(state: State<'_, AppState>, session: u64, key: String, shift: bool, ctrl: bool) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.key(&key, shift, ctrl)).await
}

#[tauri::command]
async fn docx_format(state: State<'_, AppState>, session: u64, kind: String, value: String) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.format(&kind, &value)).await
}

#[tauri::command]
async fn docx_undo(state: State<'_, AppState>, session: u64) -> CmdResult<DocxEdit> {
    docx_do(&state, session, |s| {
        s.undo();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn docx_redo(state: State<'_, AppState>, session: u64) -> CmdResult<DocxEdit> {
    docx_do(&state, session, |s| {
        s.redo();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn docx_render(state: State<'_, AppState>, session: u64, page: usize, scale: f64) -> CmdResult<Response> {
    with_docx(&state, session, move |s| s.render(page, scale)).await.map(Response::new)
}

/// A change to the table the caret is in (see `DocxSession::table_op`).
#[tauri::command]
async fn docx_table(state: State<'_, AppState>, session: u64, op: String, value: Option<String>) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.table_op(&op, value.as_deref().unwrap_or(""))).await
}

/// A change to the selected picture or shape (see `DocxSession::object_op`).
#[tauri::command]
async fn docx_object(state: State<'_, AppState>, session: u64, op: String, value: Option<String>) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.object_op(&op, value.as_deref().unwrap_or(""))).await
}

/// Puts a picture file in the text at the caret.
#[tauri::command]
async fn docx_insert_picture(state: State<'_, AppState>, session: u64, path: String) -> CmdResult<DocxEdit> {
    docx_do(&state, session, move |s| s.insert_picture(&path)).await
}

/// Asks where to save (suggesting `<name>-edited.docx` next to the original) and writes the working copy there.
/// `None` when cancelled. The original is never overwritten.
#[tauri::command]
async fn docx_save_as(app: AppHandle, state: State<'_, AppState>, session: u64) -> CmdResult<Option<String>> {
    let rescan = app.clone();
    let source = with_docx(&state, session, |s| Ok(s.source().to_string())).await?;
    let src = PathBuf::from(&source);
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let dir = src.parent().map(|p| p.to_path_buf());
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file().add_filter("Word", &["docx"]).set_file_name(format!("{stem}-edited.docx"));
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.blocking_save_file()
    })
    .await
    .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let mut path = picked.into_path().map_err(err)?;
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("docx")) {
        path.set_extension("docx");
    }
    let path = path.to_string_lossy().into_owned();
    let out = path.clone();
    with_docx(&state, session, move |s| s.save_as(&path)).await?;
    trigger_scan(&rescan);
    Ok(Some(out))
}

// ---- PowerPoint text editing (an in-memory copy; the result is saved as a new .pptx) ----

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct PptxEdit {
    session: u64,
    #[serde(flatten)]
    state: PptxState,
}

async fn with_pptx<T, F>(state: &State<'_, AppState>, id: u64, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut PptxSession) -> anyhow::Result<T> + Send + 'static,
{
    let session = state.pptx_edits.lock().map_err(err)?.get(&id).cloned().ok_or_else(|| "the editing session has ended".to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = session.lock().map_err(err)?;
        f(&mut s).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Runs `f` on the session and returns its new state.
async fn pptx_do(state: &State<'_, AppState>, session: u64, f: impl FnOnce(&mut PptxSession) -> anyhow::Result<()> + Send + 'static) -> CmdResult<PptxEdit> {
    with_pptx(state, session, move |s| {
        f(s)?;
        Ok(PptxEdit { session, state: s.state() })
    })
    .await
}

#[tauri::command]
async fn pptx_open(state: State<'_, AppState>, id: i64) -> CmdResult<PptxEdit> {
    let path = doc_path(&state, id).await?;
    if !path.to_lowercase().ends_with(".pptx") {
        return Err("only .pptx files can be edited".into());
    }
    let sid = state.edit_seq.fetch_add(1, Ordering::SeqCst);
    let (s, st) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let mut s = PptxSession::open(&path)?;
        let st = s.state();
        Ok((s, st))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    state.pptx_edits.lock().map_err(err)?.insert(sid, Arc::new(Mutex::new(s)));
    Ok(PptxEdit { session: sid, state: st })
}

#[tauri::command]
async fn pptx_close(state: State<'_, AppState>, session: u64) -> CmdResult<()> {
    state.pptx_edits.lock().map_err(err)?.remove(&session);
    Ok(())
}

/// A click (or, with `extend`, a drag) at a point of a slide, in points.
#[tauri::command]
async fn pptx_click(state: State<'_, AppState>, session: u64, page: usize, x: f32, y: f32, extend: bool) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| {
        s.click(page, x, y, extend);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn pptx_select_word(state: State<'_, AppState>, session: u64, page: usize, x: f32, y: f32) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| {
        s.select_word(page, x, y);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn pptx_select_all(state: State<'_, AppState>, session: u64) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, |s| {
        s.select_all();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn pptx_type(state: State<'_, AppState>, session: u64, text: String) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.type_text(&text)).await
}

#[tauri::command]
async fn pptx_key(state: State<'_, AppState>, session: u64, key: String, shift: bool, ctrl: bool) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.key(&key, shift, ctrl)).await
}

#[tauri::command]
async fn pptx_format(state: State<'_, AppState>, session: u64, kind: String, value: String) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.format(&kind, &value)).await
}

#[tauri::command]
async fn pptx_undo(state: State<'_, AppState>, session: u64) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, |s| {
        s.undo();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn pptx_redo(state: State<'_, AppState>, session: u64) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, |s| {
        s.redo();
        Ok(())
    })
    .await
}

/// A new blank slide at position `at` (from 0).
#[tauri::command]
async fn pptx_slide_insert(state: State<'_, AppState>, session: u64, at: usize) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.insert_blank_slide(at).map(|_| ())).await
}

/// Copies of the slides `pages` (from 0), each placed after the last of them.
#[tauri::command]
async fn pptx_slide_duplicate(state: State<'_, AppState>, session: u64, pages: Vec<usize>) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.duplicate_slides(&pages).map(|_| ())).await
}

#[tauri::command]
async fn pptx_slide_delete(state: State<'_, AppState>, session: u64, pages: Vec<usize>) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.delete_slides(&pages).map(|_| ())).await
}

/// Moves the slides `pages` so they start at position `to` of the deck without them.
#[tauri::command]
async fn pptx_slide_move(state: State<'_, AppState>, session: u64, pages: Vec<usize>, to: usize) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.move_slides(&pages, to).map(|_| ())).await
}

/// Hides the slides `pages` from the slide show, or shows them again when they are all hidden.
#[tauri::command]
async fn pptx_slide_hide(state: State<'_, AppState>, session: u64, pages: Vec<usize>) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.toggle_hidden(&pages)).await
}

/// A change to the table the caret is in (see `PptxSession::table_op`).
#[tauri::command]
async fn pptx_table(state: State<'_, AppState>, session: u64, op: String, value: Option<String>) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.table_op(&op, value.as_deref().unwrap_or(""))).await
}

/// A change to the selected shape, picture or table as a whole (see `PptxSession::object_op`).
#[tauri::command]
async fn pptx_object(state: State<'_, AppState>, session: u64, op: String, value: Option<String>) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.object_op(&op, value.as_deref().unwrap_or(""))).await
}

/// Puts a picture file on the current slide.
#[tauri::command]
async fn pptx_insert_picture(state: State<'_, AppState>, session: u64, path: String) -> CmdResult<PptxEdit> {
    pptx_do(&state, session, move |s| s.insert_picture(&path)).await
}

/// One slide of the working copy as PNG; `scale` is pixels per point.
#[tauri::command]
async fn pptx_render(state: State<'_, AppState>, session: u64, page: usize, scale: f64, prompts: Option<HashMap<String, String>>) -> CmdResult<Response> {
    with_pptx(&state, session, move |s| s.render(page, scale, prompts.as_ref())).await.map(Response::new)
}

/// Asks where to save (suggesting `<name>-edited.pptx` next to the original) and writes the working copy there.
/// `None` when cancelled. The original is never overwritten.
#[tauri::command]
async fn pptx_save_as(app: AppHandle, state: State<'_, AppState>, session: u64) -> CmdResult<Option<String>> {
    let rescan = app.clone();
    let source = with_pptx(&state, session, |s| Ok(s.source().to_string())).await?;
    let src = PathBuf::from(&source);
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "presentation".into());
    let dir = src.parent().map(|p| p.to_path_buf());
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file().add_filter("PowerPoint", &["pptx"]).set_file_name(format!("{stem}-edited.pptx"));
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.blocking_save_file()
    })
    .await
    .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let mut path = picked.into_path().map_err(err)?;
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("pptx")) {
        path.set_extension("pptx");
    }
    let path = path.to_string_lossy().into_owned();
    let out = path.clone();
    with_pptx(&state, session, move |s| s.save_as(&path)).await?;
    trigger_scan(&rescan);
    Ok(Some(out))
}

// ---- slide show (an in-memory copy of the deck, played step by step) ----

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ShowOpened {
    session: u64,
    #[serde(flatten)]
    info: ShowInfo,
}

async fn with_show<T, F>(state: &State<'_, AppState>, id: u64, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut ShowSession) -> anyhow::Result<T> + Send + 'static,
{
    let worker = state.shows.lock().map_err(err)?.get(&id).cloned().ok_or_else(|| "the slide show has ended".to_string())?;
    // the show draws on a thread of its own (its glyph and font caches live there)
    tauri::async_runtime::spawn_blocking(move || worker.call(f).map_err(err)?.map_err(err)).await.map_err(err)?
}

/// Starts a show at slide `start`. With `edit` (a text editing session) the show plays the working copy.
#[tauri::command]
async fn show_open(state: State<'_, AppState>, id: i64, edit: Option<u64>, start: usize) -> CmdResult<ShowOpened> {
    let path = doc_path(&state, id).await?;
    let from_edit = match edit {
        Some(e) => state.pptx_edits.lock().map_err(err)?.get(&e).cloned(),
        None => None,
    };
    let sid = state.edit_seq.fetch_add(1, Ordering::SeqCst);
    let (s, info) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let s = match from_edit {
            Some(e) => {
                let pres = e.lock().map_err(|e| anyhow::anyhow!("{e}"))?.presentation();
                ShowSession::new(pres, start)?
            }
            None => ShowSession::open(&path, start)?,
        };
        let info = s.info();
        Ok((s, info))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    state.shows.lock().map_err(err)?.insert(sid, Arc::new(ShowWorker::start(s)));
    Ok(ShowOpened { session: sid, info })
}

#[tauri::command]
async fn show_close(state: State<'_, AppState>, session: u64) -> CmdResult<()> {
    state.shows.lock().map_err(err)?.remove(&session);
    Ok(())
}

#[tauri::command]
async fn show_next(state: State<'_, AppState>, session: u64) -> CmdResult<ShowInfo> {
    with_show(&state, session, |s| Ok(s.next())).await
}

#[tauri::command]
async fn show_prev(state: State<'_, AppState>, session: u64) -> CmdResult<ShowInfo> {
    with_show(&state, session, |s| Ok(s.prev())).await
}

#[tauri::command]
async fn show_step_done(state: State<'_, AppState>, session: u64) -> CmdResult<ShowInfo> {
    with_show(&state, session, |s| Ok(s.step_done())).await
}

#[tauri::command]
async fn show_goto(state: State<'_, AppState>, session: u64, slide: usize) -> CmdResult<ShowInfo> {
    with_show(&state, session, move |s| Ok(s.goto(slide))).await
}

/// Draws the slides the show is likely to turn to next, in the background of the one that is up.
#[tauri::command]
async fn show_prefetch(state: State<'_, AppState>, session: u64, scale: f64) -> CmdResult<()> {
    with_show(&state, session, move |s| {
        s.prefetch(scale);
        Ok(())
    })
    .await
}

/// A picture of the show: `phase` is `transition`, `step` or `static` (see `ShowSession::frame`).
#[tauri::command]
async fn show_frame(state: State<'_, AppState>, session: u64, phase: String, t: f64, scale: f64) -> CmdResult<Response> {
    with_show(&state, session, move |s| s.frame(&phase, t, scale)).await.map(Response::new)
}

/// What the page needs to play the transition into the current slide on the graphics card (see
/// `ShowSession::transition_pack`); empty when the page has to ask for each frame instead.
#[tauri::command]
async fn show_transition_pack(state: State<'_, AppState>, session: u64, scale: f64, frames: usize) -> CmdResult<Response> {
    with_show(&state, session, move |s| s.transition_pack(scale, frames)).await.map(|p| Response::new(p.unwrap_or_default()))
}

/// What the page needs to play the build step that is up on the graphics card (see `ShowSession::step_pack`);
/// empty when the page has to ask for each frame instead.
#[tauri::command]
async fn show_step_pack(state: State<'_, AppState>, session: u64, scale: f64, frames: usize) -> CmdResult<Response> {
    with_show(&state, session, move |s| s.step_pack(scale, frames)).await.map(|p| Response::new(p.unwrap_or_default()))
}

// ---- PDF page editing (works on an in-memory copy; results are saved as new files) ----

/// What the UI needs to draw the page editor after any change.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct EditState {
    session: u64,
    pages: usize,
    /// `/Rotate` of each page (0, 90, 180, 270)
    rotations: Vec<i64>,
    can_undo: bool,
    can_redo: bool,
    /// changes whenever the document does; keys the page thumbnails
    revision: u64,
}

fn edit_state(id: u64, s: &EditSession) -> anyhow::Result<EditState> {
    Ok(EditState { session: id, pages: s.page_count()?, rotations: s.rotations()?, can_undo: s.can_undo(), can_redo: s.can_redo(), revision: s.revision() })
}

fn session_of(state: &State<'_, AppState>, id: u64) -> CmdResult<Arc<Mutex<EditSession>>> {
    state.edits.lock().map_err(err)?.get(&id).cloned().ok_or_else(|| "the editing session has ended".to_string())
}

/// Run `f` on a session on a blocking worker thread (parsing and rewriting a PDF can take a while).
async fn with_edit<T, F>(state: &State<'_, AppState>, id: u64, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut EditSession) -> anyhow::Result<T> + Send + 'static,
{
    let session = session_of(state, id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = session.lock().map_err(err)?;
        f(&mut s).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn edit_open(state: State<'_, AppState>, id: i64) -> CmdResult<EditState> {
    let path = doc_path(&state, id).await?;
    if !path.to_lowercase().ends_with(".pdf") {
        return Err("only PDF files can be edited".into());
    }
    let sid = state.edit_seq.fetch_add(1, Ordering::SeqCst);
    let (s, st) = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<_> {
        let s = EditSession::open(sid, &path)?;
        let st = edit_state(sid, &s)?;
        Ok((s, st))
    })
    .await
    .map_err(err)?
    .map_err(err)?;
    state.edits.lock().map_err(err)?.insert(sid, Arc::new(Mutex::new(s)));
    Ok(st)
}

#[tauri::command]
async fn edit_close(state: State<'_, AppState>, session: u64) -> CmdResult<()> {
    state.edits.lock().map_err(err)?.remove(&session);
    Ok(())
}

#[tauri::command]
async fn edit_state_of(state: State<'_, AppState>, session: u64) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| edit_state(session, s)).await
}

#[tauri::command]
async fn edit_rotate(state: State<'_, AppState>, session: u64, pages: Vec<usize>, degrees: i64) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.rotate(&pages, degrees)?;
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_delete(state: State<'_, AppState>, session: u64, pages: Vec<usize>) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.delete(&pages)?;
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_move(state: State<'_, AppState>, session: u64, pages: Vec<usize>, to: usize) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.move_pages(&pages, to)?;
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_insert_blank(state: State<'_, AppState>, session: u64, at: usize) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.insert_blank(at)?;
        edit_state(session, s)
    })
    .await
}

/// Ask for a PDF with the system dialog and insert all its pages at `at`.
/// `None` when the dialog was cancelled. The UI never supplies a path.
#[tauri::command]
async fn edit_insert_pdf(app: AppHandle, state: State<'_, AppState>, session: u64, at: usize) -> CmdResult<Option<EditState>> {
    session_of(&state, session)?;
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().add_filter("PDF", &["pdf"]).set_title("选择要插入的 PDF").blocking_pick_file())
        .await
        .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(err)?;
    let title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    with_edit(&state, session, move |s| {
        let bytes = std::fs::read(&path)?;
        s.insert_pdf(at, &title, bytes, None)?;
        edit_state(session, s).map(Some)
    })
    .await
}

/// Add content (header/footer, Bates numbers, watermark, background, text, image) to `pages`.
/// For an image the system file dialog asks which picture; `None` when that was cancelled.
#[tauri::command]
async fn edit_add_content(app: AppHandle, state: State<'_, AppState>, session: u64, pages: Vec<usize>, spec: AddSpec) -> CmdResult<Option<EditState>> {
    session_of(&state, session)?;
    let mut image = None;
    if matches!(spec, AddSpec::Image { .. }) {
        let picked = tauri::async_runtime::spawn_blocking(move || {
            app.dialog().file().add_filter("图片", &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif"]).set_title("选择要添加的图片").blocking_pick_file()
        })
        .await
        .map_err(err)?;
        let Some(picked) = picked else { return Ok(None) };
        let path = picked.into_path().map_err(err)?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = std::fs::read(&path).map_err(err)?;
        image = Some((name, bytes));
    }
    with_edit(&state, session, move |s| {
        s.add_content(&pages, &spec, image)?;
        edit_state(session, s).map(Some)
    })
    .await
}

/// What the invisible watermark produced: the editing state and the delivery it was recorded as.
#[derive(serde::Serialize)]
struct ForensicResult {
    state: EditState,
    delivery: xms_core::deliveries::Delivery,
}

/// Puts the invisible (traceable) watermark of a new delivery for `recipient` on every page of the session's document.
/// The delivery is recorded in the library, so a leaked screenshot can be traced back to the recipient.
#[tauri::command]
async fn edit_forensic(state: State<'_, AppState>, session: u64, recipient: String, note: String, strength: f32) -> CmdResult<ForensicResult> {
    let db = state.db.clone();
    with_edit(&state, session, move |s| {
        let lib = Library::open(&db)?;
        let key = lib.forensic_key()?;
        let delivery = lib.add_delivery(s.source(), &recipient, &note, strength)?;
        if let Err(e) = xms_core::pdf_edit::forensic_apply(s, delivery.id, &key, strength.clamp(0.8, 6.0)) {
            let _ = lib.remove_delivery(delivery.id);
            return Err(e);
        }
        Ok(ForensicResult { state: edit_state(session, s)?, delivery })
    })
    .await
}

/// Opens a password-protected PDF for this run: a plain copy is kept in memory (never the password), the file is
/// read again for its text and thumbnail, and the preview and the editor use the copy. Errors are the short codes
/// `wrong-password` and `owner-password-needed`.
#[tauri::command]
async fn unlock_pdf(app: AppHandle, state: State<'_, AppState>, id: i64, password: String) -> CmdResult<()> {
    let path = doc_path(&state, id).await?;
    let p = path.clone();
    tauri::async_runtime::spawn_blocking(move || xms_core::unlock::unlock_pdf(std::path::Path::new(&p), &password))
        .await
        .map_err(err)?
        .map_err(|e| e.to_string())?;
    xms_core::preview::clear_parsed();
    with_lib(&state, move |l| l.requeue_document(id)).await?;
    trigger_scan(&app);
    Ok(())
}

/// Password-protect the document in the session; written by the next save.
#[tauri::command]
async fn edit_protect(
    state: State<'_, AppState>,
    session: u64,
    open_password: Option<String>,
    owner_password: Option<String>,
    allow_print: bool,
    allow_copy: bool,
    allow_edit: bool,
) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.protect(open_password, owner_password, allow_print, allow_copy, allow_edit)?;
        edit_state(session, s)
    })
    .await
}

/// What a batch made: a copy per recipient that worked, and the recipients that did not, with why.
#[derive(serde::Serialize)]
struct BatchResult {
    folder: Option<String>,
    made: Vec<xms_core::deliveries::Delivery>,
    failed: Vec<(String, String)>,
}

/// One watermarked file per recipient, of what the session shows now (edits included), into a folder the user picks.
/// The session itself is left as it was. `folder` is `None` when the dialog was cancelled.
#[tauri::command]
async fn edit_forensic_batch(app: AppHandle, state: State<'_, AppState>, session: u64, recipients: Vec<String>, note: String, strength: f32) -> CmdResult<BatchResult> {
    session_of(&state, session)?;
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().set_title("选择保存每位收件人副本的文件夹").blocking_pick_folder())
        .await
        .map_err(err)?;
    let Some(picked) = picked else { return Ok(BatchResult { folder: None, made: vec![], failed: vec![] }) };
    let dir = picked.into_path().map_err(err)?;
    let db = state.db.clone();
    let names: Vec<String> = recipients.iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).collect();
    if names.is_empty() {
        return Err("no recipients".into());
    }
    let folder = dir.to_string_lossy().into_owned();
    with_edit(&state, session, move |s| {
        let lib = Library::open(&db)?;
        let todo: Vec<(String, String)> = names.iter().map(|n| (n.clone(), note.clone())).collect();
        let results = lib.deliver_batch(s, &todo, &dir, strength.clamp(0.8, 6.0))?;
        let (mut made, mut failed) = (vec![], vec![]);
        for (r, n) in results.into_iter().zip(&names) {
            match r {
                Ok(d) => made.push(d),
                Err(e) => failed.push((n.clone(), e.to_string())),
            }
        }
        Ok(BatchResult { folder: Some(folder), made, failed })
    })
    .await
}

/// Reads the delivery ID from a leaked picture or PDF and finds who the copy was for.
#[tauri::command]
async fn trace_leak(state: State<'_, AppState>, path: String) -> CmdResult<Option<xms_core::deliveries::Trace>> {
    with_lib(&state, move |lib| lib.trace_file(std::path::Path::new(&path))).await
}

/// A picture of the file being traced (first page of a PDF, or the image); empty when it cannot be drawn.
#[tauri::command]
async fn trace_preview(path: String) -> CmdResult<Response> {
    let png = tauri::async_runtime::spawn_blocking(move || xms_core::deliveries::trace_preview(std::path::Path::new(&path)).unwrap_or_default())
        .await
        .map_err(err)?;
    Ok(Response::new(png))
}

/// What on a page can be picked and changed (text paragraphs, pictures, items added here).
#[tauri::command]
async fn edit_page_items(state: State<'_, AppState>, session: u64, page: usize, all: bool) -> CmdResult<xms_core::pdf_edit::PageItems> {
    with_edit(&state, session, move |s| s.page_items(page, all)).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn edit_item_text(state: State<'_, AppState>, session: u64, page: usize, kind: String, index: usize, text: String, format: xms_core::pdf_edit::TextFormat) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.item_set_text(page, &kind, index, &text, &format)?;
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_item_delete(state: State<'_, AppState>, session: u64, page: usize, kind: String, index: usize) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.item_delete(page, &kind, index)?;
        edit_state(session, s)
    })
    .await
}

/// Move (and for pictures and added items resize) an item to `rect`, a box as shown in points.
#[tauri::command]
async fn edit_item_place(state: State<'_, AppState>, session: u64, page: usize, kind: String, index: usize, rect: [f64; 4]) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.item_place(page, &kind, index, rect)?;
        edit_state(session, s)
    })
    .await
}

/// Ask for a picture and draw it in place of one on the page; `None` when that was cancelled.
#[tauri::command]
async fn edit_image_replace(app: AppHandle, state: State<'_, AppState>, session: u64, page: usize, kind: String, index: usize) -> CmdResult<Option<EditState>> {
    session_of(&state, session)?;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("图片", &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif"]).set_title("选择替换用的图片").blocking_pick_file()
    })
    .await
    .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(err)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(&path).map_err(err)?;
    with_edit(&state, session, move |s| {
        s.image_replace(page, &kind, index, &name, &bytes)?;
        edit_state(session, s).map(Some)
    })
    .await
}

/// Add a text box where the user clicked or dragged on the page.
#[tauri::command]
async fn edit_add_text_at(state: State<'_, AppState>, session: u64, page: usize, rect: [f64; 4], text: String, format: xms_core::pdf_edit::TextFormat) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.add_text_at(page, rect, &text, &format)?;
        edit_state(session, s)
    })
    .await
}

/// Ask for a picture and add it where the user clicked or dragged; `None` when that was cancelled.
#[tauri::command]
async fn edit_add_image_at(app: AppHandle, state: State<'_, AppState>, session: u64, page: usize, rect: [f64; 4]) -> CmdResult<Option<EditState>> {
    session_of(&state, session)?;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("图片", &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "gif"]).set_title("选择要添加的图片").blocking_pick_file()
    })
    .await
    .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let path = picked.into_path().map_err(err)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let bytes = std::fs::read(&path).map_err(err)?;
    with_edit(&state, session, move |s| {
        s.add_image_at(page, rect, &name, &bytes)?;
        edit_state(session, s).map(Some)
    })
    .await
}

#[tauri::command]
async fn edit_undo(state: State<'_, AppState>, session: u64) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.undo();
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_redo(state: State<'_, AppState>, session: u64) -> CmdResult<EditState> {
    with_edit(&state, session, move |s| {
        s.redo();
        edit_state(session, s)
    })
    .await
}

#[tauri::command]
async fn edit_render(state: State<'_, AppState>, session: u64, page: usize, scale: f64) -> CmdResult<Response> {
    with_edit(&state, session, move |s| s.render(page, scale)).await.map(Response::new)
}

/// Ask where to save with the system dialog (suggesting `<name>-edited.pdf` next to the original),
/// then write there. `None` when cancelled. The original file is never overwritten.
async fn save_with_dialog(
    app: AppHandle,
    state: &State<'_, AppState>,
    session: u64,
    suffix: &'static str,
    write: impl FnOnce(&EditSession, &str) -> anyhow::Result<()> + Send + 'static,
) -> CmdResult<Option<String>> {
    let rescan = app.clone();
    let source = with_edit(state, session, |s| Ok(s.source().to_string())).await?;
    let src = PathBuf::from(&source);
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "document".into());
    let dir = src.parent().map(|p| p.to_path_buf());
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file().add_filter("PDF", &["pdf"]).set_file_name(format!("{stem}-{suffix}.pdf"));
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.blocking_save_file()
    })
    .await
    .map_err(err)?;
    let Some(picked) = picked else { return Ok(None) };
    let mut path = picked.into_path().map_err(err)?;
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("pdf")) {
        path.set_extension("pdf");
    }
    let path = path.to_string_lossy().into_owned();
    let out = path.clone();
    with_edit(state, session, move |s| write(s, &path)).await?;
    // the new file may be in a folder that is scanned: index it now instead of waiting for the file watcher
    trigger_scan(&rescan);
    Ok(Some(out))
}

#[tauri::command]
async fn edit_save_as(app: AppHandle, state: State<'_, AppState>, session: u64) -> CmdResult<Option<String>> {
    save_with_dialog(app, &state, session, "edited", |s, p| s.save_as(p)).await
}

#[tauri::command]
async fn edit_extract(app: AppHandle, state: State<'_, AppState>, session: u64, pages: Vec<usize>) -> CmdResult<Option<String>> {
    save_with_dialog(app, &state, session, "extract", move |s, p| s.extract_to(&pages, p)).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            // Opening once creates the schema before any command races to do it.
            let db = dir.join("library.db");
            Library::open(&db)?;
            let watch = watch::init(app.handle());
            app.manage(AppState { db, scanning: AtomicBool::new(false), dirty: AtomicBool::new(false), purging: AtomicBool::new(false), cancel: Arc::new(AtomicBool::new(false)), watch, edits: Mutex::new(HashMap::new()), edit_seq: AtomicU64::new(1), docx_edits: Mutex::new(HashMap::new()), pptx_edits: Mutex::new(HashMap::new()), shows: Mutex::new(HashMap::new()) });
            watch::rewatch(app.handle());
            // fonts from the user's folders, loaded off the start-up path
            let font_db = app.state::<AppState>().db.clone();
            std::thread::spawn(move || {
                let _ = Library::open(&font_db).and_then(|l| l.apply_saved_fonts());
            });
            // finish a removal that was interrupted by quitting the app
            if Library::open(&app.state::<AppState>().db).and_then(|l| l.has_removed_sources()).unwrap_or(false) {
                start_purge(app.handle());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            edit_ai::plan_edit,
            edit_ai::apply_watermark,
            embed::list_embed_models,
            embed::get_embed_config,
            embed::set_embed_config,
            embed::download_embed_model,
            embed::delete_embed_model,
            embed::embed_status,
            ask::ask,
            ask::ask_document,
            ask::ask_cancel,
            ask::ask_history,
            ask::ask_history_delete,
            ask::ask_history_clear,
            ask::search_history,
            ask::search_history_add,
            ask::search_history_delete,
            ask::search_history_clear,
            ask::llm_status,
            models::list_models,
            models::get_llm_config,
            models::set_llm_config,
            models::test_api,
            models::download_model,
            models::cancel_download,
            models::delete_model,
            export_pdf,
            list_fonts,
            forensic_key_id,
            export_forensic_key,
            import_forensic_key,
            get_font_dirs,
            set_font_dirs,
            list_sources,
            add_source,
            default_extensions,
            get_index_limits,
            set_index_limits,
            set_source_extensions,
            remove_source,
            start_scan,
            is_scanning,
            search,
            touch_document,
            count_documents,
            status_counts,
            source_stats,
            format_counts,
            get_document,
            get_content,
            get_content_pages,
            get_thumbnail,
            trace_preview,
            render_preview,
            grid_meta,
            page_layer,
            grid_cells,
            grid_find,
            list_tags,
            tag_document,
            untag_document,
            delete_tag,
            open_document,
            reveal_document,
            trash_document,
            trash_documents,
            reveal_path,
            open_copy,
            edit_open,
            docx_open,
            docx_table,
            docx_object,
            docx_insert_picture,
            docx_close,
            docx_click,
            docx_select_word,
            docx_select_all,
            docx_type,
            docx_key,
            docx_format,
            docx_undo,
            docx_redo,
            docx_render,
            docx_save_as,
            pptx_open,
            show_open,
            show_close,
            show_next,
            show_prev,
            show_step_done,
            show_goto,
            show_frame,
            show_prefetch,
            show_transition_pack,
            show_step_pack,
            pptx_close,
            pptx_click,
            pptx_select_word,
            pptx_select_all,
            pptx_type,
            pptx_key,
            pptx_format,
            pptx_undo,
            pptx_redo,
            pptx_slide_insert,
            pptx_slide_duplicate,
            pptx_slide_delete,
            pptx_slide_move,
            pptx_slide_hide,
            pptx_table,
            pptx_object,
            pptx_insert_picture,
            pptx_render,
            pptx_save_as,
            edit_close,
            edit_state_of,
            edit_rotate,
            edit_delete,
            edit_move,
            edit_insert_blank,
            edit_insert_pdf,
            edit_add_content,
            edit_forensic,
            edit_protect,
            unlock_pdf,
            edit_forensic_batch,
            trace_leak,
            edit_page_items,
            edit_item_text,
            edit_item_delete,
            edit_item_place,
            edit_image_replace,
            edit_add_text_at,
            edit_add_image_at,
            edit_undo,
            edit_redo,
            edit_render,
            edit_save_as,
            edit_extract,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
