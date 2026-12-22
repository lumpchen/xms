import { useEffect, useLayoutEffect, useRef, useState, type ComponentPropsWithoutRef, type RefObject } from "react";
import Markdown from "react-markdown";
import rehypeRaw from "rehype-raw";
import rehypeSanitize from "rehype-sanitize";
import remarkGfm from "remark-gfm";
import { api, confirmAction, pickPdfPath, pngToUrl } from "../api";
import { t } from "../i18n";
import { displayName, fmtDate, fmtMetaDate, fmtSize, STATUS_LABEL } from "../format";
import type { Doc, GridMatch, Tag } from "../types";
import { PreviewViewer } from "./PreviewViewer";
import { SheetGrid, type SheetFocus } from "./SheetGrid";
import { FindBar } from "./FindBar";
import { UnlockForm } from "./UnlockForm";
import { loadThumb } from "./Thumb";
import { applyDomHighlights, clearDomHighlights, collectTextRanges, scrollRangeIntoView } from "../domFind";

/**
 * Markdown table that is shrunk (CSS zoom) to fit the pane instead of being cut off or scrolled,
 * down to 25%; only beyond that does it scroll sideways.
 */
function FitTable(props: ComponentPropsWithoutRef<"table">) {
  const wrap = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const w = wrap.current;
    const t = w?.firstElementChild as HTMLElement | null;
    if (!w || !t) return;
    const fit = () => {
      t.style.zoom = "1";
      const need = t.scrollWidth;
      const have = w.clientWidth;
      t.style.zoom = need > have && have > 0 ? String(Math.max(have / need, 0.25)) : "1";
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(w);
    return () => ro.disconnect();
  }, []);
  return (
    <div className="md-table" ref={wrap}>
      <table {...props} />
    </div>
  );
}

/**
 * Rendered Markdown. Embedded HTML is parsed, then reduced to GitHub's allow-list (no script/style/iframe/on*
 * handlers). Links and images stay inert: nothing may navigate the app window or load remote content.
 */
function MdView({ text, className, onOpen, hostRef }: { text: string; className?: string; onOpen?: () => void; hostRef?: RefObject<HTMLDivElement | null> }) {
  return (
    <div
      ref={hostRef}
      className={"md-preview" + (className ? " " + className : "")}
      // a click opens the large view, but not the end of a text selection
      onClick={onOpen ? () => window.getSelection()?.isCollapsed !== false && onOpen() : undefined}
      title={onOpen ? t("点击放大查看") : undefined}
      style={onOpen ? { cursor: "zoom-in" } : undefined}
    >
      <Markdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[rehypeRaw, rehypeSanitize]}
        components={{
          table: FitTable,
          a: ({ children }) => <span className="md-link">{children}</span>,
          img: ({ alt }) => <span className="muted">{alt ? t("[图片：{alt}]", { alt }) : t("[图片]")}</span>,
        }}
      >
        {text}
      </Markdown>
    </div>
  );
}

/** Plain-text formats: shown as text rather than rendered to an image. */
const TEXT_EXTS = new Set(["txt", "md", "csv", "log", "json"]);
/** Workbooks: shown as a spreadsheet grid with sheet tabs, not as page images. */
/** Documents that can be saved as PDF. */
const GRID_EXTS = new Set(["xlsx", "xlsm"]);

interface Props {
  id: number | null;
  /** page to show first (the page of a search hit) */
  startPage?: number;
  allTags: Tag[];
  /** called after anything that changes tags, so lists can refresh */
  onChanged: () => void;
  /** the file was moved to the trash */
  onDeleted: () => void;
  /** a copy of the document was saved next to it: look for new files */
}

