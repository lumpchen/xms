//! Editing a document by chatting: a model turns each request, with the conversation so far and the edits made
//! so far, into small checked operations (add, change or remove a watermark; an invisible watermark for a recipient;
//! rotate, delete or move pages, insert a blank one), and the document editor
//! carries them out. The model never touches the file.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A text watermark for some pages of a PDF (every page unless `pages` says otherwise).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatermarkPlan {
    pub text: String,
    /// points; 0 fits the text to the page
    pub font_size: f64,
    /// red, green, blue, each 0 to 1
    pub color: [f64; 3],
    /// 0 (invisible) to 1
    pub opacity: f64,
    /// degrees counter-clockwise
    pub rotation: f64,
    /// under the page content instead of over it
    pub behind: bool,
    /// Which pages: `all`, `odd`, `even`, `current`, or ranges counted from 1 such as `1-3,5,8-` (`8-` runs to the last page).
    #[serde(default = "all_pages")]
    pub pages: String,
}

fn all_pages() -> String {
    "all".into()
}

/// `spec` in its canonical form (see `WatermarkPlan::pages`), or `None` when it makes no sense.
fn page_spec(spec: &str) -> Option<String> {
    let s: String = spec.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let s = match s.as_str() {
        "" | "all" | "全部" | "所有" | "所有页" | "全部页" => return Some("all".into()),
        "odd" | "奇数" | "奇数页" => return Some("odd".into()),
        "even" | "偶数" | "偶数页" => return Some("even".into()),
        "current" | "当前" | "当前页" => return Some("current".into()),
        _ => s.replace('，', ",").replace(['–', '—', '~', '到', '至'], "-"),
    };
    let num = |t: &str| !t.is_empty() && t.len() <= 6 && t.bytes().all(|b| b.is_ascii_digit()) && t.parse::<usize>().map_or(false, |n| n >= 1);
    let ok = s.split(',').all(|part| match part.split_once('-') {
        None => num(part),
        Some((a, b)) => num(a) && (b.is_empty() || (num(b) && b.parse::<usize>().ok() >= a.parse::<usize>().ok())),
    });
    ok.then_some(s)
}

impl Default for WatermarkPlan {
    fn default() -> Self {
        Self { text: String::new(), font_size: 0.0, color: [0.6, 0.6, 0.6], opacity: 0.3, rotation: 45.0, behind: false, pages: all_pages() }
    }
}

/// The longest watermark text accepted.
const MAX_TEXT: usize = 60;

/// Whether a PDF text watermark can draw `c`: the standard fonts hold Western European characters only.
fn drawable(c: char) -> bool {
    let n = c as u32;
    n >= 0x20 && n != 0x7f && (n <= 0xFF && !(0x80..=0x9F).contains(&n) || matches!(n, 0x2013 | 0x2014 | 0x2018..=0x201D | 0x2022 | 0x2026 | 0x20AC))
}

impl WatermarkPlan {
    /// Brings every value into its range; refuses text that is empty, too long or has characters the PDF fonts lack.
    pub fn checked(mut self) -> Result<Self> {
        self.text = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.text.is_empty() {
            return Err(anyhow!("没有水印文字"));
        }
        if self.text.chars().count() > MAX_TEXT {
            return Err(anyhow!("水印文字太长（最多 {MAX_TEXT} 个字符）"));
        }
        if let Some(c) = self.text.chars().find(|c| !drawable(*c)) {
            return Err(anyhow!("PDF 水印目前只能使用西文字符，画不出“{c}”。请改用英文或拼音，例如 CONFIDENTIAL。"));
        }
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        self.font_size = fin(self.font_size, 0.0);
        self.font_size = if self.font_size <= 0.0 { 0.0 } else { self.font_size.clamp(8.0, 400.0) };
        self.opacity = fin(self.opacity, 0.3).clamp(0.05, 1.0);
        self.rotation = fin(self.rotation, 45.0).clamp(-90.0, 90.0);
        self.pages = page_spec(&self.pages).ok_or_else(|| anyhow!("看不懂要加水印的页码范围“{}”", self.pages))?;
        for c in &mut self.color {
            *c = fin(*c, 0.6).clamp(0.0, 1.0);
        }
        Ok(self)
    }
}

/// A watermark already in the document, as the model is told about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkState {
    pub id: u32,
    #[serde(flatten)]
    pub plan: WatermarkPlan,
}

/// One change to the watermarks.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum EditOp {
    /// a new watermark
    Add { plan: WatermarkPlan },
    /// watermark `id` becomes `plan` (the whole of it, already merged with what it was)
    Update { id: u32, plan: WatermarkPlan },
    Remove { id: u32 },
    RemoveAll,
}

/// A change that is not a watermark: done once to the working copy (and undone by undoing the editor).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditAction {
    /// the invisible, traceable watermark: one copy for one recipient on the working copy, or a file each for several
    Invisible { recipients: Vec<String>, note: String },
    /// turn pages by a multiple of 90 degrees (positive clockwise)
    RotatePages { pages: String, degrees: i64 },
    DeletePages { pages: String },
    /// move pages so that they start at page number `to` (from 1) of the result
    MovePages { pages: String, to: usize },
    /// a blank page that becomes page number `at` (from 1)
    BlankPage { at: usize },
}

