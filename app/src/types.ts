// Mirrors the serde output of xms-core's model types.

export interface FontDir {
  path: string;
  exists: boolean;
  files: number;
}

export interface Source {
  id: number;
  path: string;
  extensions: string[];
}

/** Limits deciding which files are read whole and how much of a big file is indexed. */
export interface IndexLimits {
  largeFileMb: number;
  partialPages: number;
  ooxmlHeadMb: number;
}

export interface Doc {
  id: number;
  source_id: number;
  path: string;
  name: string;
  ext: string;
  size: number;
  mtime: number;
  hash: string;
  title: string | null;
  author: string | null;
  created: string | null;
  modified: string | null;
  pages: number | null;
  status: string;
  error: string | null;
  indexed_at: number;
  tags: string[];
}

export interface Tag {
  id: number;
  name: string;
  color: string | null;
  count: number;
}

/** One worksheet's layout (sizes in pixels); merges are [row0, col0, row1, col1], all from 0. */
export interface GridSheet {
  name: string;
  rows: number;
  cols: number;
  default_col: number;
  default_row: number;
  col_sizes: [number, number][];
  row_sizes: [number, number][];
  merges: [number, number, number, number][];
  gridlines: boolean;
}

/** A cell with something to show; kind: n number, t text, b boolean, e error. */
export interface GridCell {
  r: number;
  c: number;
  text: string;
  kind: "n" | "t" | "b" | "e";
  bold: boolean;
  italic: boolean;
  underline: boolean;
  strike: boolean;
  size?: number | null;
  color?: string | null;
  fill?: string | null;
  align?: "left" | "center" | "right" | null;
  wrap: boolean;
}

/** What can be selected on a rendered page, in page points; images are [x, y, w, h]. */
export interface PageLayer {
  w: number;
  h: number;
  lines: { x: number; y: number; w: number; h: number; text: string }[];
  images: [number, number, number, number][];
}

export interface GridMatch {
  sheet: number;
  sheet_name: string;
  r: number;
  c: number;
  text: string;
}

export interface SearchHit {
  doc: Doc;
  snippet: string | null;
  /** PDF: page (from 0) of the first match, when the index knows its pages */
  page?: number | null;
}

export interface ScanReport {
  added: number;
  updated: number;
  unchanged: number;
  removed: number;
  failed: number;
}

/** A page the answer to a question was drawn from. */
export interface Passage {
  doc_id: number;
  name: string;
  /** from 0; absent for formats without pages */
  page: number | null;
  text: string;
}

export interface LlmStatus {
  /** "local" or "api" */
  backend: "local" | "api";
  /** the model file, or the online model's name */
  label: string;
  ready: boolean;
  /** the host questions are sent to, for an online model */
  host: string | null;
  dir: string;
}

export interface ModelInfo {
  id: string;
  name: string;
  desc: string;
  size: number;
  downloaded: boolean;
  path: string | null;
  active: boolean;
  /** a file from the models folder or chosen by the user, not from the catalog */
  custom: boolean;
}

export interface EmbedConfigView {
  enabled: boolean;
  path: string | null;
}

export interface EmbedStatus {
  /** the model making the vectors, when there is one and it is switched on */
  model: string | null;
  done: number;
  total: number;
  running: boolean;
}

export interface ApiView {
  provider: string;
  base_url: string;
  model: string;
  has_key: boolean;
}

export interface LlmConfigView {
  mode: "local" | "api";
  local_path: string | null;
  api: ApiView;
  hf_endpoint: string;
}

export interface LlmConfigInput {
  mode: "local" | "api";
  local_path: string | null;
  api: { provider: string; base_url: string; model: string; /** undefined keeps the saved key, "" removes it */ key?: string };
  hf_endpoint: string;
}

/** How many files (and bytes) of one format or one status. */
export interface Tally {
  key: string;
  files: number;
  bytes: number;
}

/** What a folder holds, see `SourceStats` in xms-core. */
export interface SourceStats {
  source_id: number;
  files: number;
  bytes: number;
  formats: Tally[];
  /** ok | pending | error | needs_ocr | ocr_unavailable | unsupported | too_large */
  statuses: Tally[];
  largest: { id: number; name: string; size: number } | null;
  failed: { id: number; name: string; error: string | null }[];
}

/** A text watermark for some pages of a PDF. */
export interface WatermarkPlan {
  text: string;
  /** points; 0 fits the text to the page */
  font_size: number;
  /** red, green, blue, each 0 to 1 */
  color: [number, number, number];
  opacity: number;
  /** degrees counter-clockwise */
  rotation: number;
  /** under the page content */
  behind: boolean;
  /** `all`, `odd`, `even`, `current`, or ranges counted from 1 such as `1-3,5,8-` */
  pages: string;
}

/** A watermark the document has, as the model is told about it. */
export type MarkState = WatermarkPlan & { id: number };

/** One change to the watermarks, from the model. */
export type EditOp =
  | { op: "add"; plan: WatermarkPlan }
  | { op: "update"; id: number; plan: WatermarkPlan }
  | { op: "remove"; id: number }
  | { op: "removeall" };

/** A change that is not a watermark, done once to the working copy. Pages are a spec as in `WatermarkPlan.pages`; `to` and `at` count from 1. */
export type EditAction =
  | { op: "invisible"; recipients: string[]; note: string }
  | { op: "rotate_pages"; pages: string; degrees: number }
  | { op: "delete_pages"; pages: string }
  | { op: "move_pages"; pages: string; to: number }
  | { op: "blank_page"; at: number };

export interface EditAnswer {
  ops: EditOp[];
  /** the other changes, done after the watermark operations */
  actions: EditAction[];
  /** words for the person: an answer when the request was no edit */
  reply: string;
  /** the answer in the model's own form, for the conversation history */
  raw: string;
}

/** Who a leaked picture or PDF was sent to. */
export interface LeakTrace {
  detection: { id: number; scale: number; sync: number; confidence: number; repaired: boolean };
  delivery: { id: number; document: string; recipient: string; note: string; output: string; created_at: number } | null;
}

export interface BatchResult {
  /** null when the folder dialog was cancelled */
  folder: string | null;
  made: { id: number; recipient: string; output: string }[];
  failed: [string, string][];
}

/** A question asked in Q&A, with the answer and the passages shown with it. */
export interface AskEntry {
  id: number;
  question: string;
  answer: string;
  passages: Passage[];
  backend: "local" | "api";
  created_at: number;
}
