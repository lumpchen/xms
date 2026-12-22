import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { pdfEdit, type FontFamily, type ItemKind, type PageItem, type PageItems, type Rgb, type TextAlign, type TextFormat } from "../api";
import type { PdfEditor } from "./usePdfEditor";
import { t } from "../i18n";

type Rect = [number, number, number, number];

interface Props {
  ed: PdfEditor;
  session: number;
  revision: number;
  page: number;
  /** CSS pixels per point */
  scale: number;
  /** a new item is being placed: click, or drag a box, on the page */
  placing: "text" | "image" | null;
  onPlaced: () => void;
  /** where the text format bar is shown (above the page) */
  barHost: HTMLElement | null;
  /** every text and picture of the page can be picked; otherwise only what was added here */
  all: boolean;
}

const idOf = (i: PageItem) => `${i.kind}:${i.index}`;
const isText = (k: ItemKind) => k === "text" || k === "addedText";
const hex = (c: Rgb) => "#" + c.map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, "0")).join("");
const unhex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255) as Rgb;
const MIN_SIZE = 8; // points: the smallest a box can be dragged to
const NEW_WIDTH = 200; // points: width of a text box made by a click

/** how the text of a field looks while it is typed */
interface Look {
  family: FontFamily;
  bold: boolean;
  italic: boolean;
  align: TextAlign;
  size: number;
  color: string;
}

/** the text field on the page: a new box (not in the document until confirmed) or an existing item */
interface Typing {
  /** the item being retyped; null for a new box */
  item: PageItem | null;
  rect: Rect;
  text: string;
  look: Look;
  /** the look it started with, to send only what changed */
  from: Look;
}

const CSS_FONT: Record<FontFamily, string> = {
  helvetica: 'Helvetica, Arial, "Liberation Sans", sans-serif',
  times: '"Times New Roman", Times, serif',
  courier: '"Courier New", Courier, monospace',
};
const FONT_LABEL: Record<FontFamily, string> = { helvetica: "Helvetica", times: "Times", courier: "Courier" };
const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48, 72];
const SWATCHES = ["#ffeb00", "#ff8a00", "#e5202a", "#ff5ca8", "#8a3ccf", "#0078d4", "#5bbcff", "#1f9d55", "#808080", "#000000"];
const aligns = (): [TextAlign, string, string][] => [
  ["left", "≡", t("左对齐")],
  ["center", "☰", t("居中")],
  ["right", "≣", t("右对齐")],
  ["justify", "▤", t("两端对齐")],
];

const lookOf = (i: PageItem): Look => ({
  family: i.family || "helvetica",
  bold: i.bold,
  italic: i.italic,
  align: i.align || "left",
  size: Math.round(i.size * 10) / 10 || 14,
  color: hex(i.color),
});
const DEFAULT_LOOK: Look = { family: "helvetica", bold: false, italic: false, align: "left", size: 14, color: "#000000" };

/** only the fields of `a` that differ from `b` */
function changes(a: Look, b: Look): TextFormat {
  const f: TextFormat = {};
  if (a.family !== b.family) f.family = a.family;
  if (a.bold !== b.bold) f.bold = a.bold;
  if (a.italic !== b.italic) f.italic = a.italic;
  if (a.align !== b.align) f.align = a.align;
  if (Math.abs(a.size - b.size) > 0.05) f.size = a.size;
  if (a.color !== b.color) f.color = unhex(a.color);
  return f;
}

function TextBar({ look, onChange, disabled }: { look: Look; onChange: (l: Look) => void; disabled: boolean }) {
  const keep = (e: React.MouseEvent) => e.preventDefault(); // buttons must not take the focus from the text field
  const sizes = SIZES.includes(look.size) ? SIZES : [...SIZES, look.size].sort((a, b) => a - b);
  return (
    <div className="tb" onMouseDown={(e) => (e.target as HTMLElement).closest("select,input") || e.preventDefault()}>
      <select value={look.family} disabled={disabled} onChange={(e) => onChange({ ...look, family: e.target.value as FontFamily })} aria-label={t("字体")}>
        {(Object.keys(FONT_LABEL) as FontFamily[]).map((f) => (
          <option key={f} value={f}>{FONT_LABEL[f]}</option>
        ))}
      </select>
      <select value={look.size} disabled={disabled} onChange={(e) => onChange({ ...look, size: Number(e.target.value) })} aria-label={t("字号")}>
        {sizes.map((s) => (
          <option key={s} value={s}>{s} pt</option>
        ))}
      </select>
      <span className="tb-sep" />
      <button className={look.bold ? "on" : ""} onMouseDown={keep} onClick={() => onChange({ ...look, bold: !look.bold })} title={t("粗体")} style={{ fontWeight: 700 }}>B</button>
      <button className={look.italic ? "on" : ""} onMouseDown={keep} onClick={() => onChange({ ...look, italic: !look.italic })} title={t("斜体")} style={{ fontStyle: "italic" }}>I</button>
      <span className="tb-sep" />
      {aligns().map(([a, icon, label]) => (
        <button key={a} className={look.align === a ? "on" : ""} onMouseDown={keep} onClick={() => onChange({ ...look, align: a })} title={label}>{icon}</button>
      ))}
      <span className="tb-sep" />
      {SWATCHES.map((c) => (
        <button key={c} className={"tb-swatch" + (look.color === c ? " on" : "")} style={{ background: c }} onMouseDown={keep} onClick={() => onChange({ ...look, color: c })} title={c} aria-label={c} />
      ))}
      <input type="color" className="tb-color" value={look.color} onChange={(e) => onChange({ ...look, color: e.target.value })} title={t("更多颜色")} />
    </div>
  );
}

