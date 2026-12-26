import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { ask, open, save } from "@tauri-apps/plugin-dialog";
import type { Doc, EditAnswer, MarkState, SourceStats, WatermarkPlan, EmbedConfigView, EmbedStatus, LlmConfigInput, LlmConfigView, LlmStatus, ModelInfo, AskEntry, Passage, ScanReport, GridCell, GridMatch, GridSheet, PageLayer, SearchHit, FontDir, IndexLimits, LeakTrace, BatchResult, Source, Tag } from "./types";

export const api = {
  /** reads the invisible watermark of a leaked screenshot or PDF; null when none was found */
  tracePreview: (path: string) => invoke<ArrayBuffer>("trace_preview", { path }),
  traceLeak: (path: string) => invoke<LeakTrace | null>("trace_leak", { path }),
  exportPdf: (id: number, path: string) => invoke<void>("export_pdf", { id, path }),
  listFonts: () => invoke<string[]>("list_fonts"),
  /** a short code that identifies the watermark key */
  forensicKeyId: () => invoke<string>("forensic_key_id"),
  exportForensicKey: (path: string) => invoke<void>("export_forensic_key", { path }),
  importForensicKey: (path: string) => invoke<void>("import_forensic_key", { path }),
  getFontDirs: () => invoke<FontDir[]>("get_font_dirs"),
  setFontDirs: (dirs: string[]) => invoke<FontDir[]>("set_font_dirs", { dirs }),
  listSources: () => invoke<Source[]>("list_sources"),
  sourceStats: () => invoke<SourceStats[]>("source_stats"),
  addSource: (path: string) => invoke<number>("add_source", { path }),
  defaultExtensions: () => invoke<string[]>("default_extensions"),
  getIndexLimits: () => invoke<IndexLimits>("get_index_limits"),
  setIndexLimits: (limits: IndexLimits) => invoke<IndexLimits>("set_index_limits", { limits }),
  setSourceExtensions: (id: number, extensions: string[]) => invoke<void>("set_source_extensions", { id, extensions }),
  removeSource: (id: number) => invoke<void>("remove_source", { id }),
  /** opens a password-protected PDF for this run; rejects with wrong-password / owner-password-needed */
  unlockPdf: (id: number, password: string) => invoke<void>("unlock_pdf", { id, password }),
  startScan: () => invoke<boolean>("start_scan"),
  isScanning: () => invoke<boolean>("is_scanning"),
  search: (text: string, tags: string[], ext: string | null, scope: string | null, limit: number, offset: number, sort: string | null = null, desc = false) =>
    invoke<SearchHit[]>("search", { text, tags, ext, scope, limit, offset, sort, desc }),
  touchDocument: (id: number) => invoke<void>("touch_document", { id }),
  formatCounts: () => invoke<[string, number][]>("format_counts"),
  statusCounts: () => invoke<[string, number][]>("status_counts"),
  countDocuments: () => invoke<number>("count_documents"),
  getDocument: (id: number) => invoke<Doc | null>("get_document", { id }),
  getContent: (id: number) => invoke<string>("get_content", { id }),
  getContentPages: (id: number) => invoke<string[]>("get_content_pages", { id }),
  getThumbnail: (id: number) => invoke<ArrayBuffer>("get_thumbnail", { id }),
  gridMeta: (id: number) => invoke<GridSheet[]>("grid_meta", { id }),
  gridCells: (id: number, sheet: number, r0: number, r1: number, c0: number, c1: number) =>
    invoke<GridCell[]>("grid_cells", { id, sheet, r0, r1, c0, c1 }),
  gridFind: (id: number, query: string, caseSensitive: boolean) => invoke<GridMatch[]>("grid_find", { id, query, caseSensitive }),
  pageLayer: (id: number, page: number) => invoke<PageLayer>("page_layer", { id, page }),
  renderPreview: (id: number, page: number, scale: number) =>
    invoke<ArrayBuffer>("render_preview", { id, page, scale }),
  listTags: () => invoke<Tag[]>("list_tags"),
  tagDocument: (id: number, name: string) => invoke<void>("tag_document", { id, name }),
  untagDocument: (id: number, name: string) => invoke<void>("untag_document", { id, name }),
  openDocument: (id: number) => invoke<void>("open_document", { id }),
  revealPath: (path: string) => invoke<void>("reveal_path", { path }),
  openCopy: (path: string) => invoke<void>("open_copy", { path }),
  planEdit: (request: string, history: [string, string][], marks: MarkState[]) => invoke<EditAnswer>("plan_edit", { request, history, marks }),
  applyWatermark: (id: number, plan: WatermarkPlan) => invoke<string>("apply_watermark", { id, plan }),
  /** the ids that are gone, and a line for each file that could not be moved */
  trashDocuments: (ids: number[]) => invoke<[number[], string[]]>("trash_documents", { ids }),
  trashDocument: (id: number) => invoke<void>("trash_document", { id }),
  revealDocument: (id: number) => invoke<void>("reveal_document", { id }),
  llmStatus: () => invoke<LlmStatus>("llm_status"),
  ask: (id: number, question: string, lang: string) => invoke<{ passages: Passage[]; text: string }>("ask", { id, question, lang }),
  askDocument: (id: number, docId: number, question: string, lang: string) => invoke<{ passages: Passage[]; text: string }>("ask_document", { id, docId, question, lang }),
  askCancel: () => invoke<void>("ask_cancel"),
  askHistory: (filter: string, limit = 100) => invoke<AskEntry[]>("ask_history", { filter, limit }),
  askHistoryDelete: (id: number) => invoke<void>("ask_history_delete", { id }),
  askHistoryClear: () => invoke<void>("ask_history_clear"),
  searchHistory: (filter: string, limit = 8) => invoke<string[]>("search_history", { filter, limit }),
  searchHistoryAdd: (query: string) => invoke<void>("search_history_add", { query }),
  searchHistoryDelete: (query: string) => invoke<void>("search_history_delete", { query }),
  searchHistoryClear: () => invoke<void>("search_history_clear"),
  listModels: () => invoke<{ dir: string; models: ModelInfo[] }>("list_models"),
  getLlmConfig: () => invoke<LlmConfigView>("get_llm_config"),
  setLlmConfig: (config: LlmConfigInput) => invoke<LlmConfigView>("set_llm_config", { config }),
  testApi: (api: LlmConfigInput["api"]) => invoke<string>("test_api", { api }),
  downloadModel: (id: string) => invoke<void>("download_model", { id }),
  cancelDownload: (id: string) => invoke<void>("cancel_download", { id }),
  deleteModel: (path: string) => invoke<void>("delete_model", { path }),
  listEmbedModels: () => invoke<{ dir: string; models: ModelInfo[] }>("list_embed_models"),
  getEmbedConfig: () => invoke<EmbedConfigView>("get_embed_config"),
  setEmbedConfig: (config: EmbedConfigView) => invoke<EmbedConfigView>("set_embed_config", { config }),
  downloadEmbedModel: (id: string) => invoke<void>("download_embed_model", { id }),
  deleteEmbedModel: (path: string) => invoke<void>("delete_embed_model", { path }),
  embedStatus: () => invoke<EmbedStatus>("embed_status"),
};

