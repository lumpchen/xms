//! Changing a document by describing the change: a model turns the request into a watermark plan,
//! the person looks at it, and the PDF editor saves a copy with the watermark. Only the request text goes
//! to the model (an online one too), never the document.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use tauri::State;
use xms_core::ai_edit::{edit_messages, parse_edit_answer, EditAnswer, MarkState, WatermarkPlan};
use xms_core::pdf_edit::watermark_copy;

use crate::ask::{Chatter, CANCEL};
use crate::models::{models_dir, LlmConfig};
use crate::{err, with_lib, AppState, CmdResult};

/// Longest plan the model writes, in tokens.
const MAX_PLAN_TOKENS: usize = 300;

/// What the model makes of one request of the chat: `history` is the conversation so far (role, text), `marks` the
/// watermarks the document has now. Nothing is changed yet.
#[tauri::command]
pub async fn plan_edit(state: State<'_, AppState>, request: String, history: Vec<(String, String)>, marks: Vec<MarkState>) -> CmdResult<EditAnswer> {
    if request.trim().is_empty() {
        return Err("请先描述想要的修改".into());
    }
    let db = state.db.clone();
    let dir = models_dir(&state);
    tauri::async_runtime::spawn_blocking(move || -> Result<EditAnswer, String> {
        let cfg = LlmConfig::load(&xms_core::Library::open(&db).map_err(err)?);
        let model = Chatter::open(&cfg, &dir)?;
        CANCEL.store(false, Ordering::Relaxed);
        let answer = model.chat(&edit_messages(&request, &history, &marks), MAX_PLAN_TOKENS, &mut |_| true);
        // a model that fails or rambles still leaves the request's own words
        match answer {
            Ok(a) => parse_edit_answer(&a, &request, &marks).map_err(err),
            Err(e) => parse_edit_answer("", &request, &marks).map_err(|_| e),
        }
    })
    .await
    .map_err(err)?
}

/// Saves a copy of PDF `id` with the watermark of `plan` next to it; the original is not changed.
/// Returns the path of the copy.
#[tauri::command]
pub async fn apply_watermark(state: State<'_, AppState>, id: i64, plan: WatermarkPlan) -> CmdResult<String> {
    let doc = with_lib(&state, move |l| l.get_document(id)).await?.ok_or("找不到这个文档")?;
    if !doc.ext.eq_ignore_ascii_case("pdf") {
        return Err("目前只支持给 PDF 加水印".into());
    }
    let src = PathBuf::from(doc.path);
    let out = tauri::async_runtime::spawn_blocking(move || watermark_copy(&src, &plan)).await.map_err(err)?.map_err(err)?;
    Ok(out.to_string_lossy().into_owned())
}
