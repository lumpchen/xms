import { useEffect, useState } from "react";
import { t } from "../i18n";

interface Props {
  path: string;
  /** every type that can be chosen, offered in this order */
  types: string[];
  /** the types ticked when the dialog opens */
  initial: string[];
  onConfirm: (exts: string[]) => Promise<void>;
  onCancel: () => void;
}

/**
 * Shown after picking a folder, before the folder is added: the user picks which file types to collect, then the
 * scan starts. Cancelling leaves the library untouched.
 */
export function SourceTypesDialog({ path, types, initial, onConfirm, onCancel }: Props) {
  const [on, setOn] = useState<Set<string>>(() => new Set(initial));
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    // capture so SettingsDialog's Escape handler does not close the settings window underneath
    const h = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopImmediatePropagation();
      if (!busy) onCancel();
    };
    window.addEventListener("keydown", h, true);
    return () => window.removeEventListener("keydown", h, true);
  }, [busy, onCancel]);

  const toggle = (e: string) =>
    setOn((cur) => {
      const n = new Set(cur);
      if (n.has(e)) n.delete(e);
      else n.add(e);
      return n;
    });

  const confirm = async () => {
    setBusy(true);
    setErr(null);
    try {
      await onConfirm(types.filter((e) => on.has(e)));
    } catch (e) {
      setErr(String(e));
      setBusy(false);
    }
  };

  return (
    <div className="ac-backdrop" onMouseDown={(e) => e.target === e.currentTarget && !busy && onCancel()}>
      <div className="ac-dialog source-types-dialog" role="dialog" aria-modal="true" aria-label={t("选择要扫描的文件类型")}>
        <h2>{t("选择要扫描的文件类型")}</h2>
        <p className="ac-hint source-types-path" title={path}>{path}</p>
        <div className="type-chips" role="group" aria-label={t("要收集的文件类型")}>
          {types.map((e) => (
            <button key={e} type="button" className={"type-chip" + (on.has(e) ? " on" : "")} aria-pressed={on.has(e)} disabled={busy} onClick={() => toggle(e)}>
              .{e}
            </button>
          ))}
        </div>
        <div className="source-types-tools">
          <button type="button" className="link" disabled={busy} onClick={() => setOn(new Set(types))}>{t("全选")}</button>
          <button type="button" className="link" disabled={busy} onClick={() => setOn(new Set())}>{t("全不选")}</button>
          <span className="muted">{t("已选 {n} / {total} 种", { n: on.size, total: types.length })}</span>
        </div>
        {on.size === 0 && <p className="hint">{t("至少要选一种类型")}</p>}
        {err && <p className="source-types-error" role="alert">{err}</p>}
        <div className="ac-actions">
          <button type="button" disabled={busy} onClick={onCancel}>{t("取消")}</button>
          <button type="button" className="primary" disabled={on.size === 0 || busy} onClick={confirm}>
            {busy ? t("正在添加…") : t("开始扫描")}
          </button>
        </div>
      </div>
    </div>
  );
}