export function DetailPane({ id, startPage = 0, allTags, onChanged, onDeleted }: Props) {
  const [doc, setDoc] = useState<Doc | null>(null);
  const [page, setPage] = useState(0);
  const [maxPage, setMaxPage] = useState<number | null>(null);
  const [img, setImg] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [previewErr, setPreviewErr] = useState<string | null>(null);
  const [newTag, setNewTag] = useState("");
  const [text, setText] = useState<string | null>(null);
  const [showText, setShowText] = useState(false);
  const [thumb, setThumb] = useState<string | null>(null);
  const [zoom, setZoom] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [exporting, setExporting] = useState(false);
  // find inside the text / Markdown / workbook popup
  const [findOpen, setFindOpen] = useState(false);
  const [findQuery, setFindQuery] = useState("");
  const [findCase, setFindCase] = useState(false);
  const [findIndex, setFindIndex] = useState(0);
  const [findCount, setFindCount] = useState(0);
  const [gridMatches, setGridMatches] = useState<GridMatch[]>([]);
  const [gridFindLoading, setGridFindLoading] = useState(false);
  const [gridFocus, setGridFocus] = useState<SheetFocus | null>(null);
  const gridFocusSeq = useRef(0);
  const domRanges = useRef<Range[]>([]);
  const mdHostRef = useRef<HTMLDivElement>(null);
  const preHostRef = useRef<HTMLPreElement>(null);

  // while the full render is pending, show the (cached) list thumbnail blurred in its place
  useEffect(() => {
    setThumb(null);
    if (id == null) return;
    let live = true;
    loadThumb(id)
      .then((u) => live && setThumb(u))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [id]);

  // load the document whenever the selection changes
  useEffect(() => {
    setDoc(null);
    setImg(null);
    setZoom(false);
    setPage(startPage);
    setMaxPage(null);
    setShowText(false);
    setText(null);
    setNote(null);
    if (id == null) return;
    let live = true;
    api.getDocument(id).then((d) => live && setDoc(d));
    return () => {
      live = false;
    };
  }, [id]);

  // the same document stays selected while the search changes: follow its new matching page
  useEffect(() => {
    setPage(startPage);
  }, [startPage]);

  // render the current page
  useEffect(() => {
    if (id == null || !doc) return;
    if (TEXT_EXTS.has(doc.ext)) {
      setImg(null);
      setBusy(false);
      return;
    }
    let live = true;
    let url: string | null = null;
    setBusy(true);
    setPreviewErr(null);
    api
      .renderPreview(id, GRID_EXTS.has(doc.ext) ? 0 : page, 1.6)
      .then((buf) => {
        url = pngToUrl(buf);
        if (live) setImg(url);
        else if (url) URL.revokeObjectURL(url);
      })
      .catch((e) => {
        if (!live) return;
        if (page > 0) {
          // ran past the last page (page count unknown, e.g. spreadsheets)
          setMaxPage(page - 1);
          setPage(page - 1);
        } else {
          setImg(null);
          setPreviewErr(String(e));
        }
      })
      .finally(() => live && setBusy(false));
    return () => {
      live = false;
      if (url) URL.revokeObjectURL(url);
    };
  }, [id, doc, page]);

  const isText = doc != null && TEXT_EXTS.has(doc.ext);
  const isGrid = doc != null && GRID_EXTS.has(doc.ext);
  /** Saves a workbook as a PDF: every sheet as a table. */
  async function exportPdf() {
    if (!doc) return;
    setNote(null);
    try {
      const out = await pickPdfPath(doc.name.replace(/\.[^.]+$/, "") + ".pdf");
      if (!out) return;
      setExporting(true);
      await api.exportPdf(doc.id, out);
      setNote(t("已导出：{path}", { path: out }));
    } catch (e) {
      setNote(t("导出失败：{m}", { m: String(e) }));
    } finally {
      setExporting(false);
    }
  }
  const isMd = doc != null && doc.ext === "md";
  useEffect(() => {
    if (!(showText || isText) || id == null || text !== null) return;
    api.getContent(id).then(setText);
  }, [showText, isText, id, text]);

  // reset find when the popup closes
  useEffect(() => {
    if (zoom) return;
    setFindOpen(false);
    setFindQuery("");
    setFindIndex(0);
    setFindCount(0);
    setGridMatches([]);
    setGridFocus(null);
    domRanges.current = [];
    clearDomHighlights();
  }, [zoom]);

  function openFind() {
    setFindOpen(true);
  }
  function closeFind() {
    setFindOpen(false);
  }
  function stepFind(delta: number) {
    if (!doc) return;
    if (isGrid) {
      if (!gridMatches.length) return;
      const next = (findIndex + delta + gridMatches.length) % gridMatches.length;
      setFindIndex(next);
      const m = gridMatches[next];
      setGridFocus({ sheet: m.sheet, r: m.r, c: m.c, n: ++gridFocusSeq.current });
    } else {
      const ranges = domRanges.current;
      if (!ranges.length) return;
      const next = (findIndex + delta + ranges.length) % ranges.length;
      setFindIndex(next);
      applyDomHighlights(ranges, next);
      scrollRangeIntoView(ranges[next]);
    }
  }

  // Ctrl/Cmd+F opens find; Esc closes find first, then the popup
  useEffect(() => {
    if (!zoom || !(isGrid || isText)) return;
    const h = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        openFind();
      } else if (e.key === "Escape") {
        if (findOpen) {
          e.preventDefault();
          closeFind();
        } else {
          setZoom(false);
        }
      }
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [zoom, isGrid, isText, findOpen]);

  // plain text / Markdown: find over the rendered text nodes and paint with the CSS Custom Highlight API
  useLayoutEffect(() => {
    if (!zoom || !isText || isGrid) return;
    if (!findOpen) {
      domRanges.current = [];
      clearDomHighlights();
      setFindCount(0);
      setFindIndex(0);
      return;
    }
    const host = isMd ? mdHostRef.current : preHostRef.current;
    const ranges = host && findQuery ? collectTextRanges(host, findQuery, findCase) : [];
    domRanges.current = ranges;
    setFindCount(ranges.length);
    setFindIndex(0);
    if (ranges.length) {
      applyDomHighlights(ranges, 0);
      scrollRangeIntoView(ranges[0]);
    } else {
      clearDomHighlights();
    }
    return () => clearDomHighlights();
  }, [zoom, isText, isGrid, isMd, text, findOpen, findQuery, findCase]);

  // workbook: ask the backend for matching cells (debounced while typing)
  useEffect(() => {
    if (!zoom || !isGrid || !findOpen || !doc) return;
    if (!findQuery.trim()) {
      setGridMatches([]);
      setGridFindLoading(false);
      setFindIndex(0);
      return;
    }
    let live = true;
    setGridFindLoading(true);
    const timer = setTimeout(() => {
      api
        .gridFind(doc.id, findQuery, findCase)
        .then((m) => {
          if (!live) return;
          setGridMatches(m);
          setGridFindLoading(false);
          setFindIndex(0);
          if (m.length) setGridFocus({ sheet: m[0].sheet, r: m[0].r, c: m[0].c, n: ++gridFocusSeq.current });
        })
        .catch(() => {
          if (!live) return;
          setGridMatches([]);
          setGridFindLoading(false);
        });
    }, 150);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [zoom, isGrid, findOpen, findQuery, findCase, doc]);

  if (id == null) return <div className="detail empty">{t("选择一个文档查看详情")}</div>;
  if (!doc) return <div className="detail empty">{t("加载中…")}</div>;

  const last = maxPage ?? (doc.pages != null ? doc.pages - 1 : null);
  const canNext = last == null || page < last;

  async function trash() {
    if (!doc) return;
    setNote(null);
    if (!(await confirmAction(t("把“{name}”移到回收站吗？文件会从磁盘上移走，之后可以在回收站里恢复。", { name: doc.name })))) return;
    try {
      await api.trashDocument(doc.id);
      onDeleted();
    } catch (e) {
      setNote(t("删除失败：{m}", { m: String(e) }));
    }
  }

  async function addTag() {
    const name = newTag.trim();
    if (!name || !doc) return;
    await api.tagDocument(doc.id, name);
    setNewTag("");
    setDoc({ ...doc, tags: [...new Set([...doc.tags, name])].sort() });
    onChanged();
  }
  async function removeTag(name: string) {
    if (!doc) return;
    await api.untagDocument(doc.id, name);
    setDoc({ ...doc, tags: doc.tags.filter((t) => t !== name) });
    onChanged();
  }

  const rows: [string, string][] = [
    [t("类型"), doc.ext.toUpperCase()],
    [t("大小"), fmtSize(doc.size)],
    [t("页数"), doc.pages != null ? String(doc.pages) : "—"],
    [t("作者"), doc.author ?? "—"],
    [t("创建"), fmtMetaDate(doc.created)],
    [t("修改"), fmtMetaDate(doc.modified) !== "—" ? fmtMetaDate(doc.modified) : fmtDate(doc.mtime)],
    [t("位置"), doc.path],
  ];

  return (
    <div className="detail">
      <div className={"preview" + (isText ? " textual" : "")}>
        {isMd && text !== null && <MdView text={text} onOpen={() => setZoom(true)} />}
        {isText && !(isMd && text !== null) && (
          <pre
            className="text-preview"
            onClick={text !== null ? () => window.getSelection()?.isCollapsed !== false && setZoom(true) : undefined}
            title={text !== null ? t("点击放大查看") : undefined}
            style={text !== null ? { cursor: "zoom-in" } : undefined}
          >
            {text ?? t("加载中…")}
          </pre>
        )}
        {!isText && (img || (busy && thumb)) && (
          <div className="pv-wrap">
            <img
              src={(img ?? thumb)!}
              alt={t("预览")}
              className={busy ? "loading" : "ready"}
              onClick={() => !busy && img && setZoom(true)}
              title={!busy && img ? t("点击放大查看") : undefined}
            />
            {busy && (
              <div className="pv-loading" role="status" aria-label={t("渲染中")}>
                <span className="spinner" />
                <span>{t("渲染中…")}</span>
              </div>
            )}
          </div>
        )}
        {!isText && !img && !thumb && busy && (
          <div className="pv-loading static" role="status">
            <span className="spinner" />
            <span>{t("渲染中…")}</span>
          </div>
        )}
        {!isText && !img && !busy && doc?.status === "protected" && (
          <UnlockForm
            id={doc.id}
            onUnlocked={() => {
              api.getDocument(doc.id).then((d) => d && setDoc(d));
              onChanged();
            }}
          />
        )}
        {!isText && !img && !busy && doc?.status !== "protected" && <div className="muted">{previewErr ? t("此类型暂无预览") : t("无预览")}</div>}
      </div>
      {zoom && (isGrid || (isText && text !== null)) && (
        <div className="viewer-backdrop" onMouseDown={(e) => e.target === e.currentTarget && setZoom(false)}>
          <div className="viewer">
            <div className="viewer-bar">
              <span className="viewer-title" title={doc.name}>{displayName(doc)}</span>
              <button className={"wide" + (findOpen ? " on" : "")} aria-pressed={findOpen} onClick={() => (findOpen ? closeFind() : openFind())} title={t("查找 (Ctrl+F)")}>
                ⌕ {t("查找")}
              </button>
              {isGrid && note && <span className="muted" role="status">{note}</span>}
              {isGrid && (
                <button className="wide" disabled={exporting} onClick={exportPdf} title={t("另存为 PDF 文件")}>{exporting ? t("导出中…") : t("导出 PDF")}</button>
              )}
              <button className="viewer-close" title={t("关闭")} onClick={() => setZoom(false)}>×</button>
            </div>
            {findOpen && (
              <FindBar
                query={findQuery}
                onQueryChange={setFindQuery}
                caseSensitive={findCase}
                onCaseSensitive={setFindCase}
                count={isGrid ? gridMatches.length : findCount}
                index={findIndex}
                loading={isGrid && gridFindLoading}
                onPrev={() => stepFind(-1)}
                onNext={() => stepFind(1)}
                onClose={closeFind}
              />
            )}
            {isGrid ? (
              <div className="viewer-sheet">
                <SheetGrid doc={doc} sheet={startPage} focus={gridFocus} />
              </div>
            ) : isMd ? (
              <MdView text={text!} className="viewer-md" hostRef={mdHostRef} />
            ) : (
              <pre ref={preHostRef} className="text-preview viewer-text">{text}</pre>
            )}
          </div>
        </div>
      )}
      {zoom && !isGrid && !isText && (
        <PreviewViewer doc={doc} page={page} maxPage={maxPage} onClose={() => setZoom(false)} />
      )}
      {!isText && !isGrid && <div className="pager">
        <button disabled={page === 0 || busy} onClick={() => setPage(page - 1)}>‹</button>
        <span>{t("第 {n} 页", { n: page + 1 })}{last != null ? ` / ${last + 1}` : ""}</span>
        <button disabled={!canNext || busy || !img} onClick={() => setPage(page + 1)}>›</button>
      </div>}

      <h1 title={doc.name}>{displayName(doc)}</h1>
      <div className="actions">
        <button className="primary" onClick={() => api.openDocument(doc.id)}>{t("打开")}</button>
        <button onClick={() => api.revealDocument(doc.id)}>{t("在文件夹中显示")}</button>
        <button className="danger" onClick={trash} title={t("移到回收站")}>{t("删除")}</button>
      </div>
      {note && <p className="notice">{note}</p>}
      {STATUS_LABEL[doc.status] && (
        <p className="notice">
          {STATUS_LABEL[doc.status]}
          {doc.error ? t("：{error}", { error: doc.error }) : doc.status === "needs_ocr" ? t("：没有可提取的文字层，识别后才能搜索正文。") : ""}
        </p>
      )}

      <h3>{t("标签")}</h3>
      <div className="tagbox">
        {doc.tags.map((tg) => (
          <span key={tg} className="badge tag">
            {tg}
            <button title={t("移除标签")} onClick={() => removeTag(tg)}>×</button>
          </span>
        ))}
        <input
          list="all-tags"
          value={newTag}
          placeholder={t("添加标签，回车确认")}
          onChange={(e) => setNewTag(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && addTag()}
        />
        <datalist id="all-tags">
          {allTags.filter((t) => !doc.tags.includes(t.name)).map((t) => <option key={t.id} value={t.name} />)}
        </datalist>
      </div>

      <h3>{t("信息")}</h3>
      <dl className="info">
        {rows.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd title={v}>{v}</dd>
          </div>
        ))}
      </dl>

      <h3>
        {t("提取的文本")}{" "}
        <button className="link" onClick={() => setShowText(!showText)}>{showText ? t("收起") : t("展开")}</button>
      </h3>
      {showText && <pre className="text">{text ?? t("加载中…")}</pre>}
    </div>
  );
}
