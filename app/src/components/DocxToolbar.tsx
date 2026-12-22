import { useEffect, useMemo, useState } from "react";
import { api, pickImagePath } from "../api";
import { t } from "../i18n";
import type { DocxEditor } from "./useDocxEditor";

const FONTS = ["Arial", "Calibri", "Cambria", "Courier New", "Georgia", "Times New Roman", "Verdana", "微软雅黑", "宋体", "黑体"];

/** A button that leaves the keyboard focus in the page. */
function Btn({ on, disabled, title, onClick, children, className }: { on?: boolean; disabled?: boolean; title: string; onClick: () => void; children: React.ReactNode; className?: string }) {
  return (
    <button className={`dxt-btn${on ? " on" : ""}${className ? " " + className : ""}`} disabled={disabled} title={title} aria-label={title} aria-pressed={on} onMouseDown={(e) => e.preventDefault()} onClick={onClick}>
      {children}
    </button>
  );
}

const AlignIcon = ({ kind }: { kind: "left" | "center" | "right" | "justify" }) => {
  const w = { left: [14, 10, 14, 8], center: [14, 10, 14, 10], right: [14, 10, 14, 6], justify: [14, 14, 14, 14] }[kind];
  const x = (len: number) => (kind === "center" ? (16 - len) / 2 : kind === "right" ? 16 - len : 1);
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
      {w.map((len, i) => (
        <rect key={i} x={x(len)} y={2 + i * 3.6} width={len} height="1.6" rx="0.8" />
      ))}
    </svg>
  );
};


type TableKind = "row_above" | "row_below" | "col_left" | "col_right" | "delete_row" | "delete_col";

/** A 3 x 3 grid with the row or column an operation acts on shaded, and a + or × on it. */
const TableIcon = ({ kind }: { kind: TableKind }) => {
  const del = kind.startsWith("delete");
  const row = kind.endsWith("row") || kind === "row_above" || kind === "row_below";
  const at = { row_above: 0, row_below: 2, col_left: 0, col_right: 2, delete_row: 1, delete_col: 1 }[kind];
  const lo = [2, 6.7, 11.3][at];
  const hi = lo + (at === 0 ? 4.7 : at === 1 ? 4.6 : 4.7);
  const mid = (lo + hi) / 2;
  const [cx, cy] = row ? [9, mid] : [mid, 9];
  const sign = del ? `M${cx - 1.6} ${cy - 1.6}l3.2 3.2M${cx + 1.6} ${cy - 1.6}l-3.2 3.2` : `M${cx - 1.8} ${cy}h3.6M${cx} ${cy - 1.8}v3.6`;
  return (
    <svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" aria-hidden="true">
      {row ? <rect x="2" y={lo} width="14" height={hi - lo} fill="currentColor" fillOpacity=".25" stroke="none" /> : <rect x={lo} y="2" width={hi - lo} height="14" fill="currentColor" fillOpacity=".25" stroke="none" />}
      <rect x="2" y="2" width="14" height="14" rx="2" />
      <path d="M2 6.7h14M2 11.3h14M6.7 2v14M11.3 2v14" strokeOpacity=".55" />
      <path d={sign} strokeWidth="1.5" stroke={del ? "#d33" : "var(--accent)"} />
    </svg>
  );
};

const FillIcon = ({ none }: { none?: boolean }) => (
  <svg width="18" height="18" viewBox="0 0 18 18" fill="none" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" aria-hidden="true">
    <rect x="3" y="3" width="12" height="12" rx="2" />
    {none ? <path d="M3.5 14.5l11-11" /> : <path d="M6 14.5l8.5-8.5M3.5 11.5l8-8M9 14.5l5.5-5.5" strokeOpacity=".7" />}
  </svg>
);


