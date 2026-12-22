import { useState } from "react";
import type { AddSpec, Anchor, FontFamily, Rgb } from "../api";
import { t } from "../i18n";

export type AddKind = "text" | "image" | "headerFooter" | "watermark" | "background" | "bates";

/** getters, so each read follows the current language */
export const ADD_KIND_LABEL: Record<AddKind, string> = {
  get text() { return t("文字"); },
  get image() { return t("图片"); },
  get headerFooter() { return t("页眉和页脚"); },
  get watermark() { return t("水印"); },
  get background() { return t("背景"); },
  get bates() { return t("Bates 编号"); },
};

const ANCHORS: Anchor[][] = [
  ["topLeft", "topCenter", "topRight"],
  ["middleLeft", "center", "middleRight"],
  ["bottomLeft", "bottomCenter", "bottomRight"],
];

const slotLabels = () => [t("页眉左"), t("页眉中"), t("页眉右"), t("页脚左"), t("页脚中"), t("页脚右")];

const toHex = (c: Rgb) => "#" + c.map((v) => Math.round(v * 255).toString(16).padStart(2, "0")).join("");
const fromHex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255) as Rgb;

interface Props {
  kind: AddKind;
  /** pages the content goes to when "selected pages" is chosen (0-based) */
  selected: number[];
  pageCount: number;
  busy: boolean;
  error: string | null;
  /** resolves true when the content was added (the dialog then closes) */
  onApply: (pages: number[], spec: AddSpec) => Promise<boolean>;
  onCancel: () => void;
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <label className="ac-field">
      <span>{label}</span>
      {children}
    </label>
  );
}

function ColorField({ label, value, onChange }: { label: string; value: Rgb; onChange: (c: Rgb) => void }) {
  return (
    <Field label={label}>
      <input type="color" value={toHex(value)} onChange={(e) => onChange(fromHex(e.target.value))} />
    </Field>
  );
}

function AnchorPicker({ value, onChange }: { value: Anchor; onChange: (a: Anchor) => void }) {
  return (
    <div className="ac-anchor" role="radiogroup" aria-label={t("位置")}>
      {ANCHORS.flat().map((a) => (
        <button key={a} type="button" role="radio" aria-checked={a === value} className={a === value ? "on" : ""} onClick={() => onChange(a)} />
      ))}
    </div>
  );
}

function FontSelect({ value, onChange }: { value: FontFamily; onChange: (f: FontFamily) => void }) {
  return (
    <select value={value} onChange={(e) => onChange(e.target.value as FontFamily)}>
      <option value="helvetica">{t("Helvetica（无衬线）")}</option>
      <option value="times">{t("Times（衬线）")}</option>
      <option value="courier">{t("Courier（等宽）")}</option>
    </select>
  );
}

const num = (s: string, fallback: number) => (Number.isFinite(parseFloat(s)) ? parseFloat(s) : fallback);