/// What the model made of one request.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EditAnswer {
    pub ops: Vec<EditOp>,
    /// the other changes, done after the watermark operations
    pub actions: Vec<EditAction>,
    /// words for the person: an answer when the request was no edit, or a remark
    pub reply: String,
    /// the answer as the model would have written it, for the history of the conversation
    pub raw: String,
}

fn hex(c: [f64; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", (c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8)
}

fn plan_json(p: &WatermarkPlan) -> Value {
    serde_json::json!({"text": p.text, "color": hex(p.color), "opacity": p.opacity, "rotation": p.rotation, "font_size": p.font_size, "behind": p.behind, "pages": p.pages})
}

/// The history line for an answer: its operations in the form the model is asked to write.
fn answer_json(ops: &[EditOp], actions: &[EditAction], reply: &str) -> String {
    let list: Vec<Value> = ops
        .iter()
        .map(|o| match o {
            EditOp::Add { plan } => {
                let mut v = plan_json(plan);
                v["op"] = "add".into();
                v
            }
            EditOp::Update { id, plan } => {
                let mut v = plan_json(plan);
                v["op"] = "update".into();
                v["id"] = (*id).into();
                v
            }
            EditOp::Remove { id } => serde_json::json!({"op": "remove", "id": id}),
            EditOp::RemoveAll => serde_json::json!({"op": "remove", "id": "all"}),
        })
        .collect();
    let mut list = list;
    list.extend(actions.iter().filter_map(|a| serde_json::to_value(a).ok()));
    let mut v = serde_json::json!({ "ops": list });
    if !reply.is_empty() {
        v["reply"] = reply.into();
    }
    v.to_string()
}

/// How many earlier messages of the conversation the model is shown.
const HISTORY_MESSAGES: usize = 8;

const SYSTEM: &str = "你是 PDF 水印编辑助手。把用户的话转成 JSON，只输出 JSON，不要解释，不要代码块。格式：\n\
    {\"ops\":[操作,…],\"reply\":\"可选，给用户的一句话\"}\n\
    操作有三种：\n\
    {\"op\":\"add\", 水印字段}  新加一个水印\n\
    {\"op\":\"update\",\"id\":编号, 只写要改的字段}  修改已有水印（编号见“当前水印”）\n\
    {\"op\":\"remove\",\"id\":编号}  删除水印，id 写 \"all\" 表示全部\n\
    水印字段：\n\
    text：水印文字。PDF 只能画西文字符，所以中文要译成简短的英文大写词，例如 机密→CONFIDENTIAL，草稿→DRAFT，内部资料→INTERNAL USE ONLY，样本→SAMPLE，禁止复制→DO NOT COPY，已审核→REVIEWED；用户给的是英文就原样使用\n\
    color：十六进制颜色，默认 #999999（灰），红 #D32F2F，蓝 #1976D2，绿 #388E3C\n\
    opacity：0.05 到 1 的不透明度，“淡”用 0.2，默认 0.3，“明显”用 0.6；调整时可写 \"lighter\"（更淡）或 \"darker\"（更深）\n\
    rotation：逆时针角度，默认 45，“水平”0，“竖”90\n\
    font_size：字号（点），0 表示自动铺满页面，默认 0；调整时可写 \"bigger\" 或 \"smaller\"\n\
    behind：true 放在页面内容下面，默认 false\n\
    pages：all 全部页（默认）、odd 奇数页、even 偶数页、current 当前页，或从 1 数起的范围如 \"1-3,5\"、\"8-\"\n\
    规则：用户在调整已有水印（“角度30”“改成蓝色”“再淡一点”“字大一点”“删掉它”）就用 update 或 remove，只写用户提到的字段；只有要新水印才用 add。只有一个水印时，它就是用户说的“它”。\n\
    除水印外还有这些操作（页码从 1 数起，写法同 pages）：\n\
    {\"op\":\"invisible\",\"recipients\":[\"收件人姓名\",…],\"note\":\"可选备注\"}  加隐形水印（看不见、可追溯到收件人）；收件人姓名必须是用户说过的原话\n\
    {\"op\":\"rotate_pages\",\"pages\":\"1-3\",\"degrees\":90}  旋转页面，degrees 是 90 的倍数，顺时针为正\n\
    {\"op\":\"delete_pages\",\"pages\":\"2,5\"}  删除页面\n\
    {\"op\":\"move_pages\",\"pages\":\"5\",\"to\":1}  把页面移到第 to 页的位置\n\
    {\"op\":\"blank_page\",\"at\":3}  插入空白页，成为第 at 页\n\
    不是编辑要求的话（提问、闲聊），ops 写 []，在 reply 里简短回答。\n\
    例：“加一个红色的机密水印，淡一点” → {\"ops\":[{\"op\":\"add\",\"text\":\"CONFIDENTIAL\",\"color\":\"#D32F2F\",\"opacity\":0.2,\"rotation\":45,\"font_size\":0,\"behind\":false,\"pages\":\"all\"}]}\n\
    例：（已有 1 号水印）“角度30” → {\"ops\":[{\"op\":\"update\",\"id\":1,\"rotation\":30}]}\n\
    例：（已有 1 号水印）“再淡一点” → {\"ops\":[{\"op\":\"update\",\"id\":1,\"opacity\":\"lighter\"}]}\n\
    例：（已有 1 号水印）“只要偶数页” → {\"ops\":[{\"op\":\"update\",\"id\":1,\"pages\":\"even\"}]}\n\
    例：“把水印删掉” → {\"ops\":[{\"op\":\"remove\",\"id\":\"all\"}]}\n\
    例：“给张三和李四各做一份隐形水印的副本” → {\"ops\":[{\"op\":\"invisible\",\"recipients\":[\"张三\",\"李四\"],\"note\":\"\"}]}\n\
    例：“把第 3 页顺时针转 90 度” → {\"ops\":[{\"op\":\"rotate_pages\",\"pages\":\"3\",\"degrees\":90}]}\n\
    例：“删掉第 2 页和第 5 页” → {\"ops\":[{\"op\":\"delete_pages\",\"pages\":\"2,5\"}]}";

/// The chat messages for one turn: the instructions, the last few messages of the conversation (`history`:
/// role `user` / `assistant`, the assistant's being what `EditAnswer::raw` gave), and the request together with
/// the watermarks the document has now.
pub fn edit_messages(request: &str, history: &[(String, String)], marks: &[MarkState]) -> Vec<(String, String)> {
    let mut m = vec![("system".to_string(), SYSTEM.to_string())];
    let from = history.len().saturating_sub(HISTORY_MESSAGES);
    for (role, text) in &history[from..] {
        let role = if role == "assistant" { "assistant" } else { "user" };
        m.push((role.into(), text.clone()));
    }
    let state = if marks.is_empty() {
        "当前水印：（还没有）".to_string()
    } else {
        let list: Vec<Value> = marks
            .iter()
            .map(|k| {
                let mut v = plan_json(&k.plan);
                v["id"] = k.id.into();
                v
            })
            .collect();
        format!("当前水印：{}", Value::Array(list))
    };
    m.push(("user".into(), format!("{state}\n用户：{}", request.trim())));
    m
}

/// `#rgb`, `#rrggbb`, or three numbers (0–1 or 0–255) as red, green, blue in 0 to 1.
fn parse_color(v: &Value) -> Option<[f64; 3]> {
    match v {
        Value::String(s) => {
            let h = s.trim().trim_start_matches('#');
            let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
            if h.len() != 6 || !h.is_ascii() {
                return None;
            }
            let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|n| n as f64 / 255.0);
            Some([b(0)?, b(2)?, b(4)?])
        }
        Value::Array(a) if a.len() == 3 => {
            let n: Vec<f64> = a.iter().filter_map(Value::as_f64).collect();
            if n.len() != 3 {
                return None;
            }
            let scale = if n.iter().any(|x| *x > 1.0) { 255.0 } else { 1.0 };
            Some([n[0] / scale, n[1] / scale, n[2] / scale])
        }
        _ => None,
    }
}