/** A 18 px line icon drawn from path data. */
const Ic = ({ d, fill }: { d: string; fill?: boolean }) => (
  <svg width="18" height="18" viewBox="0 0 18 18" fill={fill ? "currentColor" : "none"} stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={d} />
  </svg>
);
const ICONS = {
  front: "M6 2.5h9.5V12M2.5 6h9.5v9.5H2.5z",
  forward: "M7 2.5h8.5V11M2.5 7h8.5v8.5H2.5zM11 7V2.5",
  backward: "M2.5 2.5H11V11H2.5zM7 11v4.5h8.5V7H11",
  back: "M2.5 2.5H12V12H2.5zM6 12v3.5h9.5V6H12",
  copy: "M6 6h9.5v9.5H6zM3 12V2.5h9.5",
  trash: "M3.5 5h11M7 5V3h4v2M5 5l.7 10h6.6L13 5M7.5 8v4.5M10.5 8v4.5",
  image: "M2.5 3.5h13v11h-13zM2.5 12l4-4 3.5 3.5 2-2 3.5 3.5M12 7.2a.9.9 0 1 0 0-.01",
  replace: "M2.5 3.5h8v6h-8zM2.5 9.5l2.5-2.5 2 2M15.5 8.5v6h-8v-3M13.5 12.5l2 2 2-2",
  crop: "M5 1.5v11.5h11.5M1.5 5H13V16.5",
  left: "M4 8a5 5 0 1 1 1.5 5.5M4 4v4h4",
  right: "M14 8a5 5 0 1 0-1.5 5.5M14 4v4h-4",
  line: "M3 15L15 3",
};