/** Progress of model downloads. */
export function onModelDownload(h: (p: { id: string; done: number; total: number }) => void): Promise<UnlistenFn> {
  return listen<{ id: string; done: number; total: number }>("model-download", (e) => h(e.payload));
}

/** Vectors being made for the documents' text: progress, and the end of a run. */
export function onEmbed(h: { progress: (done: number, total: number) => void; finished: (error: string | null) => void }): Promise<UnlistenFn[]> {
  return Promise.all([
    listen<{ done: number; total: number }>("embed-progress", (e) => h.progress(e.payload.done, e.payload.total)),
    listen<{ error: string | null }>("embed-finished", (e) => h.finished(e.payload.error)),
  ]);
}

export async function pickModelFile(): Promise<string | null> {
  const r = await open({ multiple: false, filters: [{ name: "GGUF", extensions: ["gguf"] }] });
  return typeof r === "string" ? r : null;
}

/** The passages found for question `id`, then its answer piece by piece. */
export function onAsk(handlers: { keywords?: (id: number, words: string[], semantic: boolean) => void; sources: (id: number, passages: Passage[]) => void; token: (id: number, text: string) => void }): Promise<UnlistenFn[]> {
  return Promise.all([
    listen<{ id: number; keywords: string[]; semantic: boolean }>("ask-keywords", (e) => handlers.keywords?.(e.payload.id, e.payload.keywords, e.payload.semantic)),
    listen<{ id: number; passages: Passage[] }>("ask-sources", (e) => handlers.sources(e.payload.id, e.payload.passages)),
    listen<{ id: number; text: string }>("ask-token", (e) => handlers.token(e.payload.id, e.payload.text)),
  ]);
}

