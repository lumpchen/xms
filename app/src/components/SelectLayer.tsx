import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import type { PageLayer } from "../types";
import { t } from "../i18n";

/** Formats whose pages get a selectable text layer over the rendered image. */
export const SELECTABLE = new Set(["docx", "pptx"]);

/** One line of text, invisible, stretched to the width the line has on the page so selecting it lines up with the picture. */
function Line({ x, y, w, h, text, scale }: { x: number; y: number; w: number; h: number; text: string; scale: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState(1);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.transform = "none";
    const own = el.scrollWidth;
    setFit(own > 0 ? (w * scale) / own : 1);
  }, [text, w, h, scale]);
  return (
    <div
      ref={ref}
      className="sl-line"
      style={{ left: x * scale, top: y * scale, height: h * scale, lineHeight: `${h * scale}px`, fontSize: (h * scale) / 1.2, transform: `scaleX(${fit})` }}
    >
      {text}
    </div>
  );
}

/** Crops `rect` (page points) out of the page picture as PNG. */
async function cropPng(img: HTMLImageElement, layer: PageLayer, rect: [number, number, number, number]): Promise<Blob | null> {
  const k = img.naturalWidth / layer.w;
  const [x, y, w, h] = rect.map((v) => v * k);
  const cv = document.createElement("canvas");
  cv.width = Math.max(1, Math.round(w));
  cv.height = Math.max(1, Math.round(h));
  const g = cv.getContext("2d");
  if (!g) return null;
  g.drawImage(img, x, y, w, h, 0, 0, cv.width, cv.height);
  return new Promise((res) => cv.toBlob((b) => res(b), "image/png"));
}

/**
 * Makes a rendered Word page or slide selectable: the text can be selected and copied (Ctrl+C), and a
 * click on a picture selects it, to be copied as an image (Ctrl+C or the button).
 * `scale` is displayed pixels per page point.
 */
export function SelectLayer({ docId, page, scale, imgRef }: { docId: number; page: number; scale: number; imgRef: React.RefObject<HTMLImageElement | null> }) {
  const [layer, setLayer] = useState<PageLayer | null>(null);
  const [pick, setPick] = useState<number | null>(null);
  const [note, setNote] = useState<string | null>(null);

  useEffect(() => {
    setLayer(null);
    setPick(null);
    let live = true;
    api
      .pageLayer(docId, page)
      .then((l) => live && setLayer(l))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [docId, page]);

  async function copyPicture(i: number) {
    const img = imgRef.current;
    if (!layer || !img) return;
    try {
      const blob = await cropPng(img, layer, layer.images[i]);
      if (!blob) throw new Error("no picture");
      await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
      setNote(t("已复制图片"));
    } catch {
      setNote(t("复制图片失败"));
    }
    setTimeout(() => setNote(null), 1500);
  }

  // Ctrl+C with a picture picked copies the picture; otherwise the browser copies the selected text
  useEffect(() => {
    if (pick == null) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && !String(window.getSelection() ?? "")) {
        e.preventDefault();
        void copyPicture(pick);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pick, layer]);

  if (!layer) return null;
  return (
    <div className="sl" onMouseDown={(e) => e.target === e.currentTarget && setPick(null)}>
      {layer.images.map(([x, y, w, h], i) => (
        <div
          key={`i${i}`}
          className={"sl-img" + (pick === i ? " on" : "")}
          style={{ left: x * scale, top: y * scale, width: w * scale, height: h * scale }}
          onMouseDown={() => {
            window.getSelection()?.removeAllRanges();
            setPick(i);
          }}
        >
          {pick === i && (
            <button className="sl-copy" onMouseDown={(e) => e.stopPropagation()} onClick={() => copyPicture(i)}>
              {t("复制图片")}
            </button>
          )}
        </div>
      ))}
      {layer.lines.map((l, i) => (
        <Line key={`t${i}`} {...l} scale={scale} />
      ))}
      {note && <div className="sl-note">{note}</div>}
    </div>
  );
}
