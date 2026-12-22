import { useEffect, useMemo, useRef, useState } from "react";
import { api, pdfEdit, type PageItems } from "../api";
import type { Doc, PageLayer } from "../types";
import { SELECTABLE } from "./SelectLayer";

interface Hit {
  key: string;
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Byte/code-unit ranges of `needle` inside `text`, non-overlapping. */
export function findRanges(text: string, needle: string, caseSensitive: boolean): [number, number][] {
  if (!needle) return [];
  const hay = caseSensitive ? text : text.toLowerCase();
  const q = caseSensitive ? needle : needle.toLowerCase();
  if (!q) return [];
  const out: [number, number][] = [];
  let from = 0;
  while (out.length < 1000) {
    const i = hay.indexOf(q, from);
    if (i < 0) break;
    out.push([i, i + q.length]);
    from = i + Math.max(1, q.length);
  }
  return out;
}

interface Props {
  doc: Doc;
  page: number;
  /** CSS pixels per page point */
  scale: number;
  query: string;
  caseSensitive: boolean;
  /** which match on this page (in reading order) is the one the find bar is on; -1 when none */
  activeOrdinal: number;
  /** PDF editing session showing the page, and its revision (null when not a PDF) */
  pdfSession: number | null;
  pdfRevision: number;
}

/** Highlight boxes over the rendered page for the text find bar. */
export function FindHighlights({ doc, page, scale, query, caseSensitive, activeOrdinal, pdfSession, pdfRevision }: Props) {
  const selectable = SELECTABLE.has(doc.ext);
  const isPdf = doc.ext === "pdf";
  const [layer, setLayer] = useState<PageLayer | null>(null);
  const [items, setItems] = useState<PageItems | null>(null);
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setLayer(null);
    if (!selectable) return;
    let live = true;
    api
      .pageLayer(doc.id, page)
      .then((l) => live && setLayer(l))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [doc.id, page, selectable]);

  useEffect(() => {
    setItems(null);
    if (!isPdf || pdfSession == null) return;
    let live = true;
    pdfEdit
      .pageItems(pdfSession, page, true)
      .then((p) => live && setItems(p))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [isPdf, pdfSession, pdfRevision, page]);

  const hits = useMemo<Hit[]>(() => {
    if (!query) return [];
    const out: Hit[] = [];
    if (layer) {
      for (const line of layer.lines) {
        const len = Math.max(1, line.text.length);
        for (const [s, e] of findRanges(line.text, query, caseSensitive)) {
          out.push({
            key: `${line.y}:${line.x}:${s}`,
            left: (line.x + line.w * (s / len)) * scale,
            top: line.y * scale,
            width: Math.max(2, line.w * ((e - s) / len) * scale),
            height: Math.max(4, line.h * scale),
          });
        }
      }
    } else if (items) {
      for (const it of items.items) {
        if (it.kind !== "text" && it.kind !== "addedText") continue;
        const found = findRanges(it.text, query, caseSensitive);
        if (!found.length) continue;
        const [x0, y0, x1, y1] = it.rect;
        const box = {
          left: x0 * scale,
          top: (items.height - y1) * scale,
          width: Math.max(2, (x1 - x0) * scale),
          height: Math.max(4, (y1 - y0) * scale),
        };
        for (let i = 0; i < found.length; i++) {
          out.push({ key: `${it.kind}:${it.index}:${i}`, ...box });
        }
      }
    }
    return out;
  }, [layer, items, query, caseSensitive, scale]);

  // keep the active match in view once its highlight exists (the page picture may just have changed)
  useEffect(() => {
    const el = host.current?.querySelector(".find-hit.active") as HTMLElement | null;
    if (el) el.scrollIntoView({ block: "center", inline: "center" });
  }, [hits, activeOrdinal]);

  if (!query || !hits.length) return null;
  return (
    <div className="find-hits" ref={host}>
      {hits.map((h, i) => (
        <div
          key={h.key}
          className={"find-hit" + (i === activeOrdinal ? " active" : "")}
          style={{ left: h.left, top: h.top, width: h.width, height: h.height }}
        />
      ))}
    </div>
  );
}