/** State of a PDF page-editing session after any change (see `EditState` in the Tauri shell). */
export interface EditState {
  session: number;
  pages: number;
  /** `/Rotate` of each page: 0, 90, 180 or 270 */
  rotations: number[];
  canUndo: boolean;
  canRedo: boolean;
  /** changes whenever the document does; keys the page thumbnails */
  revision: number;
}

/** Content that can be added to PDF pages (see `AddSpec` in xms-core). */
export type Anchor =
  | "topLeft" | "topCenter" | "topRight"
  | "middleLeft" | "center" | "middleRight"
  | "bottomLeft" | "bottomCenter" | "bottomRight";
export type Rgb = [number, number, number];
export type FontFamily = "helvetica" | "times" | "courier";

export type AddSpec =
  | { kind: "headerFooter"; texts: string[]; fontSize: number; color: Rgb; family: FontFamily; startNumber: number; replace: boolean }
  | { kind: "bates"; digits: number; start: number; prefix: string; suffix: string; slot: number; fontSize: number; color: Rgb }
  | { kind: "watermark"; text: string; fontSize: number; color: Rgb; opacity: number; rotation: number; behind: boolean }
  | { kind: "background"; color: Rgb; opacity: number }
  | { kind: "text"; text: string; size: number; color: Rgb; family: FontFamily; bold: boolean; italic: boolean; anchor: Anchor; margin: number }
  | { kind: "image"; anchor: Anchor; margin: number; widthPercent: number };

/**
 * PDF page editing. The session holds a working copy in the backend; the original file is never
 * changed, and the dialogs that pick files to insert or save to are opened by the backend.
 */
/** What can be picked on a page: text paragraphs, pictures, and items added in this editor. Boxes are in points as shown, from the bottom-left. */
export type ItemKind = "text" | "image" | "addedText" | "addedImage";
export interface PageItem {
  kind: ItemKind;
  index: number;
  rect: [number, number, number, number];
  text: string;
  size: number;
  color: Rgb;
  family: FontFamily;
  bold: boolean;
  italic: boolean;
  align: TextAlign;
}
export type TextAlign = "left" | "center" | "right" | "justify";
/** how text is to look; fields left out stay as they are */
export interface TextFormat {
  family?: FontFamily;
  bold?: boolean;
  italic?: boolean;
  align?: TextAlign;
  size?: number;
  color?: Rgb;
}
export interface PageItems {
  width: number;
  height: number;
  items: PageItem[];
}

/** The formatting at the caret of a Word document being edited. */
export interface DocxFormat {
  bold: boolean;
  italic: boolean;
  underline: boolean;
  size: number;
  font: string;
  /** `#rrggbb` */
  color: string;
  highlight: string | null;
  align: "left" | "center" | "right" | "justify";
}

/** State of a Word editing session after any change; positions are in page points. */
export interface DocxEdit {
  session: number;
  pages: number;
  revision: number;
  canUndo: boolean;
  canRedo: boolean;
  caret: { page: number; x: number; y: number; h: number } | null;
  rects: { page: number; x: number; y: number; w: number; h: number }[];
  hasSelection: boolean;
  selectedText: string;
  format: DocxFormat;
  /** PowerPoint: the text box being edited */
  frame?: { page: number; x: number; y: number; w: number; h: number } | null;
  /** PowerPoint: the slides (from 0) hidden in the slide show */
  hidden?: number[];
  /** The selected shape, picture or table (points on its slide) */
  object?: { page: number; kind: "picture" | "table" | "group" | "shape" | "other"; x: number; y: number; w: number; h: number; rot: number; crop: [number, number, number, number] | null; editing: boolean; floating?: boolean; wrap?: string } | null;
  /** The table the caret is in (cell from 0) */
  table?: { rows: number; cols: number; row: number; col: number } | null;
}

