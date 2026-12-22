import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import type { Doc, GridCell, GridSheet } from "../types";
import { t } from "../i18n";

const ROW_BLOCK = 60;
const COL_BLOCK = 16;
const COL_HDR_H = 22;
/** Most extra empty rows and columns shown after the data, so a small sheet still fills the view. */
const MIN_ROWS = 60;
const MIN_COLS = 26;
const KEY_COLS = 4096;

/** A, B, … Z, AA, AB, … */
function colName(c: number): string {
  let s = "";
  for (let n = c + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
}

/** Index of the last entry of the ascending array `edges` that is <= x. */
function indexAt(edges: Float64Array, x: number): number {
  let lo = 0;
  let hi = edges.length - 2;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (edges[mid] <= x) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

function edgesOf(count: number, def: number, sizes: [number, number][]): Float64Array {
  const over = new Map(sizes);
  const e = new Float64Array(count + 1);
  for (let i = 0; i < count; i++) e[i + 1] = e[i] + (over.get(i) ?? def);
  return e;
}

/** A cell the find bar jumped to (n changes on every jump so the same cell can be visited again). */
export interface SheetFocus {
  sheet: number;
  r: number;
  c: number;
  n: number;
}

/** One sheet as a spreadsheet grid: column letters, row numbers, only the cells in view are drawn and fetched. */
function Grid({ doc, sheet, meta, focus }: { doc: Doc; sheet: number; meta: GridSheet; focus: SheetFocus | null }) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const [scroll, setScroll] = useState({ x: 0, y: 0 });
  const [view, setView] = useState({ w: 600, h: 400 });
  const [version, setVersion] = useState(0);
  const [selected, setSelected] = useState<{ r: number; c: number } | null>(null);
  const data = useRef(new Map<number, GridCell>());
  const asked = useRef(new Set<string>());

  const rows = Math.max(meta.rows + 20, MIN_ROWS);
  const cols = Math.max(meta.cols + 4, MIN_COLS);
  const colX = useMemo(() => edgesOf(cols, meta.default_col, meta.col_sizes), [cols, meta]);
  const rowY = useMemo(() => edgesOf(rows, meta.default_row, meta.row_sizes), [rows, meta]);
  const rowHdrW = Math.max(40, String(rows).length * 9 + 16);

  // merged cells: where each starts, and which cells they cover
  const { origin, covered } = useMemo(() => {
    const origin = new Map<number, [number, number, number, number]>();
    const covered = new Set<number>();
    for (const m of meta.merges) {
      const [r0, c0, r1, c1] = m;
      origin.set(r0 * KEY_COLS + c0, m);
      if ((r1 - r0 + 1) * (c1 - c0 + 1) > 20000) continue;
      for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) if (r !== r0 || c !== c0) covered.add(r * KEY_COLS + c);
    }
    return { origin, covered };
  }, [meta]);

  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    const measure = () => setView({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // the cells in view, with a margin
  const r0 = Math.max(0, indexAt(rowY, scroll.y) - 2);
  const r1 = Math.min(rows - 1, indexAt(rowY, scroll.y + view.h) + 2);
  const c0 = Math.max(0, indexAt(colX, scroll.x) - 1);
  const c1 = Math.min(cols - 1, indexAt(colX, scroll.x + view.w) + 1);

  // fetch the blocks of cells that come into view
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  // a find match: scroll the cell into the middle of the view and select it
  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!focus || !el) return;
    const r = Math.min(Math.max(0, focus.r), rows - 1);
    const c = Math.min(Math.max(0, focus.c), cols - 1);
    const left = colX[c];
    const top = rowY[r];
    el.scrollLeft = Math.max(0, left - el.clientWidth / 2 + (colX[c + 1] - left) / 2);
    el.scrollTop = Math.max(0, top - el.clientHeight / 2 + (rowY[r + 1] - top) / 2);
    setScroll({ x: el.scrollLeft, y: el.scrollTop });
    setSelected({ r, c });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus?.n]);

  useEffect(() => {
    for (let rb = Math.floor(r0 / ROW_BLOCK); rb <= Math.floor(r1 / ROW_BLOCK); rb++) {
      for (let cb = Math.floor(c0 / COL_BLOCK); cb <= Math.floor(c1 / COL_BLOCK); cb++) {
        const id = `${rb}:${cb}`;
        if (asked.current.has(id)) continue;
        asked.current.add(id);
        api
          .gridCells(doc.id, sheet, rb * ROW_BLOCK, (rb + 1) * ROW_BLOCK, cb * COL_BLOCK, (cb + 1) * COL_BLOCK)
          .then((cells) => {
            for (const c of cells) data.current.set(c.r * KEY_COLS + c.c, c);
            if (alive.current) setVersion((v) => v + 1);
          })
          .catch(() => asked.current.delete(id));
      }
    }
  }, [doc.id, sheet, r0, r1, c0, c1]);

  const cellsOut = [];
  for (let r = r0; r <= r1; r++) {
    for (let c = c0; c <= c1; c++) {
      const key = r * KEY_COLS + c;
      if (covered.has(key)) continue;
      const m = origin.get(key);
      const [er, ec] = m ? [m[2], m[3]] : [r, c];
      const cell = data.current.get(key);
      const top = rowY[r];
      const left = colX[c];
      let width = colX[Math.min(ec, cols - 1) + 1] - left;
      const height = rowY[Math.min(er, rows - 1) + 1] - top;
      if (width <= 0 || height <= 0) continue;
      const kind = cell?.kind ?? "t";
      const align = cell?.align ?? (kind === "n" ? "right" : kind === "t" ? "left" : "center");
      const wrap = !!cell?.wrap;
      // text that is wider than its cell runs on over the empty cells to its right
      let spill = false;
      if (cell?.text && !wrap && align === "left" && !m) {
        for (let k = c + 1; k < Math.min(cols, c + 24); k++) {
          const next = data.current.get(r * KEY_COLS + k);
          if ((next && next.text) || covered.has(r * KEY_COLS + k) || origin.has(r * KEY_COLS + k)) break;
          width += colX[k + 1] - colX[k];
          spill = true;
          if (width > view.w) break;
        }
      }
      const fontScale = cell?.size ? cell.size / 11 : 1;
      const on = selected && selected.r === r && selected.c === c;
      cellsOut.push(
        <div
          key={key}
          className={"sg-cell" + (on ? " on" : "") + (wrap ? " wrap" : "") + (spill ? " spill" : "")}
          style={{
            left,
            top,
            width,
            height,
            textAlign: align as "left" | "right" | "center",
            background: cell?.fill ?? undefined,
            color: cell?.color ?? undefined,
            fontWeight: cell?.bold ? 700 : undefined,
            fontStyle: cell?.italic ? "italic" : undefined,
            textDecoration: [cell?.underline ? "underline" : "", cell?.strike ? "line-through" : ""].filter(Boolean).join(" ") || undefined,
            fontSize: fontScale !== 1 ? `${13 * fontScale}px` : undefined,
            borderColor: meta.gridlines ? undefined : "transparent",
          }}
          onMouseDown={() => setSelected({ r, c })}
          title={cell?.text && cell.text.length > 40 ? cell.text : undefined}
        >
          {cell?.text}
        </div>,
      );
    }
  }

  const colHeads = [];
  for (let c = c0; c <= c1; c++) {
    const w = colX[c + 1] - colX[c];
    if (w <= 0) continue;
    colHeads.push(
      <div key={c} className={"sg-head" + (selected?.c === c ? " on" : "")} style={{ left: colX[c], width: w }}>
        {colName(c)}
      </div>,
    );
  }
  const rowHeads = [];
  for (let r = r0; r <= r1; r++) {
    const h = rowY[r + 1] - rowY[r];
    if (h <= 0) continue;
    rowHeads.push(
      <div key={r} className={"sg-head" + (selected?.r === r ? " on" : "")} style={{ top: rowY[r], height: h }}>
        {r + 1}
      </div>,
    );
  }

  void version; // re-render when cells arrive
  return (
    <div className="sg-grid" style={{ gridTemplateColumns: `${rowHdrW}px 1fr`, gridTemplateRows: `${COL_HDR_H}px 1fr` }}>
      <div className="sg-corner" />
      <div className="sg-colheads">
        <div style={{ position: "absolute", left: 0, top: 0, height: "100%", width: colX[cols], transform: `translateX(${-scroll.x}px)` }}>{colHeads}</div>
      </div>
      <div className="sg-rowheads">
        <div style={{ position: "absolute", left: 0, top: 0, width: "100%", height: rowY[rows], transform: `translateY(${-scroll.y}px)` }}>{rowHeads}</div>
      </div>
      <div className="sg-body" ref={bodyRef} onScroll={(e) => setScroll({ x: e.currentTarget.scrollLeft, y: e.currentTarget.scrollTop })}>
        <div className="sg-canvas" style={{ width: colX[cols], height: rowY[rows] }}>
          {cellsOut}
        </div>
      </div>
    </div>
  );
}