/** Form for one kind of added content, with the pages it applies to. */
export function AddContentDialog({ kind, selected, pageCount, busy, error, onApply, onCancel }: Props) {
  const [scope, setScope] = useState<"selected" | "all">(selected.length ? "selected" : "all");
  const [color, setColor] = useState<Rgb>(kind === "watermark" ? [0.6, 0.6, 0.6] : kind === "background" ? [1, 0.95, 0.7] : [0, 0, 0]);
  const [family, setFamily] = useState<FontFamily>("helvetica");
  const [anchor, setAnchor] = useState<Anchor>(kind === "image" ? "center" : "bottomCenter");
  const [margin, setMargin] = useState("36");
  // text / watermark
  const [text, setText] = useState(kind === "watermark" ? "CONFIDENTIAL" : "");
  const [size, setSize] = useState(kind === "text" ? "18" : "0");
  const [bold, setBold] = useState(false);
  const [italic, setItalic] = useState(false);
  // image
  const [width, setWidth] = useState("40");
  // header / footer
  const [texts, setTexts] = useState<string[]>(["", "", "", "", "<<Page 1 of n>>", ""]);
  const [hfSize, setHfSize] = useState("9");
  const [startNumber, setStartNumber] = useState("1");
  const [replace, setReplace] = useState(true);
  // Bates
  const [prefix, setPrefix] = useState("");
  const [suffix, setSuffix] = useState("");
  const [digits, setDigits] = useState("6");
  const [start, setStart] = useState("1");
  const [slot, setSlot] = useState(5);
  // watermark / background
  const [opacity, setOpacity] = useState(kind === "background" ? "100" : "50");
  const [rotation, setRotation] = useState("45");
  const [behind, setBehind] = useState(false);

  const pages = scope === "selected" ? selected : Array.from({ length: pageCount }, (_, i) => i);

  function spec(): AddSpec {
    switch (kind) {
      case "text":
        return { kind, text, size: num(size, 18), color, family, bold, italic, anchor, margin: num(margin, 36) };
      case "image":
        return { kind, anchor, margin: num(margin, 36), widthPercent: num(width, 40) };
      case "headerFooter":
        return { kind, texts, fontSize: num(hfSize, 9), color, family, startNumber: Math.max(0, Math.floor(num(startNumber, 1))), replace };
      case "bates":
        return { kind, digits: Math.floor(num(digits, 6)), start: Math.max(0, Math.floor(num(start, 1))), prefix, suffix, slot, fontSize: num(hfSize, 9), color };
      case "watermark":
        return { kind, text, fontSize: num(size, 0), color, opacity: num(opacity, 50) / 100, rotation: num(rotation, 45), behind };
      case "background":
        return { kind, color, opacity: num(opacity, 100) / 100 };
    }
  }

  return (
    <div className="ac-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && onCancel()}>
      <form
        className="ac-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={t("添加{kind}", { kind: ADD_KIND_LABEL[kind] })}
        onSubmit={(e) => {
          e.preventDefault();
          if (!busy && pages.length) onApply(pages, spec());
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            if (!busy) onCancel();
          }
        }}
      >
        <h2>{t("添加{kind}", { kind: ADD_KIND_LABEL[kind] })}</h2>

        {(kind === "text" || kind === "watermark" || kind === "headerFooter" || kind === "bates") && (
          <p className="ac-hint">{t("文字目前只支持英文、数字和常见西文符号，中文等字符暂时无法绘制。")}</p>
        )}

        {kind === "text" && (
          <>
            <Field label={t("内容")}>
              <textarea rows={3} value={text} autoFocus onChange={(e) => setText(e.target.value)} />
            </Field>
            <div className="ac-row">
              <Field label={t("字体")}><FontSelect value={family} onChange={setFamily} /></Field>
              <Field label={t("字号")}><input type="number" min={1} max={400} value={size} onChange={(e) => setSize(e.target.value)} /></Field>
              <ColorField label={t("颜色")} value={color} onChange={setColor} />
            </div>
            <div className="ac-row">
              <label className="ac-check"><input type="checkbox" checked={bold} onChange={(e) => setBold(e.target.checked)} />{t("粗体")}</label>
              <label className="ac-check"><input type="checkbox" checked={italic} onChange={(e) => setItalic(e.target.checked)} />{t("斜体")}</label>
            </div>
          </>
        )}

        {(kind === "text" || kind === "image") && (
          <div className="ac-row">
            <Field label={t("位置")}><AnchorPicker value={anchor} onChange={setAnchor} /></Field>
            <Field label={t("离页边（磅）")}><input type="number" min={0} value={margin} onChange={(e) => setMargin(e.target.value)} /></Field>
            {kind === "image" && (
              <Field label={t("宽度（占页宽 %）")}>
                <input type="number" min={1} max={100} value={width} onChange={(e) => setWidth(e.target.value)} />
              </Field>
            )}
          </div>
        )}
        {kind === "image" && <p className="ac-hint">{t("点“添加”后选择图片文件，支持 PNG、JPEG、TIFF、GIF、BMP。")}</p>}

        {kind === "headerFooter" && (
          <>
            <div className="ac-grid3">
              {slotLabels().map((label, i) => (
                <Field key={label} label={label}>
                  <input
                    value={texts[i]}
                    autoFocus={i === 4}
                    onChange={(e) => setTexts((prev) => prev.map((x, k) => (k === i ? e.target.value : x)))}
                  />
                </Field>
              ))}
            </div>
            <p className="ac-hint">
              {t("可用标记：<<1>> 页码，<<n>> 总页数，<<Page 1 of n>>，<<yyyy-mm-dd>> 日期。")}
            </p>
            <div className="ac-row">
              <Field label={t("字体")}><FontSelect value={family} onChange={setFamily} /></Field>
              <Field label={t("字号")}><input type="number" min={1} max={144} value={hfSize} onChange={(e) => setHfSize(e.target.value)} /></Field>
              <ColorField label={t("颜色")} value={color} onChange={setColor} />
              <Field label={t("起始页码")}><input type="number" min={0} value={startNumber} onChange={(e) => setStartNumber(e.target.value)} /></Field>
            </div>
            <label className="ac-check"><input type="checkbox" checked={replace} onChange={(e) => setReplace(e.target.checked)} />{t("替换这些页上已有的页眉和页脚")}</label>
          </>
        )}

        {kind === "bates" && (
          <>
            <div className="ac-row">
              <Field label={t("前缀")}><input value={prefix} autoFocus onChange={(e) => setPrefix(e.target.value)} /></Field>
              <Field label={t("起始编号")}><input type="number" min={0} value={start} onChange={(e) => setStart(e.target.value)} /></Field>
              <Field label={t("位数")}><input type="number" min={1} max={12} value={digits} onChange={(e) => setDigits(e.target.value)} /></Field>
              <Field label={t("后缀")}><input value={suffix} onChange={(e) => setSuffix(e.target.value)} /></Field>
            </div>
            <div className="ac-row">
              <Field label={t("位置")}>
                <select value={slot} onChange={(e) => setSlot(Number(e.target.value))}>
                  {slotLabels().map((s, i) => <option key={s} value={i}>{s}</option>)}
                </select>
              </Field>
              <Field label={t("字号")}><input type="number" min={1} max={144} value={hfSize} onChange={(e) => setHfSize(e.target.value)} /></Field>
              <ColorField label={t("颜色")} value={color} onChange={setColor} />
            </div>
            <p className="ac-hint">{t("编号按所选页面的顺序递增，例如 {example}。", { example: prefix + String(num(start, 1)).padStart(Math.floor(num(digits, 6)), "0") + suffix })}</p>
          </>
        )}

        {kind === "watermark" && (
          <>
            <Field label={t("水印文字")}><input value={text} autoFocus onChange={(e) => setText(e.target.value)} /></Field>
            <div className="ac-row">
              <Field label={t("字号（0 为自动）")}><input type="number" min={0} value={size} onChange={(e) => setSize(e.target.value)} /></Field>
              <ColorField label={t("颜色")} value={color} onChange={setColor} />
              <Field label={t("不透明度 {n}%", { n: opacity })}>
                <input type="range" min={5} max={100} value={opacity} onChange={(e) => setOpacity(e.target.value)} />
              </Field>
              <Field label={t("旋转（度）")}><input type="number" value={rotation} onChange={(e) => setRotation(e.target.value)} /></Field>
            </div>
            <label className="ac-check"><input type="checkbox" checked={behind} onChange={(e) => setBehind(e.target.checked)} />{t("放在页面内容之后")}</label>
          </>
        )}

        {kind === "background" && <p className="ac-hint">{t("如果页面自己铺了不透明的底图（如扫描件、幻灯片导出的 PDF），背景会被盖住而看不到。")}</p>}
        {kind === "background" && (
          <div className="ac-row">
            <ColorField label={t("颜色")} value={color} onChange={setColor} />
            <Field label={t("不透明度 {n}%", { n: opacity })}>
              <input type="range" min={5} max={100} value={opacity} onChange={(e) => setOpacity(e.target.value)} />
            </Field>
          </div>
        )}

        <fieldset className="ac-scope">
          <legend>{t("应用到")}</legend>
          <label className="ac-check">
            <input type="radio" name="scope" checked={scope === "selected"} disabled={!selected.length} onChange={() => setScope("selected")} />
            {t("所选页面（{n} 页）", { n: selected.length })}
          </label>
          <label className="ac-check">
            <input type="radio" name="scope" checked={scope === "all"} onChange={() => setScope("all")} />
            {t("全部页面（{n} 页）", { n: pageCount })}
          </label>
        </fieldset>

        {error && <p className="pe-error">{error}</p>}

        <div className="ac-actions">
          <button type="button" onClick={onCancel} disabled={busy}>{t("取消")}</button>
          <button type="submit" className="primary" disabled={busy || !pages.length}>{busy ? t("处理中…") : t("添加")}</button>
        </div>
      </form>
    </div>
  );
}