/// Chinese watermark wordings and the English the model is told to turn them into.
const TERMS: [(&str, &str); 6] = [("机密", "CONFIDENTIAL"), ("草稿", "DRAFT"), ("内部资料", "INTERNAL USE ONLY"), ("样本", "SAMPLE"), ("禁止复制", "DO NOT COPY"), ("已审核", "REVIEWED")];

const COLOR_WORDS: &[&str] = &["红", "蓝", "绿", "黄", "黑", "白", "灰", "橙", "紫", "粉", "青", "棕", "颜色", "red", "blue", "green", "yellow", "black", "white", "gray", "grey", "orange", "purple", "pink", "colo", "#"];
const OPACITY_WORDS: &[&str] = &["透明", "淡", "浅", "深", "明显", "清晰", "不透", "opacity", "transparen", "faint", "light", "dark", "bold", "visible", "subtle", "%"];
const ROTATION_WORDS: &[&str] = &["角度", "旋转", "斜", "水平", "横", "竖", "倾", "°", "rotat", "angle", "diagonal", "horizontal", "vertical", "tilt", "straight", "slant", "deg"];
const SIZE_WORDS: &[&str] = &["字号", "字体", "字大", "大小", "大一点", "小一点", "大些", "小些", "放大", "缩小", "font", "size", "bigger", "smaller", "larger", "big", "small", "tiny", "huge"];
const BEHIND_WORDS: &[&str] = &["下面", "底下", "下方", "上面", "上方", "前面", "后面", "背后", "置底", "置顶", "behind", "under", "over", "above", "below", "top", "beneath", "foreground", "background"];
const PAGE_WORDS: &[&str] = &["页", "page", "奇", "偶", "odd", "even", "current", "all", "每", "所有", "全部", "第", "last", "first", "末", "首"];
/// A request that starts a watermark, as against one that adjusts the last.
const NEW_WORDS: &[&str] = &["加上", "加一个", "加个", "添加", "新增", "再加", "另加", "add ", "new "];

/// Whether `request` (lower case) says anything about a field, by its `words`.
fn says(request: &str, words: &[&str]) -> bool {
    words.iter().any(|w| request.contains(w))
}

