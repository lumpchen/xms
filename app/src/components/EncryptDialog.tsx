import { useState } from "react";
import { t } from "../i18n";

interface Props {
  busy: boolean;
  error: string | null;
  /** resolves true when the protection was applied (the dialog then closes) */
  onApply: (openPassword: string, ownerPassword: string, allowPrint: boolean, allowCopy: boolean, allowEdit: boolean) => Promise<boolean>;
  onCancel: () => void;
}

/** Password-protect the document: a password to open it, and optionally one that unlocks printing/copying/editing limits. */
export function EncryptDialog({ busy, error, onApply, onCancel }: Props) {
  const [open, setOpen] = useState("");
  const [again, setAgain] = useState("");
  const [owner, setOwner] = useState("");
  const [print, setPrint] = useState(true);
  const [copy, setCopy] = useState(true);
  const [edit, setEdit] = useState(true);
  const restricts = !print || !copy || !edit;
  const mismatch = again.length > 0 && again !== open;
  const problem =
    open === "" && owner === ""
      ? t("请输入打开密码，或权限密码，或两者都输入。")
      : open !== "" && open !== again
        ? t("两次输入的打开密码不一致。")
        : open !== "" && open === owner
          ? t("打开密码和权限密码不能相同。")
          : restricts && owner === ""
            ? t("限制打印、复制或编辑时，需要设置权限密码。")
            : null;
  return (
    <div className="ac-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && onCancel()}>
      <form
        className="ac-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={t("加密 PDF")}
        onSubmit={(e) => {
          e.preventDefault();
          if (busy || problem) return;
          onApply(open, owner, print, copy, edit);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            if (!busy) onCancel();
          }
        }}
      >
        <h2>{t("加密 PDF")}</h2>
        <p className="ac-hint">{t("用 AES-256 加密。设置后请另存为新文件；原文件不会被改动。密码丢失后无法找回。")}</p>
        <label className="ac-field">
          <span>{t("打开密码（打开文件时需要输入）")}</span>
          <input type="password" autoFocus autoComplete="new-password" value={open} onChange={(e) => setOpen(e.target.value)} />
        </label>
        <label className="ac-field">
          <span>{t("再次输入打开密码")}</span>
          <input type="password" autoComplete="new-password" value={again} disabled={open === ""} onChange={(e) => setAgain(e.target.value)} />
        </label>
        {mismatch && <p className="pe-error">{t("两次输入的打开密码不一致。")}</p>}
        <label className="ac-field">
          <span>{t("权限密码（可选，用来解除下面的限制）")}</span>
          <input type="password" autoComplete="new-password" value={owner} onChange={(e) => setOwner(e.target.value)} />
        </label>
        <div className="ac-row">
          <label className="ac-check"><input type="checkbox" checked={print} onChange={(e) => setPrint(e.target.checked)} />{t("允许打印")}</label>
          <label className="ac-check"><input type="checkbox" checked={copy} onChange={(e) => setCopy(e.target.checked)} />{t("允许复制内容")}</label>
          <label className="ac-check"><input type="checkbox" checked={edit} onChange={(e) => setEdit(e.target.checked)} />{t("允许编辑")}</label>
        </div>
        {error && <p className="pe-error">{error}</p>}
        <div className="ac-actions">
          <button type="button" onClick={onCancel} disabled={busy}>{t("取消")}</button>
          <button type="submit" className="primary" disabled={busy || problem !== null} title={problem ?? undefined}>{busy ? t("处理中…") : t("加密")}</button>
        </div>
      </form>
    </div>
  );
}