export const docxEdit = {
  open: (id: number) => invoke<DocxEdit>("docx_open", { id }),
  close: (session: number) => invoke<void>("docx_close", { session }),
  click: (session: number, page: number, x: number, y: number, extend: boolean) => invoke<DocxEdit>("docx_click", { session, page, x, y, extend }),
  selectWord: (session: number, page: number, x: number, y: number) => invoke<DocxEdit>("docx_select_word", { session, page, x, y }),
  selectAll: (session: number) => invoke<DocxEdit>("docx_select_all", { session }),
  type: (session: number, text: string) => invoke<DocxEdit>("docx_type", { session, text }),
  key: (session: number, key: string, shift: boolean, ctrl: boolean) => invoke<DocxEdit>("docx_key", { session, key, shift, ctrl }),
  format: (session: number, kind: string, value: string) => invoke<DocxEdit>("docx_format", { session, kind, value }),
  undo: (session: number) => invoke<DocxEdit>("docx_undo", { session }),
  redo: (session: number) => invoke<DocxEdit>("docx_redo", { session }),
  table: (session: number, op: string, value?: string) => invoke<DocxEdit>("docx_table", { session, op, value }),
  object: (session: number, op: string, value?: string) => invoke<DocxEdit>("docx_object", { session, op, value }),
  insertPicture: (session: number, path: string) => invoke<DocxEdit>("docx_insert_picture", { session, path }),
  render: (session: number, page: number, scale: number) => invoke<ArrayBuffer>("docx_render", { session, page, scale }),
  /** asks where to save; null when cancelled */
  saveAs: (session: number) => invoke<string | null>("docx_save_as", { session }),
};

/** The same operations for a PowerPoint deck: a page is a slide. */
export const pptxEdit = {
  open: (id: number) => invoke<DocxEdit>("pptx_open", { id }),
  close: (session: number) => invoke<void>("pptx_close", { session }),
  click: (session: number, page: number, x: number, y: number, extend: boolean) => invoke<DocxEdit>("pptx_click", { session, page, x, y, extend }),
  selectWord: (session: number, page: number, x: number, y: number) => invoke<DocxEdit>("pptx_select_word", { session, page, x, y }),
  selectAll: (session: number) => invoke<DocxEdit>("pptx_select_all", { session }),
  type: (session: number, text: string) => invoke<DocxEdit>("pptx_type", { session, text }),
  key: (session: number, key: string, shift: boolean, ctrl: boolean) => invoke<DocxEdit>("pptx_key", { session, key, shift, ctrl }),
  format: (session: number, kind: string, value: string) => invoke<DocxEdit>("pptx_format", { session, kind, value }),
  undo: (session: number) => invoke<DocxEdit>("pptx_undo", { session }),
  redo: (session: number) => invoke<DocxEdit>("pptx_redo", { session }),
  /** a new blank slide at position `at` (from 0) */
  slideInsert: (session: number, at: number) => invoke<DocxEdit>("pptx_slide_insert", { session, at }),
  slideDuplicate: (session: number, pages: number[]) => invoke<DocxEdit>("pptx_slide_duplicate", { session, pages }),
  slideDelete: (session: number, pages: number[]) => invoke<DocxEdit>("pptx_slide_delete", { session, pages }),
  /** move `pages` so they start at position `to` of the deck without them */
  slideMove: (session: number, pages: number[], to: number) => invoke<DocxEdit>("pptx_slide_move", { session, pages, to }),
  /** hide the slides from the slide show, or show them again when they are all hidden */
  slideHide: (session: number, pages: number[]) => invoke<DocxEdit>("pptx_slide_hide", { session, pages }),
  /** a change to the table the caret is in: row_above row_below col_left col_right delete_row delete_col, or fill (value: #rrggbb or none) */
  table: (session: number, op: string, value?: string) => invoke<DocxEdit>("pptx_table", { session, op, value }),
  /** a change to the selected object: xform ("x,y,w,h,rot"), fill, line (#rrggbb or none), line_width, front, back, forward, backward, delete, duplicate, crop ("l,t,r,b" edge moves), replace (a picture file) */
  object: (session: number, op: string, value?: string) => invoke<DocxEdit>("pptx_object", { session, op, value }),
  insertPicture: (session: number, path: string) => invoke<DocxEdit>("pptx_insert_picture", { session, path }),
  /** `prompts`: draw as in an editor, with these texts in empty placeholders (keys title, subtitle, body, chart, table, picture, media, diagram) */
  render: (session: number, page: number, scale: number, prompts?: Record<string, string>) => invoke<ArrayBuffer>("pptx_render", { session, page, scale, prompts }),
  /** asks where to save; null when cancelled */
  saveAs: (session: number) => invoke<string | null>("pptx_save_as", { session }),
};

