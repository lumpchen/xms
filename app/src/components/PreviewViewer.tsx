import { SELECTABLE, SelectLayer } from "./SelectLayer";
import { FindBar } from "./FindBar";
import { FindHighlights } from "./FindHighlights";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { api, confirmAction, docxEdit, pptxEdit, pdfEdit, pickPdfPath, pngToUrl, type AddSpec } from "../api";
import { displayName } from "../format";
import type { Doc } from "../types";
import { AiChatPanel } from "./AiChatPanel";
import { AddContentDialog, type AddKind } from "./AddContentDialog";
import { PageGrid, range } from "./PageGrid";
import { PageItemsLayer } from "./PageItemsLayer";
import { PdfTools } from "./PdfTools";
import { ForensicDialog } from "./ForensicDialog";
import { EncryptDialog } from "./EncryptDialog";
import { usePdfEditor } from "./usePdfEditor";
import { useDocxEditor } from "./useDocxEditor";
import { DocxToolbar } from "./DocxToolbar";
import { DocxEditLayer } from "./DocxEditLayer";
import { SlideShow } from "./SlideShow";
import { t } from "../i18n";

/** Render resolution of the viewer (the side pane uses 1.6). A zoom of 100% shows the page at scale 1. */
const VIEW_SCALE = 2.5;
/** the page is re-rendered at the zoom's own resolution up to this scale (a pixel of the screen is a pixel of the render) */
const MAX_RENDER = 6;
const MIN_ZOOM = 10;
const MAX_ZOOM = 800;
/** Pictures are drawn once: the renderer caps their longer side, so a re-render at another scale would change the size of the picture. */
const PICTURE_EXTS = new Set(["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff"]);
const ZOOM_STEP = 25;
/** breathing room around the page in fit mode */
const FIT_PAD = 32;

/** Formats the viewer can edit; each gets its own tool panel. Others are view-only. */
const EDITABLE = new Set(["pdf"]);

const PDF_EXPORT_EXTS = new Set(["docx", "pptx", "xlsx", "xlsm", "xls"]);

/** What empty placeholders say on an edited slide. */
const slidePrompts = () => ({
  title: t("单击此处添加标题"),
  subtitle: t("单击此处添加副标题"),
  body: t("单击此处添加文本"),
  chart: t("单击图标添加图表"),
  table: t("单击图标添加表格"),
  picture: t("单击图标添加图片"),
  media: t("单击图标添加媒体"),
  diagram: t("单击图标添加 SmartArt 图形"),
});

interface Props {
  doc: Doc;
  /** page shown when the viewer opens (0-based); the viewer navigates independently afterwards */
  page: number;
  /** known last page index, if the pane already found out */
  maxPage: number | null;
  onClose: () => void;
}

/**
 * Full-size document viewer: renders pages itself at high resolution, with a bottom toolbar.
 * Formats that can be edited (PDF) also get a tool panel on the left; edits are made on a working
 * copy, shown as they are made, and saved as a new file.
 */
