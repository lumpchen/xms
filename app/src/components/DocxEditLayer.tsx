import { useEffect, useRef, useState } from "react";
import type { DocxEditor } from "./useDocxEditor";

/** Keys the backend moves the caret or edits with. */
const KEYS = new Set(["Backspace", "Delete", "Enter", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"]);

type Box = { x: number; y: number; w: number; h: number; rot: number };
/** Handles: which sides they move (-1 left/top, 1 right/bottom). */
const HANDLES: { id: string; sx: number; sy: number }[] = [
  { id: "nw", sx: -1, sy: -1 }, { id: "n", sx: 0, sy: -1 }, { id: "ne", sx: 1, sy: -1 }, { id: "e", sx: 1, sy: 0 },
  { id: "se", sx: 1, sy: 1 }, { id: "s", sx: 0, sy: 1 }, { id: "sw", sx: -1, sy: 1 }, { id: "w", sx: -1, sy: 0 },
];
type Gesture = { mode: "move" | "rotate" | "resize"; sx: number; sy: number; from: { x: number; y: number }; box: Box; moved: boolean };

const rotate = (x: number, y: number, deg: number) => {
  const a = (deg * Math.PI) / 180;
  return { x: x * Math.cos(a) - y * Math.sin(a), y: x * Math.sin(a) + y * Math.cos(a) };
};

/**
 * Over the page picture of a Word document being edited: shows the caret and the selection, and takes the mouse
 * (click, double click, drag) and the keyboard (through a hidden box, so input methods work) for editing.
 * `scale` is displayed pixels per page point.
 */
export function DocxEditLayer({ dx, page, scale }: { dx: DocxEditor; page: number; scale: number }) {
  const layer = useRef<HTMLDivElement>(null);
  const drag = useRef(false);
  const composing = useRef(false);
  const st = dx.st;
  const obj = st?.object && st.object.page === page ? st.object : null;
  const [live, setLive] = useState<Box | null>(null);
  const gesture = useRef<Gesture | null>(null);
  const crop = dx.cropping && obj?.kind === "picture";

  /** The box a gesture has made so far, when the pointer is at `p`. */
  const boxAt = (g: Gesture, p: { x: number; y: number }, shift: boolean, keepRatio: boolean): Box => {
    const b = g.box;
    const dx0 = p.x - g.from.x;
    const dy0 = p.y - g.from.y;
    if (g.mode === "move") return { ...b, x: b.x + dx0, y: b.y + dy0 };
    const cx = b.x + b.w / 2;
    const cy = b.y + b.h / 2;
    if (g.mode === "rotate") {
      let rot = (Math.atan2(p.y - cy, p.x - cx) * 180) / Math.PI + 90;
      if (shift) rot = Math.round(rot / 15) * 15;
      return { ...b, rot: ((rot % 360) + 360) % 360 };
    }
    const d = rotate(dx0, dy0, -b.rot);
    let w = Math.max(8, b.w + g.sx * d.x);
    let h = Math.max(8, b.h + g.sy * d.y);
    if (g.sx === 0) w = b.w;
    if (g.sy === 0) h = b.h;
    if (keepRatio && g.sx !== 0 && g.sy !== 0) {
      const k = Math.max(w / b.w, h / b.h);
      w = b.w * k;
      h = b.h * k;
    }
    const c = rotate(g.sx * (w - b.w) / 2, g.sy * (h - b.h) / 2, b.rot);
    return { x: cx + c.x - w / 2, y: cy + c.y - h / 2, w, h, rot: b.rot };
  };

  useEffect(() => {
    const move = (e: MouseEvent) => {
      const g = gesture.current;
      const p = point(e);
      if (!g || !p) return;
      g.moved = true;
      setLive(boxAt(g, p, e.shiftKey, obj?.kind === "picture" && !crop));
    };
    const up = (e: MouseEvent) => {
      const g = gesture.current;
      gesture.current = null;
      if (!g) return;
      const p = point(e);
      setLive(null);
      dx.inputRef.current?.focus();
      if (!p || !g.moved) return;
      const b = boxAt(g, p, e.shiftKey, obj?.kind === "picture" && !crop);
      if (crop && g.mode === "resize") {
        const o = g.box;
        const d = rotate(p.x - g.from.x, p.y - g.from.y, -o.rot);
        const [l, t, r, bt] = [g.sx < 0 ? d.x : 0, g.sy < 0 ? d.y : 0, g.sx > 0 ? d.x : 0, g.sy > 0 ? d.y : 0];
        dx.object("crop", [l, t, r, bt].map((n) => n.toFixed(2)).join(","));
      } else {
        dx.object("xform", [b.x, b.y, b.w, b.h, b.rot].map((n) => n.toFixed(2)).join(","));
      }
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  });

  const begin = (e: React.MouseEvent, mode: Gesture["mode"], sx = 0, sy = 0) => {
    if (e.button !== 0 || !obj) return;
    e.preventDefault();
    e.stopPropagation();
    const p = point(e);
    if (!p) return;
    gesture.current = { mode, sx, sy, from: p, box: { x: obj.x, y: obj.y, w: obj.w, h: obj.h, rot: obj.rot }, moved: false };
  };

  /** Is page point `p` inside the selected object (turned back to its own axes)? */
  const inside = (p: { x: number; y: number }) => {
    if (!obj) return false;
    const r = rotate(p.x - (obj.x + obj.w / 2), p.y - (obj.y + obj.h / 2), -obj.rot);
    return Math.abs(r.x) <= obj.w / 2 && Math.abs(r.y) <= obj.h / 2;
  };

  useEffect(() => {
    dx.inputRef.current?.focus();
  }, [dx.inputRef]);

  const point = (e: { clientX: number; clientY: number }) => {
    const r = layer.current?.getBoundingClientRect();
    if (!r || r.width === 0) return null;
    // the layer covers the page picture: pixels to page points
    return { x: (e.clientX - r.left) / scale, y: (e.clientY - r.top) / scale };
  };

  // dragging goes on outside the page too
  useEffect(() => {
    const move = (e: MouseEvent) => {
      if (!drag.current || dx.busy) return;
      const p = point(e);
      if (p) dx.click(page, p.x, p.y, true);
    };
    const up = () => {
      drag.current = false;
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
    return () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
    };
  });

  const send = (text: string) => {
    if (text) dx.type(text);
  };

  const caret = st?.caret && st.caret.page === page ? st.caret : null;
  const rects = st ? st.rects.filter((r) => r.page === page) : [];

  const frame = st?.frame && st.frame.page === page ? st.frame : null;

  return (
    <div
      ref={layer}
      className="dxl"
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.stopPropagation(); // keep the viewer from starting a pan while selecting text on a zoomed page
        dx.inputRef.current?.focus();
        const p = point(e);
        if (!p) return;
        // a selected picture or shape (not being typed into) is dragged by its body
        if (obj && !obj.editing && obj.floating !== false && e.detail < 2 && inside(p)) return begin(e, "move");
        if (e.detail >= 2) dx.selectWord(page, p.x, p.y);
        else {
          drag.current = true;
          dx.click(page, p.x, p.y, e.shiftKey);
        }
      }}
    >
      {obj && (() => {
        const b = live ?? obj;
        const tools = !dx.busy || live;
        return (
          <div className={"dxl-obj" + (crop ? " crop" : "")} style={{ left: b.x * scale, top: b.y * scale, width: b.w * scale, height: b.h * scale, transform: `rotate(${b.rot}deg)` }}>
            {obj.editing && (["t", "r", "b", "l"] as const).map((side) => <div key={side} className={`dxl-edge ${side}`} onMouseDown={(e) => begin(e, "move")} />)}
            {tools && HANDLES.map((h) => (
              <div key={h.id} className={`dxl-h ${h.id}`} onMouseDown={(e) => begin(e, "resize", h.sx, h.sy)} />
            ))}
            {tools && !crop && <div className="dxl-rot" onMouseDown={(e) => begin(e, "rotate")} />}
          </div>
        );
      })()}
      {frame && <div className="dxl-frame" style={{ left: frame.x * scale, top: frame.y * scale, width: frame.w * scale, height: frame.h * scale }} />}
      {rects.map((r, i) => (
        <div key={i} className="dxl-sel" style={{ left: r.x * scale, top: r.y * scale, width: r.w * scale, height: r.h * scale }} />
      ))}
      {caret && !st?.hasSelection && <div className="dxl-caret" key={`${caret.x}|${caret.y}|${st?.revision}`} style={{ left: caret.x * scale, top: caret.y * scale, height: caret.h * scale }} />}
      <textarea
        ref={dx.inputRef}
        className="dxl-input"
        style={caret ? { left: caret.x * scale, top: caret.y * scale, height: caret.h * scale } : undefined}
        aria-label="editor"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        onCompositionStart={() => (composing.current = true)}
        onCompositionEnd={(e) => {
          composing.current = false;
          send(e.data || e.currentTarget.value);
          e.currentTarget.value = "";
        }}
        onInput={(e) => {
          if (composing.current) return;
          send(e.currentTarget.value);
          e.currentTarget.value = "";
        }}
        onCopy={(e) => {
          if (!st?.hasSelection) return;
          e.clipboardData.setData("text/plain", st.selectedText);
          e.preventDefault();
        }}
        onCut={(e) => {
          if (!st?.hasSelection) return;
          e.clipboardData.setData("text/plain", st.selectedText);
          e.preventDefault();
          dx.key("Delete");
        }}
        onPaste={(e) => {
          e.preventDefault();
          send(e.clipboardData.getData("text/plain"));
        }}
        onKeyDown={(e) => {
          if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) return;
          const mod = e.ctrlKey || e.metaKey;
          const k = e.key.toLowerCase();
          if (mod) {
            if (k === "a") dx.selectAll();
            else if (k === "z") (e.shiftKey ? dx.redo() : dx.undo());
            else if (k === "y") dx.redo();
            else if (k === "b") dx.format("bold");
            else if (k === "i") dx.format("italic");
            else if (k === "u") dx.format("underline");
            else if (KEYS.has(e.key)) dx.key(e.key, e.shiftKey, true);
            else return; // copy, cut and paste go through their own events
            e.preventDefault();
            return;
          }
          if (KEYS.has(e.key)) {
            e.preventDefault();
            dx.key(e.key, e.shiftKey, false);
          } else if (e.key === "Tab") {
            e.preventDefault();
            if (dx.st?.table) dx.key("Tab", e.shiftKey, false);
            else send("\t");
          }
        }}
      />
    </div>
  );
}