export const pdfEdit = {
  open: (id: number) => invoke<EditState>("edit_open", { id }),
  close: (session: number) => invoke<void>("edit_close", { session }),
  rotate: (session: number, pages: number[], degrees: number) => invoke<EditState>("edit_rotate", { session, pages, degrees }),
  delete: (session: number, pages: number[]) => invoke<EditState>("edit_delete", { session, pages }),
  /** move `pages` so they start at position `to` of the resulting document */
  move: (session: number, pages: number[], to: number) => invoke<EditState>("edit_move", { session, pages, to }),
  insertBlank: (session: number, at: number) => invoke<EditState>("edit_insert_blank", { session, at }),
  /** asks for a PDF; null when the dialog was cancelled */
  insertPdf: (session: number, at: number) => invoke<EditState | null>("edit_insert_pdf", { session, at }),
  /** adds content to pages; for an image the backend asks for the file, and null means that was cancelled */
  addContent: (session: number, pages: number[], spec: AddSpec) => invoke<EditState | null>("edit_add_content", { session, pages, spec }),
  /** `all`: also the page's own text and pictures, not only what was added here */
  pageItems: (session: number, page: number, all: boolean) => invoke<PageItems>("edit_page_items", { session, page, all }),
  itemText: (session: number, page: number, kind: ItemKind, index: number, text: string, format: TextFormat) =>
    invoke<EditState>("edit_item_text", { session, page, kind, index, text, format }),
  itemDelete: (session: number, page: number, kind: ItemKind, index: number) => invoke<EditState>("edit_item_delete", { session, page, kind, index }),
  itemPlace: (session: number, page: number, kind: ItemKind, index: number, rect: [number, number, number, number]) =>
    invoke<EditState>("edit_item_place", { session, page, kind, index, rect }),
  /** asks for a picture; null when the dialog was cancelled */
  imageReplace: (session: number, page: number, kind: ItemKind, index: number) =>
    invoke<EditState | null>("edit_image_replace", { session, page, kind, index }),
  /** a text box where the user clicked (empty box) or dragged; rect is in points as shown, from the bottom-left */
  addTextAt: (session: number, page: number, rect: [number, number, number, number], text: string, format: TextFormat) =>
    invoke<EditState>("edit_add_text_at", { session, page, rect, text, format }),
  /** asks for a picture; null when the dialog was cancelled */
  addImageAt: (session: number, page: number, rect: [number, number, number, number]) =>
    invoke<EditState | null>("edit_add_image_at", { session, page, rect }),
  /** adds the invisible, traceable watermark of a new delivery for `recipient` to every page */
  forensic: (session: number, recipient: string, note: string, strength: number) =>
    invoke<{ state: EditState; delivery: { id: number; recipient: string } }>("edit_forensic", { session, recipient, note, strength }),
  /** one watermarked file per recipient, into a folder the user picks */
  forensicBatch: (session: number, recipients: string[], note: string, strength: number) =>
    invoke<BatchResult>("edit_forensic_batch", { session, recipients, note, strength }),
  /** password-protect the document in the session (written by the next save) */
  protect: (session: number, openPassword: string, ownerPassword: string, allowPrint: boolean, allowCopy: boolean, allowEdit: boolean) =>
    invoke<EditState>("edit_protect", { session, openPassword: openPassword || null, ownerPassword: ownerPassword || null, allowPrint, allowCopy, allowEdit }),
  undo: (session: number) => invoke<EditState>("edit_undo", { session }),
  redo: (session: number) => invoke<EditState>("edit_redo", { session }),
  render: (session: number, page: number, scale: number) => invoke<ArrayBuffer>("edit_render", { session, page, scale }),
  /** asks where to save; resolves to the saved path, or null when cancelled */
  saveAs: (session: number) => invoke<string | null>("edit_save_as", { session }),
  extract: (session: number, pages: number[]) => invoke<string | null>("edit_extract", { session, pages }),
};

