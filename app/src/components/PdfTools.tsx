import type { ReactNode } from "react";
import { t } from "../i18n";
import { ADD_KIND_LABEL, type AddKind } from "./AddContentDialog";

interface Props {
  /** nothing can be done yet (session opening) or while an operation runs */
  disabled: boolean;
  /** page operations have pages to act on */
  hasTarget: boolean;
  /** the page grid is shown, so pages can also be moved */
  organizing: boolean;
  /** text and pictures on the page can be picked and changed */
  editing: boolean;
  onToggleEdit: () => void;
  /** what page operations act on, in words ("当前页" or "所选 3 页") */
  scope: string;
  onRotate: (degrees: number) => void;
  onRemove: () => void;
  onInsertBlank: () => void;
  onInsertPdf: () => void;
  onExtract: () => void;
  onToggleOrganize: () => void;
  onMove: (where: "first" | "earlier" | "later" | "last") => void;
  onAdd: (kind: AddKind) => void;
  /** the invisible watermark that identifies the recipient of this copy */
  onForensic: () => void;
  /** password-protect the document */
  onProtect: () => void;
}

function Tool({ icon, label, hint, disabled, active, onClick, children }: {
  icon: string;
  label: string;
  hint?: string;
  disabled?: boolean;
  active?: boolean;
  onClick?: () => void;
  children?: ReactNode;
}) {
  return (
    <div className={"pt-tool" + (active ? " active" : "")}>
      <button className="pt-main" disabled={disabled} onClick={onClick} title={hint}>
        <span className="pt-icon" aria-hidden>{icon}</span>
        <span className="pt-label">{label}</span>
      </button>
      {children}
    </div>
  );
}

const ADD_ICON: Record<AddKind, string> = { text: "T", image: "▣", headerFooter: "H", watermark: "◈", background: "◐", bates: "#" };

/** PDF editing tools, grouped like the page editors users know: Modify page, Add content. */
export function PdfTools(p: Props) {
  const page = p.disabled || !p.hasTarget;
  return (
    <aside className="pt" aria-label={t("编辑工具")}>
      <h3>{t("修改页面")}</h3>
      <Tool icon="✎" label={t("编辑文字和图片")} hint={t("在页面上点选文字或图片：拖动移动，双击改字")} disabled={p.disabled || p.organizing} active={p.editing} onClick={p.onToggleEdit} />
      <Tool icon="↻" label={t("旋转页面")} hint={t("旋转{scope}", { scope: p.scope })} disabled={page}>
        <span className="pt-pair">
          <button disabled={page} onClick={() => p.onRotate(-90)} title={t("逆时针 90°")}>↶</button>
          <button disabled={page} onClick={() => p.onRotate(90)} title={t("顺时针 90°")}>↷</button>
        </span>
      </Tool>
      <Tool icon="⊕" label={t("插入页面")} hint={t("在当前位置之后插入")} disabled={p.disabled}>
        <span className="pt-pair">
          <button disabled={p.disabled} onClick={p.onInsertBlank} title={t("插入空白页")}>{t("空白")}</button>
          <button disabled={p.disabled} onClick={p.onInsertPdf} title={t("插入另一个 PDF 的页面")}>PDF…</button>
        </span>
      </Tool>
      <Tool icon="🗑" label={t("删除页面")} hint={t("删除{scope}", { scope: p.scope })} disabled={page} onClick={p.onRemove} />
      <Tool icon="⇱" label={t("提取页面")} hint={t("把{scope}另存为新 PDF", { scope: p.scope })} disabled={page} onClick={p.onExtract} />
      <Tool icon="▦" label={t("整理页面")} hint={t("用缩略图选择页面、拖动调整顺序")} disabled={p.disabled} active={p.organizing} onClick={p.onToggleOrganize} />
      {p.organizing && (
        <div className="pt-move" role="group" aria-label={t("移动所选页面")}>
          <button disabled={page} onClick={() => p.onMove("first")} title={t("移到最前")}>⇤</button>
          <button disabled={page} onClick={() => p.onMove("earlier")} title={t("前移一位 (Alt+←)")}>←</button>
          <button disabled={page} onClick={() => p.onMove("later")} title={t("后移一位 (Alt+→)")}>→</button>
          <button disabled={page} onClick={() => p.onMove("last")} title={t("移到最后")}>⇥</button>
        </div>
      )}

      <h3>{t("添加内容")}</h3>
      {(Object.keys(ADD_KIND_LABEL) as AddKind[]).map((k) => (
        <Tool key={k} icon={ADD_ICON[k]} label={ADD_KIND_LABEL[k]} disabled={p.disabled} onClick={() => p.onAdd(k)} />
      ))}
      <Tool icon="◌" label={t("隐形水印")} hint={t("给每位收件人一份看不出区别、但可追溯的副本")} disabled={p.disabled} onClick={p.onForensic} />
      <Tool icon="🔒" label={t("加密 PDF")} hint={t("设置打开密码和权限，另存为新文件")} disabled={p.disabled} onClick={p.onProtect} />
      <Tool icon="⛓" label={t("链接")} hint={t("即将推出")} disabled />
    </aside>
  );
}