/// Whether `request` can be what gave the watermark the text `new`: it holds it, or the Chinese it translates, or quotes something.
fn gives_text(request: &str, new: &str) -> bool {
    let n = new.to_lowercase();
    request.contains(&n)
        || TERMS.iter().any(|(zh, en)| en.eq_ignore_ascii_case(new) && request.contains(zh))
        || (request.chars().any(|c| matches!(c, '“' | '”' | '"' | '「' | '」' | '‘' | '’')) && request.chars().any(|c| !c.is_ascii()))
}

/// Relative changes of opacity and size, which a small model is better at naming than at working out.
fn scaled(v: &Value, current: f64, up: &str, down: &str, f_up: f64, f_down: f64) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if s.eq_ignore_ascii_case(up) => Some(current * f_up),
        Value::String(s) if s.eq_ignore_ascii_case(down) => Some(current * f_down),
        Value::String(s) => s.trim().trim_end_matches('%').parse().ok(),
        _ => None,
    }
}

fn id_of(v: &Value) -> Option<u32> {
    v.get("id").and_then(|x| x.as_u64().map(|n| n as u32).or_else(|| x.as_str().and_then(|s| s.trim().parse().ok())))
}

fn wants_all(v: &Value) -> bool {
    v.get("id").and_then(Value::as_str).map_or(false, |s| matches!(s.trim().to_lowercase().as_str(), "all" | "*" | "全部" | "所有"))
}

/// `item` (one operation of the answer) read as a watermark over `base` (the defaults for a new one). A field is taken
/// from the model only when the request talks about it: a small model also fills in what it was not asked about,
/// copying it from earlier turns or guessing.
fn read_plan(item: &Value, request: &str, base: Option<&WatermarkPlan>) -> Result<WatermarkPlan> {
    let mut plan = base.cloned().unwrap_or_default();
    let take = |words: &[&str]| says(request, words);
    if let Some(t) = item.get("text").and_then(Value::as_str) {
        if base.is_none() || gives_text(request, t) {
            plan.text = t.to_string();
        }
    }
    if let Some(c) = item.get("color").and_then(parse_color).filter(|_| take(COLOR_WORDS)) {
        plan.color = c;
    }
    if let Some(o) = item.get("opacity").filter(|_| take(OPACITY_WORDS)).and_then(|v| scaled(v, plan.opacity, "darker", "lighter", 1.6, 0.55)) {
        plan.opacity = if o > 1.0 { o / 100.0 } else { o };
    }
    if let Some(r) = item.get("rotation").and_then(Value::as_f64).filter(|_| take(ROTATION_WORDS)) {
        plan.rotation = r;
    }
    if let Some(v) = item.get("font_size").filter(|_| take(SIZE_WORDS)) {
        // from "fit to the page" a relative change starts from a size that is about right for a short word
        let cur = if plan.font_size > 0.0 { plan.font_size } else { 72.0 };
        if let Some(s) = scaled(v, cur, "bigger", "smaller", 1.3, 0.75) {
            plan.font_size = s;
        }
    }
    if let Some(b) = item.get("behind").and_then(Value::as_bool).filter(|_| take(BEHIND_WORDS)) {
        plan.behind = b;
    }
    // “放在内容下面” is plain enough not to depend on the model
    if says(request, &["下面", "底下", "下方", "behind", "beneath", "underneath"]) {
        plan.behind = true;
    } else if says(request, &["上面", "上方", "前面", "on top", "above"]) {
        plan.behind = false;
    }
    if let Some(p) = item.get("pages").filter(|_| take(PAGE_WORDS)) {
        plan.pages = match p {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => "all".into(),
        };
    }
    plan.checked()
}

const INVISIBLE_WORDS: &[&str] = &["隐形", "不可见", "看不见", "暗水印", "溯源", "追溯", "追踪", "invisible", "forensic", "traceable", "trace", "fingerprint", "hidden watermark"];
const ROTATE_PAGE_WORDS: &[&str] = &["旋转", "转", "rotate", "turn", "clockwise", "顺时针", "逆时针", "倒", "upside"];
const DELETE_PAGE_WORDS: &[&str] = &["删", "去掉", "移除", "delete", "remove", "drop", "discard"];
const MOVE_PAGE_WORDS: &[&str] = &["移", "挪", "调到", "放到", "移动", "move", "reorder", "swap", "前面", "最前", "最后", "end", "first", "last"];
const BLANK_PAGE_WORDS: &[&str] = &["空白", "空页", "blank", "empty page"];

/// A page spec that names pages (not `all`, not only a keyword the editor cannot resolve without context beyond odd/even/current).
fn action_pages(item: &Value) -> Result<String> {
    let raw = match item.get("pages") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(anyhow!("没有说明要操作哪些页")),
    };
    page_spec(&raw).ok_or_else(|| anyhow!("看不懂页码范围“{raw}”"))
}

fn whole_number(item: &Value, key: &str) -> Option<i64> {
    item.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)).or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

