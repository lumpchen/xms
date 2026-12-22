import { useState } from "react";
import { t } from "../i18n";
import type { BatchResult } from "../types";

interface Props {
  busy: boolean;
  error: string | null;
  /** resolves true when the watermark was added (the dialog then closes) */
  onApply: (recipient: string, note: string, strength: number) => Promise<boolean>;
  /** one file per recipient; resolves what was made (null when it failed) */
  onBatch: (recipients: string[], note: string, strength: number) => Promise<BatchResult | null>;
  onCancel: () => void;
}

/** The invisible watermark: one traceable copy per recipient. */
export function ForensicDialog({ busy, error, onApply, onBatch, onCancel }: Props) {
  const [batch, setBatch] = useState(false);
  const [names, setNames] = useState("");
  const [done, setDone] = useState<BatchResult | null>(null);
  const [recipient, setRecipient] = useState("");
  const [note, setNote] = useState("");
  const [strength, setStrength] = useState("1.4");
  const list = names.split(/\r?\n/).map((x) => x.trim()).filter(Boolean);
  const ok = batch ? list.length > 0 : recipient.trim().length > 0;
  return (
    <div className="ac-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && onCancel()}>
      <form
        className="ac-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={t("隐形水印")}
        onSubmit={(e) => {
          e.preventDefault();
          if (busy || !ok) return;
          const level = Math.min(6, Math.max(0.8, Number(strength) || 1.4));
          if (batch) onBatch(list, note.trim(), level).then((r) => r?.folder != null && setDone(r));
          else onApply(recipient.trim(), note.trim(), level);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            if (!busy) onCancel();
          }
        }}
      >
        <h2>{t("隐形水印")}</h2>
        <p className="ac-hint">
          {t("在每页加上肉眼几乎看不见的纹理，里面藏着本次发送的编号。文件泄漏后，即使只有一张截图，也能查出是发给谁的。保存后再发给对应的收件人。")}
        </p>
        <div className="ac-row">
          <label className="ac-check"><input type="radio" checked={!batch} onChange={() => setBatch(false)} />{t("加到当前文档")}</label>
          <label className="ac-check"><input type="radio" checked={batch} onChange={() => setBatch(true)} />{t("批量：每人一个文件")}</label>
        </div>
        {batch ? (
          <label className="ac-field">
            <span>{t("收件人（每行一位）")}</span>
            <textarea rows={5} value={names} autoFocus placeholder={t("姓名或邮箱")} onChange={(e) => setNames(e.target.value)} />
          </label>
        ) : (
          <label className="ac-field">
            <span>{t("收件人")}</span>
            <input value={recipient} autoFocus placeholder={t("姓名或邮箱")} onChange={(e) => setRecipient(e.target.value)} />
          </label>
        )}
        <label className="ac-field">
          <span>{t("备注（可选）")}</span>
          <input value={note} onChange={(e) => setNote(e.target.value)} />
        </label>
        <label className="ac-field">
          <span>{t("强度（0.8–6，越大越耐压缩，也越容易看出）")}</span>
          <input type="number" min={0.8} max={6} step={0.1} value={strength} onChange={(e) => setStrength(e.target.value)} />
        </label>
        {error && <p className="pe-error">{error}</p>}
        {done && (
          <div className="trace-result">
            <p>{t("已在 {folder} 生成 {n} 个文件。", { folder: done.folder ?? "", n: String(done.made.length) })}</p>
            {done.made.map((d) => (
              <p key={d.id} className="ac-hint">{d.recipient} · {t("编号 {id}", { id: String(d.id) })}</p>
            ))}
            {done.failed.map(([who, why]) => (
              <p key={who} className="pe-error">{who}: {why}</p>
            ))}
          </div>
        )}
        <div className="ac-actions">
          <button type="button" onClick={onCancel} disabled={busy}>{done ? t("关闭") : t("取消")}</button>
          <button type="submit" className="primary" disabled={busy || !ok}>{busy ? t("处理中…") : batch ? t("选择文件夹并生成") : t("添加")}</button>
        </div>
      </form>
    </div>
  );
}