type Corner = "nw" | "ne" | "sw" | "se";

interface Drag {
  id: string;
  mode: "move" | Corner;
  x: number;
  y: number;
  /** offset in points (y up) */
  dx: number;
  dy: number;
  moved: boolean;
}

/**
 * Lets the shown page be edited in place: paragraphs of text, pictures and items added with this
 * editor are outlined; click to pick one, drag to move it, drag a corner to resize, double-click
 * text to retype it. New text is typed into a field on the page with a format bar above the page;
 * ✓ confirms it. Every change is one step of the editing session (undoable).
 */
export function PageItemsLayer({ ed, session, revision, page, scale, placing, onPlaced, barHost, all }: Props) {
  const [data, setData] = useState<PageItems | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [typing, setTyping] = useState<Typing | null>(null);
  /** after a change, pick the item that now sits where the changed one was (`last`: the newest of its kind) */
  const follow = useRef<{ kind: ItemKind; rect: Rect; last?: boolean } | null>(null);
  /** the rubber band of a box being drawn, in CSS pixels of the layer */
  const [band, setBand] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);

  // the items of this page, again after every change
  useEffect(() => {
    let live = true;
    pdfEdit
      .pageItems(session, page, all)
      .then((d) => {
        if (!live) return;
        setData(d);
        const f = follow.current;
        follow.current = null;
        if (f?.last) {
          const same = d.items.filter((i) => i.kind === f.kind);
          const made = same[same.length - 1];
          setSel(made ? idOf(made) : null);
        } else if (f) {
          const cx = (f.rect[0] + f.rect[2]) / 2;
          const cy = (f.rect[1] + f.rect[3]) / 2;
          const near = d.items
            .filter((i) => i.kind === f.kind)
            .map((i) => ({ i, d: Math.hypot((i.rect[0] + i.rect[2]) / 2 - cx, (i.rect[1] + i.rect[3]) / 2 - cy) }))
            .sort((a, b) => a.d - b.d)[0];
          setSel(near && near.d < 60 ? idOf(near.i) : null);
        }
      })
      .catch(() => live && setData(null));
    return () => {
      live = false;
    };
  }, [session, revision, page, all]);

  // another page: nothing is picked
  useEffect(() => {
    setSel(null);
    setTyping(null);
    follow.current = null;
  }, [page]);

  const item = data?.items.find((i) => idOf(i) === sel) ?? null;
  const H = data?.height ?? 0;

  /** where an item ends up when `d` is applied: moved, or resized from a corner (pictures keep their proportions, text only changes width) */
  const placed = (i: PageItem, d: Drag): Rect => {
    const [x0, y0, x1, y1] = i.rect;
    if (d.mode === "move") return [x0 + d.dx, y0 + d.dy, x1 + d.dx, y1 + d.dy];
    const left = d.mode === "nw" || d.mode === "sw";
    const top = d.mode === "nw" || d.mode === "ne";
    let nx0 = left ? Math.min(x0 + d.dx, x1 - MIN_SIZE) : x0;
    let nx1 = left ? x1 : Math.max(x1 + d.dx, x0 + MIN_SIZE);
    if (isText(i.kind)) return [nx0, y0, nx1, y1];
    const w = nx1 - nx0;
    const h = (w * (y1 - y0)) / (x1 - x0);
    nx0 = left ? x1 - w : x0;
    nx1 = left ? x1 : x0 + w;
    return top ? [nx0, y0, nx1, y0 + h] : [nx0, y1 - h, nx1, y1];
  };
  const rectOf = (i: PageItem): Rect => (drag && drag.id === idOf(i) ? placed(i, drag) : i.rect);
  const css = (r: Rect) => ({ left: r[0] * scale, top: (H - r[3]) * scale, width: (r[2] - r[0]) * scale, height: (r[3] - r[1]) * scale });

  function down(i: PageItem, mode: Drag["mode"], e: React.PointerEvent) {
    if (placing || ed.busy || typing || e.button !== 0) return;
    e.stopPropagation();
    e.currentTarget.setPointerCapture(e.pointerId);
    setSel(idOf(i));
    setDrag({ id: idOf(i), mode, x: e.clientX, y: e.clientY, dx: 0, dy: 0, moved: false });
  }
  function move(e: React.PointerEvent) {
    if (!drag) return;
    const dx = (e.clientX - drag.x) / scale;
    const dy = -(e.clientY - drag.y) / scale;
    setDrag({ ...drag, dx, dy, moved: drag.moved || Math.hypot(e.clientX - drag.x, e.clientY - drag.y) > 3 });
  }
  async function up() {
    const d = drag;
    setDrag(null);
    const it = d && data?.items.find((i) => idOf(i) === d.id);
    if (!d || !d.moved || !it) return;
    const r = placed(it, d);
    follow.current = { kind: it.kind, rect: r };
    if (!(await ed.itemPlace(page, it.kind, it.index, r))) follow.current = null;
  }

  async function remove() {
    if (!item) return;
    setSel(null);
    await ed.itemDelete(page, item.kind, item.index);
  }
  async function replaceImage() {
    if (!item) return;
    follow.current = { kind: item.kind, rect: item.rect };
    if (!(await ed.imageReplace(page, item.kind, item.index))) follow.current = null;
  }
  function editText(i: PageItem) {
    if (!isText(i.kind) || ed.busy) return;
    setSel(idOf(i));
    const look = lookOf(i);
    setTyping({ item: i, rect: i.rect, text: i.text, look, from: look });
  }
  /** a new, empty text field whose top-left is at `rect`'s (a click is an empty box) */
  function newText(rect: Rect) {
    const size = DEFAULT_LOOK.size;
    const w = rect[2] - rect[0] > 20 ? rect[2] - rect[0] : NEW_WIDTH;
    const top = Math.max(rect[1], rect[3]);
    setSel(null);
    setTyping({ item: null, rect: [rect[0], top - size * 1.3, rect[0] + w, top], text: "", look: DEFAULT_LOOK, from: DEFAULT_LOOK });
  }
  async function commitTyping() {
    const ty = typing;
    if (!ty || ed.busy) return;
    if (!ty.item) {
      if (!ty.text.trim()) return setTyping(null);
      follow.current = { kind: "addedText", rect: ty.rect, last: true };
      const ok = await ed.addTextAt(page, ty.rect, ty.text, { ...changes(ty.look, DEFAULT_LOOK), size: ty.look.size, color: unhex(ty.look.color) });
      if (ok) setTyping(null);
      else follow.current = null;
      return;
    }
    const format = changes(ty.look, ty.from);
    if (ty.text === ty.item.text && !Object.keys(format).length) return setTyping(null);
    follow.current = { kind: ty.item.kind, rect: ty.item.rect };
    const ok = await ed.itemText(page, ty.item.kind, ty.item.index, ty.text, format);
    if (ok) setTyping(null);
    else follow.current = null;
  }

  // Delete removes the picked item (the viewer ignores the key while this layer is on)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!item || typing || (e.target as HTMLElement)?.tagName === "INPUT") return;
      if (e.key === "Delete") remove();
      else if (e.key === "Enter" && isText(item.kind)) editText(item);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (!data) return null;
  const sr = item ? rectOf(item) : null;
  const ty = typing;
  const tcss = ty ? css(ty.rect) : null;

  return (
    <div className="pi-layer" onPointerDown={() => !typing && setSel(null)}>
      {data.items.map((i) => {
        const on = idOf(i) === sel;
        const hidden = ty?.item && idOf(ty.item) === idOf(i); // its text is being typed in the field instead
        return (
          <div
            key={idOf(i)}
            className={`pi-item ${isText(i.kind) ? "pi-t" : "pi-i"}${on ? " selected" : ""}${i.kind.startsWith("added") ? " added" : ""}`}
            style={{ ...css(rectOf(i)), ...(hidden ? { visibility: "hidden" } : {}) }}
            onPointerDown={(e) => down(i, "move", e)}
            onPointerMove={move}
            onPointerUp={up}
            onDoubleClick={() => editText(i)}
            title={isText(i.kind) ? t("拖动移动，双击编辑文字") : t("拖动移动")}
          >
            {on && !typing && !placing &&
              (["nw", "ne", "sw", "se"] as Corner[]).map((c) => (
                <span
                  key={c}
                  className={`pi-handle ${c}`}
                  onPointerDown={(ev) => down(i, c, ev)}
                  onPointerMove={move}
                  onPointerUp={up}
                  title={isText(i.kind) ? t("拖动调整宽度") : t("拖动调整大小")}
                />
              ))}
          </div>
        );
      })}

      {placing && (
        <div
          className="pi-place"
          onPointerDown={(ev) => {
            if (ed.busy || ev.button !== 0) return;
            ev.currentTarget.setPointerCapture(ev.pointerId);
            const b = ev.currentTarget.getBoundingClientRect();
            const x = ev.clientX - b.left;
            const y = ev.clientY - b.top;
            setBand({ x0: x, y0: y, x1: x, y1: y });
          }}
          onPointerMove={(ev) => {
            if (!band) return;
            const b = ev.currentTarget.getBoundingClientRect();
            setBand({ ...band, x1: ev.clientX - b.left, y1: ev.clientY - b.top });
          }}
          onPointerUp={async () => {
            const bd = band;
            setBand(null);
            if (!bd) return;
            const drawn = Math.hypot(bd.x1 - bd.x0, bd.y1 - bd.y0) > 6;
            // points as shown, from the bottom-left; a click is an empty box
            const px = (v: number) => v / scale;
            const py = (v: number) => H - v / scale;
            const rect: Rect = drawn
              ? [px(Math.min(bd.x0, bd.x1)), py(Math.max(bd.y0, bd.y1)), px(Math.max(bd.x0, bd.x1)), py(Math.min(bd.y0, bd.y1))]
              : [px(bd.x0), py(bd.y0), px(bd.x0), py(bd.y0)];
            onPlaced();
            if (placing === "text") return newText(rect);
            follow.current = { kind: "addedImage", rect, last: true };
            if (!(await ed.addImageAt(page, rect))) follow.current = null;
          }}
        >
          {band && <div className="pi-band" style={{ left: Math.min(band.x0, band.x1), top: Math.min(band.y0, band.y1), width: Math.abs(band.x1 - band.x0), height: Math.abs(band.y1 - band.y0) }} />}
          <div className="pi-hint">{placing === "text" ? t("在页面上单击放置文字，或拖出一个区域（Esc 取消）") : t("在页面上单击放置图片，或拖出一个区域；随后选择图片文件（Esc 取消）")}</div>
        </div>
      )}

      {item && sr && !typing && !drag && !placing && (
        <div
          className="pi-bar"
          // above the item (below it at the top edge), and kept inside the page at the right edge
          style={{
            ...(css(sr).left + 190 > data.width * scale ? { right: Math.max(0, data.width * scale - css(sr).left - css(sr).width) } : { left: css(sr).left }),
            top: css(sr).top < 40 ? css(sr).top + css(sr).height + 6 : css(sr).top - 38,
          }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          {isText(item.kind) && <button onClick={() => editText(item)} title={t("编辑文字 (Enter，或双击)")}>{t("编辑文字")}</button>}
          {!isText(item.kind) && <button onClick={replaceImage} disabled={ed.busy}>{t("替换图片…")}</button>}
          <button onClick={remove} disabled={ed.busy} title={t("删除 (Delete)")}>{t("删除")}</button>
        </div>
      )}

      {ty && tcss && (
        <div className="pi-field" style={{ left: tcss.left, top: tcss.top }} onPointerDown={(e) => e.stopPropagation()}>
          <textarea
            autoFocus
            value={ty.text}
            spellCheck={false}
            placeholder={t("输入文字")}
            style={{
              width: Math.max(tcss.width, 60),
              height: Math.max(tcss.height, ty.look.size * scale * 1.3 + 8),
              fontFamily: CSS_FONT[ty.look.family],
              fontSize: ty.look.size * scale,
              fontWeight: ty.look.bold ? 700 : 400,
              fontStyle: ty.look.italic ? "italic" : "normal",
              textAlign: ty.look.align === "justify" ? "justify" : ty.look.align,
              color: ty.look.color,
            }}
            onFocus={(e) => e.currentTarget.select()}
            onChange={(e) => setTyping({ ...ty, text: e.target.value })}
            onKeyDown={(e) => {
              e.stopPropagation(); // the viewer's keys (paging, zoom, Esc) must not act while typing
              // Enter/Esc while an IME is composing (Chinese candidates) belong to the IME
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Escape") setTyping(null);
              else if (e.key === "Enter" && !e.shiftKey && (e.ctrlKey || e.metaKey || !ty.text.includes("\n"))) {
                e.preventDefault();
                commitTyping();
              }
            }}
          />
          <span className="pi-confirm">
            <button onClick={commitTyping} disabled={ed.busy} title={t("确定 (Enter)")} aria-label={t("确定")}>✓</button>
            <button onClick={() => setTyping(null)} title={t("取消 (Esc)")} aria-label={t("取消")}>✕</button>
          </span>
        </div>
      )}

      {ty && barHost && createPortal(<TextBar look={ty.look} disabled={ed.busy} onChange={(look) => setTyping({ ...ty, look })} />, barHost)}
    </div>
  );
}