/// The action `item` asks for, when it is one (`Ok(None)` for a watermark operation). Every action has to be
/// something the request itself talks about: a small model invents operations nobody asked for.
fn read_action(item: &Value, request: &str) -> Result<Option<EditAction>> {
    let mut kind = item.get("op").and_then(Value::as_str).unwrap_or("").to_lowercase();
    // “删掉第 2 页” written as a watermark removal: it names pages, not a watermark
    if matches!(kind.as_str(), "remove" | "delete") && item.get("pages").is_some() && item.get("id").is_none() && says(request, &["页", "page"]) && !says(request, &["水印", "watermark"]) {
        kind = "delete_pages".into();
    }
    match kind.as_str() {
        "invisible" => {
            if !says(request, INVISIBLE_WORDS) {
                return Err(anyhow!("没听懂这个要求，可以换个说法，例如“给张三做一份隐形水印的副本”"));
            }
            let mut recipients: Vec<String> = Vec::new();
            if let Some(a) = item.get("recipients").and_then(Value::as_array) {
                for r in a.iter().filter_map(Value::as_str).map(str::trim).filter(|r| !r.is_empty()) {
                    // names are only what the person said
                    if request.contains(&r.to_lowercase()) && !recipients.iter().any(|x| x == r) {
                        recipients.push(r.to_string());
                    }
                }
            }
            if recipients.is_empty() {
                return Err(anyhow!("隐形水印要写明给谁（收件人姓名），例如“给张三做一份隐形水印的副本”"));
            }
            if recipients.len() > 50 {
                return Err(anyhow!("一次最多 50 位收件人"));
            }
            let note = item.get("note").and_then(Value::as_str).unwrap_or("").trim().chars().take(200).collect();
            Ok(Some(EditAction::Invisible { recipients, note }))
        }
        "rotate_pages" => {
            if !says(request, ROTATE_PAGE_WORDS) {
                return Err(anyhow!("没听懂这个要求，可以换个说法，例如“把第 3 页顺时针转 90 度”"));
            }
            let degrees = whole_number(item, "degrees").unwrap_or(90);
            if degrees % 90 != 0 || degrees == 0 || degrees.abs() > 360 {
                return Err(anyhow!("页面只能旋转 90 度的倍数"));
            }
            Ok(Some(EditAction::RotatePages { pages: action_pages(item)?, degrees }))
        }
        "delete_pages" => {
            if !says(request, DELETE_PAGE_WORDS) {
                return Err(anyhow!("没听懂这个要求，可以换个说法，例如“删掉第 2 页”"));
            }
            Ok(Some(EditAction::DeletePages { pages: action_pages(item)? }))
        }
        "move_pages" => {
            if !says(request, MOVE_PAGE_WORDS) {
                return Err(anyhow!("没听懂这个要求，可以换个说法，例如“把第 5 页移到最前面”"));
            }
            let to = whole_number(item, "to").filter(|n| *n >= 1).ok_or_else(|| anyhow!("没说要移到第几页"))? as usize;
            Ok(Some(EditAction::MovePages { pages: action_pages(item)?, to }))
        }
        "blank_page" => {
            if !says(request, BLANK_PAGE_WORDS) {
                return Err(anyhow!("没听懂这个要求，可以换个说法，例如“在第 3 页前插入一页空白页”"));
            }
            let at = whole_number(item, "at").filter(|n| *n >= 1).ok_or_else(|| anyhow!("没说要插在第几页"))? as usize;
            Ok(Some(EditAction::BlankPage { at }))
        }
        _ => Ok(None),
    }
}

/// What a request such as “再淡一点” asks for, read from its words alone: for when the model's answer is unusable.
fn by_words(request: &str, marks: &[MarkState]) -> Option<EditOp> {
    let last = marks.last()?;
    let item = if says(request, &["淡一点", "更淡", "浅一点", "再淡", "lighter", "fainter"]) {
        serde_json::json!({"opacity": "lighter"})
    } else if says(request, &["深一点", "更深", "明显一点", "更明显", "darker", "stronger"]) {
        serde_json::json!({"opacity": "darker"})
    } else if says(request, &["大一点", "更大", "放大", "bigger", "larger"]) {
        serde_json::json!({"font_size": "bigger"})
    } else if says(request, &["小一点", "更小", "缩小", "smaller"]) {
        serde_json::json!({"font_size": "smaller"})
    } else if says(request, &["删掉", "删除", "去掉", "移除", "取消水印", "remove", "delete"]) {
        return Some(if says(request, &["全部", "所有", "all"]) { EditOp::RemoveAll } else { EditOp::Remove { id: last.id } });
    } else {
        return None;
    };
    read_plan(&item, request, Some(&last.plan)).ok().map(|plan| EditOp::Update { id: last.id, plan })
}