/** A workbook shown like a spreadsheet, with its sheets as tabs underneath. */
export function SheetGrid({ doc, sheet = 0, focus = null }: { doc: Doc; sheet?: number; focus?: SheetFocus | null }) {
  const [meta, setMeta] = useState<GridSheet[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [si, setSi] = useState(sheet);

  useEffect(() => {
    setMeta(null);
    setErr(null);
    let live = true;
    api
      .gridMeta(doc.id)
      .then((m) => {
        if (!live) return;
        setMeta(m);
        setSi(Math.min(Math.max(0, sheet), Math.max(0, m.length - 1)));
      })
      .catch((e) => live && setErr(String(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc.id, doc.indexed_at]);

  // a different hit in the same workbook: show its sheet
  useEffect(() => {
    if (meta) setSi(Math.min(Math.max(0, sheet), Math.max(0, meta.length - 1)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sheet]);

  // find jumped to a cell on another sheet
  useEffect(() => {
    if (meta && focus) setSi(Math.min(Math.max(0, focus.sheet), Math.max(0, meta.length - 1)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus?.n]);

  if (err) return <div className="muted">{t("此类型暂无预览")}</div>;
  if (!meta) {
    return (
      <div className="pv-loading static" role="status">
        <span className="spinner" />
        <span>{t("正在打开…")}</span>
      </div>
    );
  }
  if (meta.length === 0) return <div className="muted">{t("没有可显示的工作表")}</div>;
  const cur = meta[Math.min(si, meta.length - 1)];
  return (
    <div className="sg">
      <Grid key={`${doc.id}:${doc.indexed_at}:${si}`} doc={doc} sheet={si} meta={cur} focus={focus && focus.sheet === si ? focus : null} />
      {meta.length > 1 && (
        <div className="sheet-tabs" role="tablist" aria-label={t("工作表")}>
          {meta.map((m, i) => (
            <button key={i} role="tab" aria-selected={i === si} className={i === si ? "on" : ""} title={m.name} onClick={() => setSi(i)}>
              {m.name}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