/** Ask where to save a PDF; null when the user cancels. */
export async function pickImagePath(): Promise<string | null> {
  const r = await open({ multiple: false, filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff"] }] });
  return typeof r === "string" ? r : null;
}

export async function pickPdfPath(defaultName: string): Promise<string | null> {
  const r = await save({ defaultPath: defaultName, filters: [{ name: "PDF", extensions: ["pdf"] }] });
  return typeof r === "string" ? r : null;
}

/** Ask where to save the watermark key file; null when cancelled. */
export async function pickKeySavePath(defaultName: string): Promise<string | null> {
  const r = await save({ defaultPath: defaultName, filters: [{ name: "xms-app key", extensions: ["txt"] }] });
  return typeof r === "string" ? r : null;
}

export async function pickKeyFile(): Promise<string | null> {
  const r = await open({ multiple: false, filters: [{ name: "xms-app key", extensions: ["txt"] }] });
  return typeof r === "string" ? r : null;
}

export async function pickFolder(): Promise<string | null> {
  const r = await open({ directory: true, multiple: false });
  return typeof r === "string" ? r : null;
}

export function onScan(handlers: {
  started?: () => void;
  progress?: (r: ScanReport) => void;
  /** phase 1 done: every file is listed (searchable by name) */
  listed?: (r: ScanReport) => void;
  /** phase 2: content extraction progress */
  indexing?: (done: number, total: number) => void;
  finished?: (r: ScanReport) => void;
  error?: (msg: string) => void;
}): Promise<UnlistenFn[]> {
  return Promise.all([
    listen<ScanReport>("scan-listed", (e) => handlers.listed?.(e.payload)),
    listen<{ done: number; total: number }>("index-progress", (e) =>
      handlers.indexing?.(e.payload.done, e.payload.total),
    ),
    listen("scan-started", () => handlers.started?.()),
    listen<ScanReport>("scan-progress", (e) => handlers.progress?.(e.payload)),
    listen<ScanReport>("scan-finished", (e) => handlers.finished?.(e.payload)),
    listen<string>("scan-error", (e) => handlers.error?.(e.payload)),
  ]);
}

/** PNG bytes from a preview command → object URL, or null when the backend sent nothing. */
export function pngToUrl(buf: ArrayBuffer): string | null {
  return buf.byteLength === 0 ? null : URL.createObjectURL(new Blob([buf], { type: "image/png" }));
}

/** Yes/no confirmation. The Tauri dialog plugin replaces window.confirm with an async version, so use `ask`. */
export async function confirmAction(message: string): Promise<boolean> {
  if ("__TAURI_INTERNALS__" in window) return ask(message, { title: "xms-app", kind: "warning" });
  return window.confirm(message);
}

/** Where a slide show is after any move. */
export interface ShowInfo {
  slide: number;
  slides: number;
  /** slide size in points */
  slideW: number;
  slideH: number;
  /** place among the slides the show visits (from 1), and how many it visits */
  position: number;
  total: number;
  steps: number;
  step: number;
  /** a build step is playing, or starts once the transition is over */
  playing: boolean;
  /** seconds of the transition into this slide; 0 for none */
  transition: number;
  /** seconds of the build step that plays */
  stepDuration: number;
  ended: boolean;
  notes: string;
}

export const showApi = {
  /** `edit`: a text editing session whose working copy is shown instead of the file */
  open: (id: number, edit: number | null, start: number) => invoke<ShowInfo & { session: number }>("show_open", { id, edit, start }),
  close: (session: number) => invoke<void>("show_close", { session }),
  next: (session: number) => invoke<ShowInfo>("show_next", { session }),
  prev: (session: number) => invoke<ShowInfo>("show_prev", { session }),
  stepDone: (session: number) => invoke<ShowInfo>("show_step_done", { session }),
  goto: (session: number, slide: number) => invoke<ShowInfo>("show_goto", { session, slide }),
  /** draws the neighbouring slides ahead of time */
  /** the pictures and layer placements of the transition into the slide, for the graphics card (empty: ask for frames) */
  transitionPack: (session: number, scale: number, frames: number) => invoke<ArrayBuffer>("show_transition_pack", { session, scale, frames }),
  /** the pictures and shape placements of the build step that plays, for the graphics card (empty: ask for frames) */
  stepPack: (session: number, scale: number, frames: number) => invoke<ArrayBuffer>("show_step_pack", { session, scale, frames }),
  prefetch: (session: number, scale: number) => invoke<void>("show_prefetch", { session, scale }),
  /** phase: "transition" (t from 0 to 1), "step" (t in seconds) or "static" */
  frame: (session: number, phase: "transition" | "step" | "static", t: number, scale: number) => invoke<ArrayBuffer>("show_frame", { session, phase, t, scale }),
};