export function PreviewViewer({ doc, page: initialPage, maxPage: knownMax, onClose }: Props) {
  const editable = EDITABLE.has(doc.ext);
  const ed = usePdfEditor(doc.id, editable);
  const st = ed.st;
  // Word documents: the text editor beside the page (its session starts the first time it is opened)
  const isDocx = doc.ext === "docx" || doc.ext === "pptx";
  const textKind = doc.ext === "pptx" ? "pptx" : "docx";
  const [showing, setShowing] = useState(false);
  const [textOpen, setTextOpen] = useState(false);
  const [textSeen, setTextSeen] = useState(false);
  const dx = useDocxEditor(doc.id, isDocx && textSeen, textKind);
  const dsession = dx.st?.session;
  const drev = dx.st?.revision ?? 0;

  const [page, setPage] = useState(initialPage);
  const [maxPage, setMaxPage] = useState<number | null>(knownMax);
  // text find: the bar, query and the matches over the document's indexed pages
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findCase, setFindCase] = useState(false);
  const [findIndex, setFindIndex] = useState(0);
  const [pageTexts, setPageTexts] = useState<string[] | null>(null);
  const findInputRef = useRef<HTMLInputElement>(null);
  const findPageRef = useRef(page);
  findPageRef.current = page;
  const [img, setImg] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [err, setErr] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  const [exportNote, setExportNote] = useState<string | null>(null);
  // one message line at the bottom, the latest one from any source; it goes when its source clears it
  const [status, setStatus] = useState<{ src: string; text: string; error: boolean } | null>(null);
  const report = (src: string, text: string | null | undefined, error: boolean) =>
    setStatus((s) => (text ? { src, text, error } : s?.src === src ? null : s));
  useEffect(() => report("export", exportNote, false), [exportNote]);
  useEffect(() => report("ed-error", ed.error, true), [ed.error]);
  useEffect(() => report("ed-note", ed.note, false), [ed.note]);
  useEffect(() => report("dx-error", dx.error, true), [dx.error]);
  useEffect(() => report("dx-note", dx.note, false), [dx.note]);

  /** Saves a PDF copy of an Office document. */
  async function exportPdf() {
    setExportNote(null);
    try {
      const out = await pickPdfPath(doc.name.replace(/\.[^.]+$/, "") + ".pdf");
      if (!out) return;
      setExporting(true);
      await api.exportPdf(doc.id, out);
      setExportNote(t("已导出：{path}", { path: out }));
    } catch (e) {
      setExportNote(t("导出失败：{m}", { m: String(e) }));
    } finally {
      setExporting(false);
    }
  }
  const [draft, setDraft] = useState(String(initialPage + 1));
  // "fit" = whole page visible in the window; a number = fixed zoom in percent
  const [zoom, setZoom] = useState<"fit" | number>("fit");
  const [nat, setNat] = useState<{ w: number; h: number } | null>(null);
  /** render scale of the picture shown, and the one wanted for the current zoom (settled a moment after zooming) */
  const [imgScale, setImgScale] = useState(VIEW_SCALE);
  const [wantScale, setWantScale] = useState(VIEW_SCALE);
  const nextScale = useRef(VIEW_SCALE);
  const shownKey = useRef("");
  const imgRef = useRef<HTMLImageElement>(null);
  // drag the page with the mouse when it is larger than the window
  const [canPan, setCanPan] = useState(false);
  const [panning, setPanning] = useState(false);
  const panFrom = useRef<{ x: number; y: number; left: number; top: number } | null>(null);
  const [box, setBox] = useState<{ w: number; h: number } | null>(null);
  const [organizing, setOrganizing] = useState(false);
  /** PowerPoint: the slides as thumbnails, to select, copy, delete, hide and reorder */
  const [slides, setSlides] = useState(false);
  /** the "Edit with AI" chat beside the page */
  const [aiOpen, setAiOpen] = useState(true);
  /** pick and change the text and pictures on the shown page */
  const [editing, setEditing] = useState(false);
  /** a text box or picture is being placed on the page by click or drag */
  const [placing, setPlacing] = useState<"text" | "image" | null>(null);
  /** after adding text or a picture: what was added can be moved and retyped, nothing else is outlined */
  const [adding2, setAdding2] = useState(false);
  const [sel, setSel] = useState<number[]>([]);
  const [adding, setAdding] = useState<AddKind | null>(null);
  const [forensicOpen, setForensicOpen] = useState(false);
  const [encryptOpen, setEncryptOpen] = useState(false);
  const bodyRef = useRef<HTMLDivElement>(null);
  /** the format bar of the text being typed is drawn here, above the page */
  const [barHost, setBarHost] = useState<HTMLDivElement | null>(null);

  // an editable document is shown through its editing session, so edits appear at once
  const waiting = editable && !st && !ed.error;
  const last = st ? st.pages - 1 : dx.st ? dx.st.pages - 1 : (maxPage ?? (doc.pages != null ? doc.pages - 1 : null));
  const canPrev = page > 0;
  const canNext = last == null || page < last;

  // size of the viewing area, for fit mode
  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    const measure = () => setBox({ w: el.clientWidth, h: el.clientHeight });
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // page size at 100% (rendered pixels / render scale)
  const base = nat ? { w: nat.w / imgScale, h: nat.h / imgScale } : null;
  const fitPct =
    base && box
      ? Math.max(MIN_ZOOM, Math.min(((box.w - FIT_PAD) / base.w) * 100, ((box.h - FIT_PAD) / base.h) * 100, MAX_ZOOM))
      : 100;
  const pct = zoom === "fit" ? fitPct : zoom;

  // after the page changed size, scroll so the anchored point is where it was
  useLayoutEffect(() => {
    const a = anchor.current;
    const el = bodyRef.current;
    const pg = el?.querySelector(".pv-wrap");
    anchor.current = null;
    if (!a || !el || !pg) return;
    const r = el.getBoundingClientRect();
    const w = pg.getBoundingClientRect();
    el.scrollLeft += w.left + a.fx * w.width - (r.left + a.vx);
    el.scrollTop += w.top + a.fy * w.height - (r.top + a.vy);
  }, [pct]);

  // sharp text at any zoom: render at the screen's resolution for the zoom, in half steps, once zooming settles
  useEffect(() => {
    if (PICTURE_EXTS.has(doc.ext)) return;
    // a big page (a wide table, a poster) cannot be drawn at the full scale: keep the picture within what the renderer takes
    const cap = base ? Math.max(0.5, Math.min(MAX_RENDER, 12000 / Math.max(base.w, base.h), Math.sqrt(36e6 / (base.w * base.h)))) : MAX_RENDER;
    const want = Math.min(Math.floor(cap * 2) / 2, Math.max(VIEW_SCALE, Math.ceil((pct / 100) * (window.devicePixelRatio || 1) * 2) / 2));
    const t = setTimeout(() => setWantScale(Math.max(0.5, want)), 250);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pct, nat]);

  // whether the page is larger than the window (then the mouse can drag it)
  useEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    const check = () => setCanPan(el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(el);
    const wrap = el.querySelector(".pv-wrap");
    if (wrap) ro.observe(wrap);
    return () => ro.disconnect();
  }, [pct, nat, img]);

  useEffect(() => {
    if (!panning) return;
    const move = (e: MouseEvent) => {
      const el = bodyRef.current;
      const f = panFrom.current;
      if (!el || !f) return;
      el.scrollLeft = f.left - (e.clientX - f.x);
      el.scrollTop = f.top - (e.clientY - f.y);
    };
    const up = () => {
      panFrom.current = null;
      setPanning(false);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  }, [panning]);

  /** the point of the page that stays put while zooming: where it is on the page (as fractions) and in the view */
  const anchor = useRef<{ fx: number; fy: number; vx: number; vy: number } | null>(null);
  function zoomTo(p: number, at?: { x: number; y: number }) {
    const el = bodyRef.current;
    const pg = el?.querySelector(".pv-wrap");
    if (el && pg) {
      const r = el.getBoundingClientRect();
      const w = pg.getBoundingClientRect();
      const vx = at ? at.x - r.left : el.clientWidth / 2;
      const vy = at ? at.y - r.top : el.clientHeight / 2;
      if (w.width > 0 && w.height > 0) anchor.current = { fx: (r.left + vx - w.left) / w.width, fy: (r.top + vy - w.top) / w.height, vx, vy };
    }
    setZoom(Math.round(Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, p))));
  }

  const go = useCallback(
    (p: number, lastPage: number | null = last) => {
      let n = Math.max(0, Math.floor(p));
      if (lastPage != null) n = Math.min(n, lastPage);
      setPage(n);
      setDraft(String(n + 1));
    },
    [last],
  );

  // ---- text find ----
  // the document's indexed text, one entry per page; loaded when the find bar is first opened
  useEffect(() => {
    if (!findOpen || pageTexts !== null) return;
    let live = true;
    api
      .getContentPages(doc.id)
      .then((p) => live && setPageTexts(p))
      .catch(() => live && setPageTexts([]));
    return () => {
      live = false;
    };
  }, [findOpen, pageTexts, doc.id]);

  const findMatches = useMemo(() => {
    const q = findQuery;
    if (!q || !pageTexts) return [] as { page: number; start: number }[];
    const needle = findCase ? q : q.toLowerCase();
    const out: { page: number; start: number }[] = [];
    for (let pi = 0; pi < pageTexts.length && out.length < 5000; pi++) {
      const hay = findCase ? pageTexts[pi] : pageTexts[pi].toLowerCase();
      let from = 0;
      while (out.length < 5000) {
        const i = hay.indexOf(needle, from);
        if (i < 0) break;
        out.push({ page: pi, start: i });
        from = i + Math.max(1, needle.length);
      }
    }
    return out;
  }, [findQuery, findCase, pageTexts]);

  function openFind() {
    setFindOpen(true);
    requestAnimationFrame(() => {
      findInputRef.current?.focus();
      findInputRef.current?.select();
    });
  }
  function closeFind() {
    setFindOpen(false);
  }
  function stepFind(delta: number) {
    if (!findMatches.length) return;
    const next = (findIndex + delta + findMatches.length) % findMatches.length;
    setFindIndex(next);
    const m = findMatches[next];
    if (m.page !== findPageRef.current) go(m.page);
  }
  // a new query starts at the first match on the current page (or the first match overall)
  useEffect(() => {
    if (!findOpen) return;
    if (!findMatches.length) {
      setFindIndex(0);
      return;
    }
    const cur = findPageRef.current;
    const at = findMatches.findIndex((m) => m.page >= cur);
    const i = at >= 0 ? at : 0;
    setFindIndex(i);
    if (findMatches[i].page !== cur) go(findMatches[i].page);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [findMatches, findOpen]);
  const activeOnPage = findIndex >= 0 && findMatches[findIndex]?.page === page ? findMatches.slice(0, findIndex).filter((m) => m.page === page).length : -1;

  // keep the shown page inside the document when pages are deleted or an edit is undone
  const pages = st?.pages ?? dx.st?.pages;
  useEffect(() => {
    if (pages != null && page >= pages) go(pages - 1, pages - 1);
  }, [pages, page, go]);

  // a keyboard move can take the caret to another page: show it
  const caretPage = dx.st?.caret?.page;
  const caretKey = dx.st ? `${dx.st.revision}|${caretPage}|${dx.st.caret?.y}` : "";
  const pageRef = useRef(page);
  pageRef.current = page;
  useEffect(() => {
    if (textOpen && caretPage != null && caretPage !== pageRef.current) go(caretPage);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [caretKey]);

  // render the current page (from the editing session when there is one)
  const session = st?.session;
  const revision = st?.revision;
  useEffect(() => {
    if (waiting) return;
    if (editable && session == null) {
      setBusy(false);
      setErr(ed.error);
      return;
    }
    let live = true;
    let url: string | null = null;
    // only the resolution changed (zoom): swap in the sharper picture quietly, no loading look
    const key = `${doc.id}|${page}|${session}|${revision}|${drev}`;
    const quiet = shownKey.current === key;
    if (!quiet) {
      setBusy(true);
      setErr(null);
    }
    (session != null ? pdfEdit.render(session, page, wantScale) : dsession != null ? (textKind === "pptx" ? pptxEdit.render(dsession, page, wantScale, slidePrompts()) : docxEdit.render(dsession, page, wantScale)) : api.renderPreview(doc.id, page, wantScale))
      .then((buf) => {
        url = pngToUrl(buf);
        if (live) {
          nextScale.current = wantScale;
          shownKey.current = key;
          setImg(url);
        }
        else if (url) URL.revokeObjectURL(url);
      })
      .catch((e) => {
        if (!live) return;
        // a sharper picture that could not be made: the one on screen stays
        if (quiet) return;
        if (page > 0 && session == null) {
          // ran past the last page (page count unknown, e.g. spreadsheets)
          setMaxPage(page - 1);
          setPage(page - 1);
          setDraft(String(page));
        } else {
          setImg(null);
          setErr(String(e));
        }
      })
      .finally(() => live && !quiet && setBusy(false));
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [doc.id, page, session, revision, dsession, drev, waiting, wantScale]);

  // ---- editing: what the tools act on is the shown page, or the selection in the page grid ----
  const targets = organizing ? sel : [page];
  const hasTarget = targets.length > 0;
  const scope = organizing ? t("所选 {n} 页", { n: sel.length }) : t("当前页");
  const lastSel = sel.length ? sel[sel.length - 1] : null;
  /** where inserted pages go: after the selected pages in the grid, else after the shown page */
  const insertAt = organizing ? (lastSel != null ? lastSel + 1 : (st?.pages ?? 0)) : page + 1;

  /** show the pages `from..from+count` after an edit that added them */
  function reveal(from: number, count: number, lastPage: number) {
    if (organizing) setSel(range(from, count));
    else go(from, lastPage);
  }

  // ---- PowerPoint slide operations: what they act on is the selection in the slide grid ----
  const slideCount = dx.st?.pages ?? 0;
  const slideWork = dx.busy || !dx.st;
  const slideCopy = async () => {
    if (!sel.length) return;
    const first = sel[sel.length - 1] + 1;
    if (await dx.slideDuplicate(sel)) setSel(range(first, sel.length));
  };
  const slideRemove = async () => {
    if (!sel.length) return;
    if (sel.length >= slideCount) return dx.setError(t("至少要保留一页"));
    if (await dx.slideDelete(sel)) setSel([]);
  };
  const slideMoveTo = async (pagesToMove: number[], to: number) => {
    const next = await dx.slideMove(pagesToMove, to);
    if (next) setSel(range(Math.min(to, next.pages - pagesToMove.length), pagesToMove.length));
  };
  const slideMoveBy = (where: "first" | "earlier" | "later" | "last") => {
    if (!sel.length) return;
    const n = sel.length;
    const to = { first: 0, earlier: sel[0] - 1, later: sel[n - 1] - n + 2, last: slideCount }[where];
    const start = Math.max(0, Math.min(to, slideCount - n));
    if (sel.every((p, k) => p === start + k)) return; // already there
    slideMoveTo(sel, start);
  };
  const slideToggleHide = () => sel.length && dx.slideHide(sel);

  const rotate = (deg: number) => ed.rotate(targets, deg);
  const remove = async () => {
    if (!st) return;
    if (targets.length >= st.pages) return ed.setError(t("至少要保留一页"));
    const next = await ed.remove(targets);
    if (next) setSel([]);
  };
  const insertBlank = async () => {
    const next = await ed.insertBlank(insertAt);
    if (next) reveal(insertAt, 1, next.pages - 1);
  };
  const insertPdf = async () => {
    const before = st?.pages ?? 0;
    const next = await ed.insertPdf(insertAt);
    if (next) reveal(insertAt, next.pages - before, next.pages - 1);
  };
  const move = async (pagesToMove: number[], to: number) => {
    const next = await ed.move(pagesToMove, to);
    if (next) setSel(range(to, pagesToMove.length));
  };
  const moveBy = (where: "first" | "earlier" | "later" | "last") => {
    if (!st || !sel.length) return;
    const n = sel.length;
    const to = { first: 0, earlier: sel[0] - 1, later: sel[n - 1] - n + 2, last: st.pages }[where];
    const start = Math.max(0, Math.min(to, st.pages - n));
    if (sel.every((p, k) => p === start + k)) return; // already there
    move(sel, start);
  };
  const addContent = async (pagesTo: number[], spec: AddSpec) => {
    const next = await ed.addContent(pagesTo, spec);
    if (next) setAdding(null);
    return next != null;
  };

  const requestClose = useCallback(async () => {
    if ((ed.dirty || dx.dirty) && !(await confirmAction(t("有未保存的修改，关闭后将丢失。确定关闭吗？")))) return;
    onClose();
  }, [ed.dirty, dx.dirty, onClose]);

  // keyboard: Esc closes, ←/→ (and PageUp/PageDown) turn pages, +/- zoom, Ctrl+Z / Ctrl+Y undo and redo
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (adding || showing) return; // the dialog or the slide show owns the keyboard
      const mod = e.ctrlKey || e.metaKey;
      const k = e.key.toLowerCase();
      if (mod && k === "f") {
        e.preventDefault();
        openFind();
        return;
      }
      if (e.key === "F5" && doc.ext === "pptx") {
        e.preventDefault();
        return setShowing(true);
      }
      if (e.key === "Escape") {
        if (findOpen) {
          e.preventDefault();
          closeFind();
          return;
        }
        return placing ? setPlacing(null) : void requestClose();
      }
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (editable && mod && k === "z" && !e.shiftKey) {
        e.preventDefault();
        if (st?.canUndo) ed.undo();
      } else if (editable && mod && (k === "y" || (e.shiftKey && k === "z"))) {
        e.preventDefault();
        if (st?.canRedo) ed.redo();
      } else if (slides && doc.ext === "pptx") {
        if (mod && k === "z" && !e.shiftKey) { e.preventDefault(); if (dx.st?.canUndo) dx.undo(); }
        else if (mod && (k === "y" || (e.shiftKey && k === "z"))) { e.preventDefault(); if (dx.st?.canRedo) dx.redo(); }
        else if (e.altKey && e.key === "ArrowLeft") { e.preventDefault(); slideMoveBy("earlier"); }
        else if (e.altKey && e.key === "ArrowRight") { e.preventDefault(); slideMoveBy("later"); }
        else if (mod && k === "a" && dx.st) { e.preventDefault(); setSel(range(0, dx.st.pages)); }
        else if (e.key === "Delete" && sel.length && !dx.busy) slideRemove();
      } else if (organizing) {
        if (e.altKey && e.key === "ArrowLeft") { e.preventDefault(); moveBy("earlier"); }
        else if (e.altKey && e.key === "ArrowRight") { e.preventDefault(); moveBy("later"); }
        else if (mod && k === "a" && st) { e.preventDefault(); setSel(range(0, st.pages)); }
        else if (e.key === "Delete" && sel.length) remove();
      } else if ((e.key === "ArrowLeft" || e.key === "PageUp") && canPrev && !busy) go(page - 1);
      else if ((e.key === "ArrowRight" || e.key === "PageDown") && canNext && !busy) go(page + 1);
      else if (e.key === "+" || e.key === "=") zoomTo(pct + ZOOM_STEP);
      else if (e.key === "-") zoomTo(pct - ZOOM_STEP);
      else if (e.key === "0") setZoom("fit");
      else if (editable && !editing && e.key === "Delete") remove();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const imgStyle = base ? { width: (base.w * pct) / 100, height: (base.h * pct) / 100 } : undefined;
  const working = busy || ed.busy;

  return (
    <div className="viewer-backdrop" onMouseDown={(e) => e.target === e.currentTarget && requestClose()}>
      {showing && (
        <SlideShow
          docId={doc.id}
          edit={dsession ?? null}
          start={page}
          onExit={(p) => {
            setShowing(false);
            go(p);
          }}
        />
      )}
      <div className={"viewer" + (editable ? " editable" : "")} role="dialog" aria-modal="true" aria-label={displayName(doc)}>
        <div className="viewer-bar">
          <span className="viewer-title" title={doc.name}>{displayName(doc)}{ed.dirty || dx.dirty ? " ●" : ""}</span>
          <button className={"wide" + (findOpen ? " on" : "")} aria-pressed={findOpen} onClick={() => (findOpen ? closeFind() : openFind())} title={t("查找 (Ctrl+F)")}>
            ⌕ {t("查找")}
          </button>
          {editable && (
            <button className={"wide" + (aiOpen ? " on" : "")} aria-pressed={aiOpen} onClick={() => setAiOpen((v) => !v)} title={t("和 AI 对话：问文档内容，或用说的方式修改文档")}>
              ✦ {t("AI 对话")}
            </button>
          )}
          {editable && (
            <button
              className="wide primary"
              disabled={!st || ed.busy || !ed.dirty}
              onClick={ed.saveAs}
              title={t("另存为新文件，原文件不会被修改")}
            >
              {t("保存为新文件…")}
            </button>
          )}
          {doc.ext === "pptx" && (
            <button className="wide" onClick={() => setShowing(true)} title={t("从当前幻灯片开始放映 (F5)")}>
              ▶ {t("放映")}
            </button>
          )}
          {doc.ext === "pptx" && (
            <button
              className={"wide" + (slides ? " on" : "")}
              aria-pressed={slides}
              onClick={() => {
                setTextSeen(true);
                setSlides((v) => !v);
                setSel(slides ? [] : [page]);
              }}
              title={t("用缩略图选择幻灯片：复制、删除、隐藏、拖动调整顺序")}
            >
              ▦ {t("幻灯片")}
            </button>
          )}
          {isDocx && (
            <button className={"wide" + (textOpen ? " on" : "")} aria-pressed={textOpen} onClick={() => { setTextSeen(true); setTextOpen((v) => !v); }} title={textKind === "pptx" ? t("点击幻灯片上的文字直接修改") : t("像在文字处理软件里一样直接修改文档")}>
              ✎ {t("编辑")}
            </button>
          )}
          {isDocx && (
            <button className="primary" disabled={!dx.st || !dx.dirty || dx.busy} onClick={dx.saveAs} title={t("另存为新文件，原文件不会被修改")}>
              {t("保存为新文件…")}
            </button>
          )}
          {PDF_EXPORT_EXTS.has(doc.ext) && (
            <button className="wide" disabled={exporting} onClick={exportPdf} title={t("另存为 PDF 文件")}>{exporting ? t("导出中…") : t("导出 PDF")}</button>
          )}
          <button className="viewer-close" title={t("关闭 (Esc)")} onClick={requestClose}>×</button>
        </div>
        {findOpen && (
          <FindBar
            inputRef={findInputRef}
            query={findQuery}
            onQueryChange={setFindQuery}
            caseSensitive={findCase}
            onCaseSensitive={setFindCase}
            count={findMatches.length}
            index={findIndex}
            loading={pageTexts === null}
            onPrev={() => stepFind(-1)}
            onNext={() => stepFind(1)}
            onClose={closeFind}
          />
        )}
        {isDocx && textOpen && <DocxToolbar dx={dx} tables />}

        <div className="viewer-main">
          {editable && (
            <PdfTools
              disabled={!st || ed.busy}
              hasTarget={hasTarget}
              organizing={organizing}
              editing={editing}
              onToggleEdit={() => {
                setEditing((v) => !v);
                setPlacing(null);
                setAdding2(false);
                setOrganizing(false);
              }}
              scope={scope}
              onRotate={rotate}
              onRemove={remove}
              onInsertBlank={insertBlank}
              onInsertPdf={insertPdf}
              onExtract={() => ed.extract(targets)}
              onToggleOrganize={() => {
                setOrganizing((o) => !o);
                setEditing(false);
                setAdding2(false);
                setSel(organizing ? [] : [page]);
              }}
              onMove={moveBy}
              onProtect={() => {
                ed.setError(null);
                setEncryptOpen(true);
              }}
              onForensic={() => {
                ed.setError(null);
                setForensicOpen(true);
              }}
              onAdd={(k) => {
                ed.setError(null);
                if (k === "text" || k === "image") {
                  // placed by clicking or dragging on the page, as in a page editor
                  setOrganizing(false);
                  setEditing(false);
                  setAdding2(true); // keeps the page layer (and the text field) alive once the box is placed
                  setPlacing(placing === k ? null : k);
                  return;
                }
                setAdding(k);
              }}
            />
          )}

          <div className="viewer-content">
            {organizing && st && (
              <PageGrid
                st={st}
                sel={sel}
                setSel={setSel}
                busy={ed.busy}
                onMove={move}
                onOpen={(i) => {
                  setOrganizing(false);
                  go(i);
                }}
              />
            )}

            {slides && doc.ext === "pptx" && (
              dx.st ? (
                <PageGrid
                  st={{ session: dx.st.session, revision: dx.st.revision, pages: dx.st.pages, hidden: dx.st.hidden }}
                  render={pptxEdit.render}
                  sel={sel}
                  setSel={setSel}
                  busy={dx.busy}
                  onMove={slideMoveTo}
                  onOpen={(i) => {
                    setSlides(false);
                    go(i);
                  }}
                />
              ) : (
                <div className="pv-loading static" role="status">
                  <span className="spinner" />
                  <span>{t("正在打开…")}</span>
                </div>
              )
            )}

            <div className="viewer-formatbar" ref={setBarHost} />

            <div className="viewer-stage" hidden={organizing || slides}>
              <button className="viewer-nav prev" title={t("上一页 (←)")} aria-label={t("上一页")} disabled={!canPrev || working} onClick={() => go(page - 1)}>‹</button>
              <button className="viewer-nav next" title={t("下一页 (→)")} aria-label={t("下一页")} disabled={!canNext || working} onClick={() => go(page + 1)}>›</button>
              <div
                className={"viewer-body" + (canPan ? " pannable" : "") + (panning ? " panning" : "")}
                ref={bodyRef}
                onMouseDown={(e) => {
                  const el = bodyRef.current;
                  if (e.button !== 0 || !el || !(el.scrollWidth > el.clientWidth || el.scrollHeight > el.clientHeight)) return;
                  // text, pictures, the editing layer and controls keep their own mouse handling
                  if ((e.target as HTMLElement).closest(".sl-line, .sl-img, .pi-layer, .dxl, .tb, button, input, select, textarea")) return;
                  panFrom.current = { x: e.clientX, y: e.clientY, left: el.scrollLeft, top: el.scrollTop };
                  setPanning(true);
                  e.preventDefault();
                }}
                onWheel={(e) => {
                  if (!e.ctrlKey) return;
                  e.preventDefault();
                  zoomTo(pct + (e.deltaY < 0 ? ZOOM_STEP : -ZOOM_STEP), { x: e.clientX, y: e.clientY });
                }}
              >
                {img && (
                  <div className="pv-wrap">
                    <img
                      ref={imgRef}
                      src={img}
                      alt={t("预览")}
                      className={working ? "loading" : ""}
                      style={imgStyle}
                      draggable={false}
                      onLoad={(e) => {
                        setImgScale(nextScale.current);
                        setNat({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight });
                      }}
                    />
                    {(editing || placing || adding2) && st && !working && !organizing && (
                      <PageItemsLayer ed={ed} session={st.session} revision={st.revision} page={page} scale={pct / 100} placing={placing} onPlaced={() => setPlacing(null)} barHost={barHost} all={editing} />
                    )}
                    {isDocx && textOpen && dx.st && base && !working && <DocxEditLayer dx={dx} page={page} scale={pct / 100} />}
                    {SELECTABLE.has(doc.ext) && !(isDocx && textOpen) && base && <SelectLayer docId={doc.id} page={page} scale={pct / 100} imgRef={imgRef} />}
                    {findOpen && findQuery && base && (
                      <FindHighlights
                        doc={doc}
                        page={page}
                        scale={pct / 100}
                        query={findQuery}
                        caseSensitive={findCase}
                        activeOrdinal={activeOnPage}
                        pdfSession={editable ? (st?.session ?? null) : null}
                        pdfRevision={st?.revision ?? 0}
                      />
                    )}
                    {working && (
                      <div className="pv-loading" role="status">
                        <span className="spinner" />
                        <span>{t("渲染中…")}</span>
                      </div>
                    )}
                  </div>
                )}
                {!img && (working || waiting) && (
                  <div className="pv-loading static" role="status">
                    <span className="spinner" />
                    <span>{waiting ? t("正在打开…") : t("渲染中…")}</span>
                  </div>
                )}
                {!img && !working && !waiting && <div className="muted">{err ? t("此类型暂无预览") : t("无预览")}</div>}
              </div>
            </div>
          </div>
          {editable && aiOpen && <AiChatPanel ed={ed} docId={doc.id} page={page} onGoto={(p) => go(p)} onClose={() => setAiOpen(false)} />}
        </div>

        <div className="viewer-controls">
          {editable && (
            <div className="viewer-group">
              <button className="wide" disabled={!st?.canUndo || ed.busy} onClick={ed.undo} title={t("撤销 (Ctrl+Z)")}>{t("撤销")}</button>
              <button className="wide" disabled={!st?.canRedo || ed.busy} onClick={ed.redo} title={t("重做 (Ctrl+Y)")}>{t("重做")}</button>
            </div>
          )}

          {slides && doc.ext === "pptx" ? (
            <>
              <div className="viewer-group">
                <button className="wide" disabled={slideWork || !sel.length} onClick={slideCopy} title={t("复制所选幻灯片")}>{t("复制")}</button>
                <button className="wide" disabled={slideWork || !sel.length} onClick={slideRemove} title={t("删除所选幻灯片 (Delete)")}>{t("删除")}</button>
                <button className="wide" disabled={slideWork || !sel.length} onClick={slideToggleHide} title={t("放映时跳过所选幻灯片；都已隐藏时则取消隐藏")}>{sel.length && sel.every((i) => dx.st?.hidden?.includes(i)) ? t("取消隐藏") : t("隐藏")}</button>
              </div>
              <div className="viewer-group" role="group" aria-label={t("移动所选页面")}>
                <button disabled={slideWork || !sel.length} onClick={() => slideMoveBy("first")} title={t("移到最前")}>⇤</button>
                <button disabled={slideWork || !sel.length} onClick={() => slideMoveBy("earlier")} title={t("前移一位 (Alt+←)")}>←</button>
                <button disabled={slideWork || !sel.length} onClick={() => slideMoveBy("later")} title={t("后移一位 (Alt+→)")}>→</button>
                <button disabled={slideWork || !sel.length} onClick={() => slideMoveBy("last")} title={t("移到最后")}>⇥</button>
              </div>
              <div className="viewer-group">
                <button className="wide" disabled={!dx.st?.canUndo || dx.busy} onClick={dx.undo} title={t("撤销 (Ctrl+Z)")}>{t("撤销")}</button>
                <button className="wide" disabled={!dx.st?.canRedo || dx.busy} onClick={dx.redo} title={t("重做 (Ctrl+Y)")}>{t("重做")}</button>
              </div>
              <span className="viewer-page">{dx.st ? `${t("共 {n} 页", { n: dx.st.pages })} · ${sel.length ? t("已选 {n} 页", { n: sel.length }) : t("点击选择，Shift 连选，Ctrl 多选，拖动调整顺序")}` : ""}</span>
            </>
          ) : organizing ? (
            <span className="viewer-page">{st ? `${t("共 {n} 页", { n: st.pages })} · ${sel.length ? t("已选 {n} 页", { n: sel.length }) : t("点击选择，Shift 连选，Ctrl 多选，拖动调整顺序")}` : ""}</span>
          ) : (
            <>
              <div className="viewer-group">
                <button title={t("上一页")} disabled={!canPrev || working} onClick={() => go(page - 1)}>‹</button>
                <span className="viewer-page">
                  {t("第")}
                  <input
                    value={draft}
                    inputMode="numeric"
                    aria-label={t("页码")}
                    onChange={(e) => setDraft(e.target.value.replace(/\D/g, ""))}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        const n = parseInt(draft, 10);
                        n >= 1 ? go(n - 1) : setDraft(String(page + 1));
                      }
                    }}
                    onBlur={() => setDraft(String(page + 1))}
                  />
                  {t("页")}{last != null ? ` / ${last + 1}` : ""}
                </span>
                <button title={t("下一页")} disabled={!canNext || working} onClick={() => go(page + 1)}>›</button>
              </div>

              <div className="viewer-group">
                <button title={t("缩小 (-)")} disabled={pct <= MIN_ZOOM} onClick={() => zoomTo(pct - ZOOM_STEP)}>−</button>
                <span className="viewer-zoom">{Math.round(pct)}%</span>
                <button title={t("放大 (+)")} disabled={pct >= MAX_ZOOM} onClick={() => zoomTo(pct + ZOOM_STEP)}>+</button>
                <button className="wide" title={t("适应窗口 (0)")} disabled={zoom === "fit"} onClick={() => setZoom("fit")}>{t("适应窗口")}</button>
              </div>
            </>
          )}
        </div>

        {status && (
          <div className="pe-status" role="status">
            <span className={status.error ? "pe-error" : undefined}>{status.text}</span>
          </div>
        )}

        {encryptOpen && st && (
          <EncryptDialog
            busy={ed.busy}
            error={ed.error}
            onCancel={() => setEncryptOpen(false)}
            onApply={async (open, owner, print, copy, edit) => {
              if (!(await ed.protect(open, owner, print, copy, edit))) return false;
              setEncryptOpen(false);
              ed.setNote(t("已设置密码保护。请另存为新文件，原文件不会改动。"));
              return true;
            }}
          />
        )}

        {forensicOpen && st && (
          <ForensicDialog
            busy={ed.busy}
            error={ed.error}
            onCancel={() => setForensicOpen(false)}
            onBatch={ed.forensicBatch}
            onApply={async (recipient, note, strength) => {
              const id = await ed.forensic(recipient, note, strength);
              if (id == null) return false;
              setForensicOpen(false);
              ed.setNote(t("已为 {who} 加上隐形水印（编号 {id}）。请另存为新文件后发给对方。", { who: recipient, id: String(id) }));
              return true;
            }}
          />
        )}

        {adding && st && (
          <AddContentDialog
            kind={adding}
            selected={targets}
            pageCount={st.pages}
            busy={ed.busy}
            error={ed.error}
            onApply={addContent}
            onCancel={() => setAdding(null)}
          />
        )}
      </div>
    </div>
  );
}