/** A Google-Docs-like toolbar for editing a Word document: undo, font, size, bold/italic/underline, colours, alignment. */
export function DocxToolbar({ dx, tables }: { dx: DocxEditor; tables?: boolean }) {
  const st = dx.st;
  const f = st?.format;
  const off = !st;
  const back = () => dx.inputRef.current?.focus();
  const [size, setSize] = useState("");
  useEffect(() => setSize(f ? String(Math.round(f.size * 10) / 10) : ""), [f?.size]);
  // the fonts the app can draw with (the same list as Settings ▸ Fonts); the usual ones first
  const [installed, setInstalled] = useState<string[]>([]);
  useEffect(() => {
    api.listFonts().then(setInstalled).catch(() => {});
  }, []);
  const fonts = useMemo(() => {
    const have = new Set(installed);
    const usual = installed.length ? FONTS.filter((n) => have.has(n)) : FONTS;
    const rest = installed.filter((n) => !usual.includes(n)).sort((a, b) => a.localeCompare(b));
    const all = [...usual, ...rest];
    return f && f.font && !all.includes(f.font) ? [f.font, ...all] : all;
  }, [installed, f?.font]);
  const commitSize = () => {
    const n = parseFloat(size);
    if (!Number.isNaN(n) && f && n !== f.size) dx.format("size", String(n));
    back();
  };
  const obj = st?.object ?? null;
  const pic = obj?.kind === "picture";
  const lined = !!obj && obj.kind !== "table" && obj.kind !== "group";
  const insertImage = async () => {
    const p = await pickImagePath();
    if (p) dx.insertPicture(p);
  };
  const replaceImage = async () => {
    const p = await pickImagePath();
    if (p) dx.object("replace", p);
  };
  const turn = (deg: number) => {
    if (obj) dx.object("xform", [obj.x, obj.y, obj.w, obj.h, (((obj.rot + deg) % 360) + 360) % 360].map((n) => n.toFixed(2)).join(","));
  };
  const Group = ({ cap, children }: { cap: string; children: React.ReactNode }) => (
    <div className="dxt-group">
      <div className="dxt-cols">{children}</div>
      <div className="dxt-cap">{cap}</div>
    </div>
  );
  return (
    <div className="dxt dxt-ribbon" role="toolbar" aria-label={t("文字编辑工具栏")}>
      <Group cap={t("编辑")}>
        <div className="dxt-row">
          <Btn title={t("撤销 (Ctrl+Z)")} disabled={!st?.canUndo} onClick={() => dx.undo()}>↶</Btn>
          <Btn title={t("重做 (Ctrl+Y)")} disabled={!st?.canRedo} onClick={() => dx.redo()}>↷</Btn>
        </div>
      </Group>
      <span className="dxt-vsep" />
      <Group cap={t("字体")}>
        <div className="dxt-rows">
          <div className="dxt-row">
            <select className="dxt-font" disabled={off} value={f?.font ?? ""} title={t("字体")} onChange={(e) => { dx.format("font", e.target.value); back(); }}>
              {!f && <option value="" />}
              {fonts.map((n) => (
                <option key={n} value={n} style={{ fontFamily: n }}>{n}</option>
              ))}
            </select>
            <Btn title={t("缩小字号")} disabled={off} onClick={() => dx.format("sizeDelta", "-1")}>−</Btn>
            <input
              className="dxt-size"
              disabled={off}
              value={size}
              title={t("字号")}
              inputMode="decimal"
              onChange={(e) => setSize(e.target.value)}
              onBlur={commitSize}
              onKeyDown={(e) => {
                if (e.key === "Enter") commitSize();
                else if (e.key === "Escape") {
                  setSize(f ? String(f.size) : "");
                  back();
                }
              }}
            />
            <Btn title={t("放大字号")} disabled={off} onClick={() => dx.format("sizeDelta", "1")}>+</Btn>
          </div>
          <div className="dxt-row">
            <Btn title={t("加粗 (Ctrl+B)")} on={f?.bold} disabled={off} onClick={() => dx.format("bold")}><b>B</b></Btn>
            <Btn title={t("斜体 (Ctrl+I)")} on={f?.italic} disabled={off} onClick={() => dx.format("italic")}><i>I</i></Btn>
            <Btn title={t("下划线 (Ctrl+U)")} on={f?.underline} disabled={off} onClick={() => dx.format("underline")}><u>U</u></Btn>
            <label className="dxt-color" title={t("文字颜色")}>
              <span className="dxt-color-a" style={{ borderBottomColor: f?.color ?? "#000" }}>A</span>
              <input type="color" disabled={off} value={f?.color ?? "#000000"} onChange={(e) => { dx.format("color", e.target.value); back(); }} />
            </label>
            <label className="dxt-color" title={t("突出显示")}>
              <span className="dxt-color-a hl" style={{ borderBottomColor: f?.highlight ?? "#ffe44d" }}>✎</span>
              <input type="color" disabled={off} value={f?.highlight ?? "#ffe44d"} onChange={(e) => { dx.format("highlight", e.target.value); back(); }} />
            </label>
            <Btn title={t("清除突出显示")} disabled={off || !f?.highlight} onClick={() => dx.format("highlight", "none")}>⌫</Btn>
          </div>
        </div>
      </Group>
      <span className="dxt-vsep" />
      <Group cap={t("段落")}>
        <div className="dxt-rows">
          <div className="dxt-row">
            {(["left", "center"] as const).map((a) => (
              <Btn key={a} title={{ left: t("左对齐"), center: t("居中") }[a]} on={f?.align === a} disabled={off} onClick={() => dx.format("align", a)}>
                <AlignIcon kind={a} />
              </Btn>
            ))}
          </div>
          <div className="dxt-row">
            {(["right", "justify"] as const).map((a) => (
              <Btn key={a} title={{ right: t("右对齐"), justify: t("两端对齐") }[a]} on={f?.align === a} disabled={off} onClick={() => dx.format("align", a)}>
                <AlignIcon kind={a} />
              </Btn>
            ))}
          </div>
        </div>
      </Group>
      {tables && (
        <>
          <span className="dxt-vsep" />
          <Group cap={t("表格")}>
            <div className="dxt-rows">
              <div className="dxt-row">
                <Btn title={t("在上方插入行")} disabled={!st?.table} onClick={() => dx.table("row_above")}><TableIcon kind="row_above" /></Btn>
                <Btn title={t("在下方插入行")} disabled={!st?.table} onClick={() => dx.table("row_below")}><TableIcon kind="row_below" /></Btn>
                <Btn title={t("在左侧插入列")} disabled={!st?.table} onClick={() => dx.table("col_left")}><TableIcon kind="col_left" /></Btn>
                <Btn title={t("在右侧插入列")} disabled={!st?.table} onClick={() => dx.table("col_right")}><TableIcon kind="col_right" /></Btn>
              </div>
              <div className="dxt-row">
                <Btn title={t("删除所在行")} disabled={!st?.table || st.table.rows < 2} onClick={() => dx.table("delete_row")}><TableIcon kind="delete_row" /></Btn>
                <Btn title={t("删除所在列")} disabled={!st?.table || st.table.cols < 2} onClick={() => dx.table("delete_col")}><TableIcon kind="delete_col" /></Btn>
                <label className="dxt-color" title={t("单元格底色")}>
                  <span className="dxt-color-a hl" style={{ borderBottomColor: "#cfe2ff" }}><FillIcon /></span>
                  <input type="color" disabled={!st?.table} defaultValue="#cfe2ff" onChange={(e) => { dx.table("fill", e.target.value); back(); }} />
                </label>
                <Btn title={t("清除单元格底色")} disabled={!st?.table} onClick={() => dx.table("fill", "none")}><FillIcon none /></Btn>
              </div>
            </div>
          </Group>
        </>
      )}
      {tables && (
        <>
          <span className="dxt-vsep" />
          <Group cap={t("形状")}>
            <div className="dxt-rows">
              <div className="dxt-row">
                <label className="dxt-color" title={t("填充色")}>
                  <span className="dxt-color-a hl" style={{ borderBottomColor: "#cfe2ff" }}><FillIcon /></span>
                  <input type="color" disabled={obj?.kind !== "shape"} defaultValue="#cfe2ff" onChange={(e) => { dx.object("fill", e.target.value); back(); }} />
                </label>
                <Btn title={t("无填充")} disabled={obj?.kind !== "shape"} onClick={() => dx.object("fill", "none")}><FillIcon none /></Btn>
                <label className="dxt-color" title={t("边框颜色")}>
                  <span className="dxt-color-a hl" style={{ borderBottomColor: "#d4380d" }}><Ic d={ICONS.line} /></span>
                  <input type="color" disabled={!lined} defaultValue="#d4380d" onChange={(e) => { dx.object("line", e.target.value); back(); }} />
                </label>
                <Btn title={t("无边框")} disabled={!lined} onClick={() => dx.object("line", "none")}><Ic d={ICONS.line} /></Btn>
                <select className="dxt-font dxt-w" disabled={!lined} defaultValue="" title={t("边框粗细")} onChange={(e) => { if (e.target.value) dx.object("line_width", e.target.value); e.target.value = ""; back(); }}>
                  <option value="">{t("粗细")}</option>
                  {[0.5, 1, 2, 3, 4, 6, 8].map((w) => <option key={w} value={w}>{w} pt</option>)}
                </select>
              </div>
              <div className="dxt-row">
                <Btn title={t("置于顶层")} disabled={!obj} onClick={() => dx.object("front")}><Ic d={ICONS.front} /></Btn>
                <Btn title={t("上移一层")} disabled={!obj} onClick={() => dx.object("forward")}><Ic d={ICONS.forward} /></Btn>
                <Btn title={t("下移一层")} disabled={!obj} onClick={() => dx.object("backward")}><Ic d={ICONS.backward} /></Btn>
                <Btn title={t("置于底层")} disabled={!obj} onClick={() => dx.object("back")}><Ic d={ICONS.back} /></Btn>
                <Btn title={t("复制所选对象")} disabled={!obj} onClick={() => dx.object("duplicate")}><Ic d={ICONS.copy} /></Btn>
                <Btn title={t("删除所选对象")} disabled={!obj} onClick={() => dx.object("delete")}><Ic d={ICONS.trash} /></Btn>
              </div>
            </div>
          </Group>
          <span className="dxt-vsep" />
          <Group cap={t("图片")}>
            <div className="dxt-rows">
              <div className="dxt-row">
                <Btn title={t("插入图片…")} disabled={off} onClick={insertImage}><Ic d={ICONS.image} /></Btn>
                <Btn title={t("替换图片…")} disabled={!pic} onClick={replaceImage}><Ic d={ICONS.replace} /></Btn>
                <Btn title={t("裁剪：拖动图片边缘的控点")} on={dx.cropping && !!pic} disabled={!pic} onClick={() => dx.setCropping(!dx.cropping)}><Ic d={ICONS.crop} /></Btn>
              </div>
              <div className="dxt-row">
                <Btn title={t("向左旋转 90°")} disabled={!obj} onClick={() => turn(-90)}><Ic d={ICONS.left} /></Btn>
                <Btn title={t("向右旋转 90°")} disabled={!obj} onClick={() => turn(90)}><Ic d={ICONS.right} /></Btn>
                {obj?.wrap !== undefined && (
                  <select className="dxt-font dxt-w wide" value={obj.wrap} title={t("文字环绕")} onChange={(e) => { dx.object("wrap", e.target.value); back(); }}>
                    <option value="inline">{t("嵌入型")}</option>
                    <option value="square">{t("四周型")}</option>
                    <option value="tight">{t("紧密型")}</option>
                    <option value="through">{t("穿越型")}</option>
                    <option value="topbottom">{t("上下型")}</option>
                    <option value="behind">{t("衬于文字下方")}</option>
                    <option value="front">{t("浮于文字上方")}</option>
                  </select>
                )}
              </div>
            </div>
          </Group>
        </>
      )}
    </div>
  );
}