/// The operations in a model's answer, read leniently and checked against `request` and the watermarks `marks`
/// the document has. An answer in the older shape (one flat watermark, no `ops`) is understood too.
///
/// A request that adds nothing (no “加上” or “add” in it) cannot add a watermark when there is one already: it
/// changes the last one, whatever the model said; and the other way round, a request that adds does not change.
pub fn parse_edit_answer(answer: &str, request: &str, marks: &[MarkState]) -> Result<EditAnswer> {
    let req = request.to_lowercase();
    let parsed = (|| -> Result<(Vec<Value>, String)> {
        let (from, to) = (answer.find('{'), answer.rfind('}'));
        let (Some(from), Some(to)) = (from, to.filter(|t| Some(*t) > from)) else {
            return Err(anyhow!("模型没有给出可用的方案"));
        };
        let v: Value = serde_json::from_str(&answer[from..=to]).map_err(|_| anyhow!("模型给出的方案无法解析"))?;
        let reply = v.get("reply").and_then(Value::as_str).unwrap_or_default().trim().to_string();
        let items = match v.get("ops") {
            Some(Value::Array(a)) => a.clone(),
            _ if v.get("op").is_some() || v.get("text").is_some() || v.get("id").is_some() => vec![v],
            _ => Vec::new(),
        };
        Ok((items, reply))
    })();
    let (items, reply) = match parsed {
        Ok(x) => x,
        Err(e) => {
            // no usable answer: the request's own words may still be enough
            return match by_words(&req, marks) {
                Some(op) => Ok(EditAnswer { raw: answer_json(std::slice::from_ref(&op), &[], ""), ops: vec![op], actions: vec![], reply: String::new() }),
                None => Err(e),
            };
        }
    };
    let adds = says(&req, NEW_WORDS);
    let single = items.len() == 1;
    let mut now: Vec<MarkState> = marks.to_vec();
    let mut ops: Vec<EditOp> = Vec::new();
    let mut actions: Vec<EditAction> = Vec::new();
    for item in &items {
        if let Some(a) = read_action(item, &req)? {
            actions.push(a);
            continue;
        }
        let mut kind = item.get("op").and_then(Value::as_str).unwrap_or("").to_lowercase();
        if kind != "remove" {
            if single && !now.is_empty() && kind == "add" && !adds {
                kind = "update".into();
            } else if single && kind == "update" && adds {
                kind = "add".into();
            } else if kind != "add" && kind != "update" {
                kind = if now.is_empty() || adds { "add".into() } else { "update".into() };
            }
        }
        let target = id_of(item).and_then(|id| now.iter().position(|k| k.id == id)).or(if id_of(item).is_none() { now.len().checked_sub(1) } else { None });
        match kind.as_str() {
            "add" => ops.push(EditOp::Add { plan: read_plan(item, &req, None)? }),
            "update" => {
                let Some(i) = target.or(now.len().checked_sub(1).filter(|_| single)) else {
                    return Err(anyhow!("没有找到要修改的水印"));
                };
                let plan = read_plan(item, &req, Some(&now[i].plan))?;
                if plan != now[i].plan {
                    now[i].plan = plan.clone();
                    ops.push(EditOp::Update { id: now[i].id, plan });
                }
            }
            _ => {
                if wants_all(item) || (item.get("id").is_none() && says(&req, &["全部", "所有", "all"])) {
                    now.clear();
                    ops.push(EditOp::RemoveAll);
                } else {
                    let Some(i) = target else { return Err(anyhow!("没有找到要删除的水印")) };
                    ops.push(EditOp::Remove { id: now[i].id });
                    now.remove(i);
                }
            }
        }
    }
    if ops.is_empty() && actions.is_empty() && reply.is_empty() {
        if let Some(op) = by_words(&req, marks) {
            ops.push(op);
        } else {
            return Err(anyhow!("没听懂这个要求，可以换个说法，例如“加一个红色的机密水印”"));
        }
    }
    Ok(EditAnswer { raw: answer_json(&ops, &actions, &reply), ops, actions, reply })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(id: u32, text: &str) -> MarkState {
        MarkState { id, plan: WatermarkPlan { text: text.into(), color: [0.0, 0.5, 0.0], opacity: 0.7, rotation: 0.0, pages: "even".into(), ..Default::default() } }
    }
    fn parse(answer: &str, request: &str, marks: &[MarkState]) -> Result<EditAnswer> {
        parse_edit_answer(answer, request, marks)
    }
    fn only_plan(a: &EditAnswer) -> &WatermarkPlan {
        match &a.ops[..] {
            [EditOp::Add { plan }] | [EditOp::Update { plan, .. }] => plan,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_add_becomes_a_plan_with_the_defaults_for_what_is_missing() {
        let a = parse(r##"好的：{"ops":[{"op":"add","text":"  DRAFT  ","opacity":30,"rotation":400,"font_size":2,"color":[255,0,0],"pages":"odd"}]}"##, "加上草稿水印，红色，透明度30，角度400，字号2，页 odd", &[]).unwrap();
        let p = only_plan(&a);
        assert_eq!((p.text.as_str(), p.opacity, p.rotation, p.font_size, p.color, p.pages.as_str()), ("DRAFT", 0.3, 90.0, 8.0, [1.0, 0.0, 0.0], "odd"));
        // what the request does not talk about stays at its default, whatever the model wrote
        let d = parse(r##"{"ops":[{"op":"add","text":"DRAFT","opacity":0.9,"rotation":10,"color":"#0000FF","pages":"odd"}]}"##, "加上草稿水印", &[]).unwrap();
        assert_eq!((only_plan(&d).opacity, only_plan(&d).rotation, only_plan(&d).pages.as_str(), only_plan(&d).color), (0.3, 45.0, "all", [0.6, 0.6, 0.6]));
        // one flat object (no ops) is an add when there is nothing yet; "#f00" works
        let b = parse(r##"{"text":"A","color":"#f00"}"##, "add a red watermark", &[]).unwrap();
        assert_eq!(only_plan(&b).color, [1.0, 0.0, 0.0]);
        assert!(a.raw.contains("\"op\":\"add\"") && a.raw.contains("DRAFT"));
    }

    #[test]
    fn pages_are_read_and_normalised() {
        let pages = |j: &str| parse(&format!(r#"{{"ops":[{{"op":"add","text":"A","pages":{j}}}]}}"#), "加上水印，页", &[]).map(|a| only_plan(&a).pages.clone());
        assert_eq!(pages(r#""Odd""#).unwrap(), "odd");
        assert_eq!(pages(r#""偶数页""#).unwrap(), "even");
        assert_eq!(pages(r#""1-3, 5，8-""#).unwrap(), "1-3,5,8-");
        assert_eq!(pages("2").unwrap(), "2");
        for bad in ["0", "3-1", "x", "1-2-3", "-4"] {
            assert!(pages(&format!("\"{bad}\"")).is_err(), "{bad}");
        }
    }

    #[test]
    fn unusable_answers_are_refused_with_a_reason() {
        assert!(parse("抱歉我不明白", "加上水印", &[]).is_err());
        assert!(parse("{not json}", "加上水印", &[]).is_err());
        assert!(parse(r#"{"ops":[{"op":"add","text":""}]}"#, "加上水印", &[]).is_err());
        let e = parse(r#"{"ops":[{"op":"add","text":"机密"}]}"#, "加上水印", &[]).unwrap_err().to_string();
        assert!(e.contains("西文字符") && e.contains('机'), "{e}");
        assert!(parse(&format!("{{\"ops\":[{{\"op\":\"add\",\"text\":\"{}\"}}]}}", "A".repeat(61)), "加上水印", &[]).is_err());
        assert!(parse(r#"{"ops":[{"op":"add","text":"Café €5"}]}"#, "加上水印", &[]).is_ok());
        // an answer without operations and without words is no answer
        assert!(parse(r#"{"ops":[]}"#, "嗯", &[]).is_err());
    }

    #[test]
    fn a_change_takes_only_what_the_request_talks_about() {
        let marks = [mark(1, "12332dfwfwe")];
        // the model fills in defaults for everything
        let junk = r##"{"ops":[{"op":"update","id":1,"text":"CONFIDENTIAL","color":"#D32F2F","opacity":0.2,"rotation":30,"font_size":0,"behind":false,"pages":"all"}]}"##;
        let a = parse(junk, "角度30", &marks).unwrap();
        let p = only_plan(&a);
        assert_eq!((p.text.as_str(), p.rotation, p.pages.as_str(), p.opacity, p.color), ("12332dfwfwe", 30.0, "even", 0.7, marks[0].plan.color));
        assert!(matches!(a.ops[0], EditOp::Update { id: 1, .. }));
        let p = parse(junk, "改成红色，透明度 20", &marks).unwrap();
        let p = only_plan(&p);
        assert_eq!((p.text.as_str(), p.opacity, p.rotation, p.pages.as_str()), ("12332dfwfwe", 0.2, 0.0, "even"));
        assert!(p.color[0] > 0.8);
        // new text only when the request holds it (or its Chinese, or quotes something)
        assert_eq!(only_plan(&parse(junk, "字体小一点", &marks).unwrap()).text, "12332dfwfwe");
        assert_eq!(only_plan(&parse(junk, "把水印换成机密", &marks).unwrap()).text, "CONFIDENTIAL");
        assert_eq!(only_plan(&parse(junk, "换成 confidential", &marks).unwrap()).text, "CONFIDENTIAL");
    }

    #[test]
    fn what_the_request_does_decides_between_adding_and_changing() {
        let marks = [mark(1, "ONE")];
        // the model says add, the request only adjusts: the last watermark changes
        let a = parse(r#"{"ops":[{"op":"add","text":"DRAFT","rotation":30}]}"#, "角度30", &marks).unwrap();
        assert!(matches!(a.ops[0], EditOp::Update { id: 1, .. }), "{:?}", a.ops);
        assert_eq!(only_plan(&a).text, "ONE");
        // the model says update, the request adds: a new one, with nothing taken from the old
        let a = parse(r#"{"ops":[{"op":"update","id":1,"text":"DRAFT","opacity":0.2}]}"#, "再加一个 DRAFT 水印，淡一点", &marks).unwrap();
        assert!(matches!(a.ops[0], EditOp::Add { .. }), "{:?}", a.ops);
        assert_eq!((only_plan(&a).pages.as_str(), only_plan(&a).opacity), ("all", 0.2));
        // “below the content” is understood without the model, and an update that changes nothing is no update
        let b = parse(r#"{"ops":[{"op":"add","text":"DRAFT","behind":false}]}"#, "加上 DRAFT 水印，放在内容下面", &marks).unwrap();
        assert!(only_plan(&b).behind);
        assert!(parse(r#"{"ops":[{"op":"update","id":1,"text":"ONE"}]}"#, "你能做什么", &marks).is_err());
    }

    #[test]
    fn relative_words_are_worked_out_here() {
        let marks = [mark(1, "ONE")];
        let p = only_plan(&parse(r#"{"ops":[{"op":"update","id":1,"opacity":"lighter"}]}"#, "再淡一点", &marks).unwrap()).opacity;
        assert!((p - 0.7 * 0.55).abs() < 1e-9, "{p}");
        let s = only_plan(&parse(r#"{"ops":[{"op":"update","id":1,"font_size":"smaller"}]}"#, "字体小一点", &marks).unwrap()).font_size;
        assert_eq!(s, 54.0); // from "fit to the page" counted as 72
        // the model's answer is garbage but the words are plain
        let a = parse("```json {   \"behind\": false, \"opacity\": 0.2, \"opacity\": 0.3, \"pages\": \"even\", \"rot", "再淡一点", &marks).unwrap();
        assert!(matches!(a.ops[..], [EditOp::Update { id: 1, .. }]));
        assert!(only_plan(&a).opacity < 0.7);
    }

    #[test]
    fn watermarks_are_removed_by_id_or_all() {
        let marks = [mark(1, "ONE"), mark(2, "TWO")];
        assert_eq!(parse(r#"{"ops":[{"op":"remove","id":1}]}"#, "删掉第一个", &marks).unwrap().ops, vec![EditOp::Remove { id: 1 }]);
        assert_eq!(parse(r#"{"ops":[{"op":"remove","id":"all"}]}"#, "把水印都删掉", &marks).unwrap().ops, vec![EditOp::RemoveAll]);
        assert!(parse(r#"{"ops":[{"op":"remove","id":9}]}"#, "删掉第九个", &marks).is_err());
        // a single change to an id that does not exist goes to the last watermark (a small model miscounts)
        assert!(matches!(parse(r#"{"ops":[{"op":"update","id":9,"rotation":10}]}"#, "角度10", &marks).unwrap().ops[..], [EditOp::Update { id: 2, .. }]));
    }

    #[test]
    fn a_reply_without_operations_is_an_answer() {
        let a = parse(r#"{"ops":[],"reply":"可以加水印、改水印。"}"#, "你能做什么", &[]).unwrap();
        assert!(a.ops.is_empty() && a.reply.starts_with("可以"));
    }

    #[test]
    fn the_model_is_shown_the_conversation_and_the_watermarks_now() {
        let marks = [mark(1, "12332dfwfwe")];
        let history = vec![("user".to_string(), "加上水印".to_string()), ("assistant".to_string(), "{\"ops\":[]}".to_string())];
        let m = edit_messages("角度30", &history, &marks);
        assert_eq!(m.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["system", "user", "assistant", "user"]);
        let last = &m[3].1;
        assert!(last.contains("12332dfwfwe") && last.contains("#008000") && last.contains("\"id\":1") && last.ends_with("角度30"));
        assert!(edit_messages("加上水印", &[], &[])[1].1.contains("还没有"));
        // only the last few messages
        let long: Vec<(String, String)> = (0..20).map(|i| ("user".to_string(), i.to_string())).collect();
        assert_eq!(edit_messages("x", &long, &[]).len(), 1 + HISTORY_MESSAGES + 1);
    }

    #[test]
    fn actions_need_the_request_to_ask_for_them_and_take_only_names_the_person_said() {
        let r = |a: &str, q: &str| parse(a, q, &[]);
        let a = r(r#"{"ops":[{"op":"invisible","recipients":["张三","王五","李四"],"note":"Q3"}]}"#, "给张三和李四各做一份隐形水印的副本").unwrap();
        assert_eq!(a.actions, vec![EditAction::Invisible { recipients: vec!["张三".into(), "李四".into()], note: "Q3".into() }]);
        assert!(a.ops.is_empty() && a.raw.contains("\"invisible\""));
        // a model that invents an operation nobody asked for is not obeyed
        assert!(r(r#"{"ops":[{"op":"delete_pages","pages":"1"}]}"#, "加一个机密水印").is_err());
        assert!(r(r#"{"ops":[{"op":"invisible","recipients":["王五"]}]}"#, "加个隐形水印").is_err());
        let d = r(r#"{"ops":[{"op":"remove","pages":"2,5"}]}"#, "删掉第2页和第5页").unwrap();
        assert_eq!(d.actions, vec![EditAction::DeletePages { pages: "2,5".into() }]);
        let t = r(r#"{"ops":[{"op":"rotate_pages","pages":"3","degrees":90}]}"#, "把第3页顺时针转90度").unwrap();
        assert_eq!(t.actions, vec![EditAction::RotatePages { pages: "3".into(), degrees: 90 }]);
        assert!(r(r#"{"ops":[{"op":"rotate_pages","pages":"3","degrees":45}]}"#, "把第3页转45度").is_err());
        let m = r(r#"{"ops":[{"op":"move_pages","pages":"5","to":1}]}"#, "把第5页移到最前面").unwrap();
        assert_eq!(m.actions, vec![EditAction::MovePages { pages: "5".into(), to: 1 }]);
        let b = r(r#"{"ops":[{"op":"blank_page","at":3}]}"#, "在第3页插入一页空白页").unwrap();
        assert_eq!(b.actions, vec![EditAction::BlankPage { at: 3 }]);
    }
}
