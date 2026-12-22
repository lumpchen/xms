import { Fragment, useEffect, useMemo, useRef } from "react";
import { t } from "../i18n";
import { displayName, fmtDate, fmtSize, STATUS_LABEL } from "../format";
import type { SearchHit } from "../types";
import { Highlight, queryTerms } from "./Highlight";
import { Snippet } from "./Snippet";
import { Thumb } from "./Thumb";

export type ViewMode = "gallery" | "list" | "compact";

interface Props {
  view: ViewMode;
  hits: SearchHit[];
  selectedId: number | null;
  /** the documents ticked for a group action (Ctrl / Shift click); the shown one is `selectedId` */
  checked: Set<number>;
  loading: boolean;
  hasMore: boolean;
  query: string;
  /** the hits are copies of the same files, listed together: show a heading for each group */
  groupDuplicates?: boolean;
  onSelect: (id: number, mods: { ctrl: boolean; shift: boolean }) => void;
  onSelectAll: () => void;
  onDelete: () => void;
  onMore: () => void;
}

export function ResultList({ view, hits, selectedId, checked, loading, hasMore, query, groupDuplicates, onSelect, onSelectAll, onDelete, onMore }: Props) {
  const listRef = useRef<HTMLUListElement>(null);
  const terms = useMemo(() => queryTerms(query), [query]);
  const moreRef = useRef<HTMLLIElement>(null);
  const onMoreRef = useRef(onMore);
  onMoreRef.current = onMore;

  // Load the next page before the end is reached: when the last rows come within a screen of the view.
  useEffect(() => {
    const end = moreRef.current;
    const root = listRef.current;
    if (!hasMore || !end || !root) return;
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && onMoreRef.current(), { root, rootMargin: "0px 0px 600px 0px" });
    io.observe(end);
    return () => io.disconnect();
    // a finished load re-arms the observer, so a still-visible end triggers the next page
  }, [hasMore, loading, hits.length]);

  // keep the keyboard-selected row in view
  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }, [selectedId]);

  function onKey(e: React.KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") {
      e.preventDefault();
      onSelectAll();
      return;
    }
    if (e.key === "Delete") {
      e.preventDefault();
      onDelete();
      return;
    }
    const keys = view === "gallery" ? ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight"] : ["ArrowDown", "ArrowUp"];
    if (!keys.includes(e.key)) return;
    e.preventDefault();
    const i = hits.findIndex((h) => h.doc.id === selectedId);
    // in the gallery up / down move a whole row: as many cards as share the first card's top edge
    let step = 1;
    if (view === "gallery" && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      const cards = Array.from(listRef.current?.querySelectorAll<HTMLElement>("li[role=option]") ?? []);
      step = Math.max(1, cards.findIndex((c) => c.offsetTop !== cards[0]?.offsetTop));
      if (step === 1 && cards.length > 1 && cards[1].offsetTop === cards[0].offsetTop) step = cards.length;
    }
    const fwd = e.key === "ArrowDown" || e.key === "ArrowRight";
    const n = fwd ? Math.min(hits.length - 1, i + step) : Math.max(0, i - step);
    if (hits[n]) onSelect(hits[n].doc.id, { ctrl: false, shift: e.shiftKey });
  }

  if (!loading && hits.length === 0) {
    return <div className="empty">{query ? t("没有找到匹配的文档") : t("还没有文档。在左下角“设置”中添加文件夹并扫描。")}</div>;
  }

  return (
    <ul className={`results ${view}`} ref={listRef} tabIndex={0} onKeyDown={onKey}>
      {hits.map(({ doc, snippet }, i) => (
        <Fragment key={doc.id}>
        {groupDuplicates && (i === 0 || hits[i - 1].doc.hash !== doc.hash) && (
          <li className="dup-head" role="presentation">
            {(() => {
              const n = hits.filter((h) => h.doc.hash === doc.hash).length;
              return t("{n} 份相同 · 每份 {size} · 多占 {extra}", { n, size: fmtSize(doc.size), extra: fmtSize(doc.size * (n - 1)) });
            })()}
          </li>
        )}
        <li role="option" aria-selected={doc.id === selectedId} className={(doc.id === selectedId ? "sel" : "") + (checked.has(doc.id) ? " checked" : "")} onClick={(e) => onSelect(doc.id, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey })}>
          {view !== "compact" && <Thumb id={doc.id} ext={doc.ext} version={doc.indexed_at} />}
          <div className="meta">
            <div className="title"><Highlight text={displayName(doc)} terms={terms} /></div>
            {doc.title && doc.title !== doc.name && <div className="sub">{doc.name}</div>}
            {groupDuplicates && <div className="sub dup-path" title={doc.path}>{doc.path}</div>}
            {snippet && <div className="snippet"><Snippet text={snippet} /></div>}
            <div className="sub" title={view === "gallery" ? displayName(doc) : undefined}>
              <span className="badge">{doc.ext}</span>
              {STATUS_LABEL[doc.status] && <span className="badge warn">{STATUS_LABEL[doc.status]}</span>}
              {fmtSize(doc.size)} · {fmtDate(doc.mtime)}
              {doc.tags.map((t) => <span key={t} className="badge tag">{t}</span>)}
            </div>
          </div>
        </li>
        </Fragment>
      ))}
      {hasMore && (
        <li className="more" ref={moreRef}>
          {loading ? <span className="spinner" role="status" aria-label={t("加载中…")} /> : <button onClick={onMore}>{t("加载更多")}</button>}
        </li>
      )}
    </ul>
  );
}
