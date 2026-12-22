import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, pngToUrl } from "../api";
import { t } from "../i18n";
import type { Doc, LeakTrace } from "../types";

const KINDS = ["png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff", "pdf"];
const base = (p: string) => p.split(/[\\/]/).pop() ?? p;

/** Finds out who a leaked screenshot or PDF was sent to. */
export function TraceDialog({ onClose, selectedId }: { onClose: () => void; selectedId?: number | null }) {
  const [current, setCurrent] = useState<Doc | null>(null);
  const [file, setFile] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<LeakTrace | null | undefined>(undefined); // undefined: not run yet; null: nothing found
  const [over, setOver] = useState(false);
  const [preview, setPreview] = useState<string | null>(null);

  const run = async (path: string) => {
    setFile(path);
    setPreview(null);
    api.tracePreview(path).then((b) => setPreview(pngToUrl(b))).catch(() => {});
    setBusy(true);
    setError(null);
    setResult(undefined);
    try {
      setResult(await api.traceLeak(path));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  // the file selected in the list, when it is something that can be traced
  useEffect(() => {
    if (selectedId == null) return;
    let live = true;
    api.getDocument(selectedId).then((d) => live && setCurrent(d && KINDS.includes(d.ext.toLowerCase()) ? d : null)).catch(() => {});
    return () => {
      live = false;
    };
  }, [selectedId]);

  const pick = async () => {
    const r = await open({ multiple: false, filters: [{ name: t("图片或 PDF"), extensions: KINDS }] });
    if (typeof r === "string") run(r);
  };

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let off: (() => void) | undefined;
    let live = true;
    getCurrentWebview()
      .onDragDropEvent((e) => {
        const p = e.payload;
        if (p.type === "over") setOver(true);
        else if (p.type === "leave") setOver(false);
        else if (p.type === "drop") {
          setOver(false);
          const f = p.paths.find((x) => KINDS.includes(x.split(".").pop()?.toLowerCase() ?? ""));
          if (f) run(f);
          else setError(t("请拖入图片或 PDF 文件。"));
        }
      })
      .then((u) => (live ? (off = u) : u()));
    return () => {
      live = false;
      off?.();
    };
  }, []);

  // free the picture when it is replaced or the dialog closes
  useEffect(() => () => void (preview && URL.revokeObjectURL(preview)), [preview]);

  const d = result?.delivery;
  return (
    <div className="ac-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="ac-dialog" role="dialog" aria-modal="true" aria-label={t("追查泄漏")} onKeyDown={(e) => e.key === "Escape" && onClose()}>
        <h2>{t("追查泄漏")}</h2>
        <p className="ac-hint">{t("选择或拖入泄漏出来的截图或 PDF，读出里面的隐形水印，查出是发给谁的。")}</p>
        <div className={"trace-drop" + (over ? " over" : "") + (busy ? " busy" : "")}>
          {preview ? (
            <div className={"trace-frame" + (busy ? " scanning" : "")}>
              <img className="trace-preview" src={preview} alt="" draggable={false} />
            </div>
          ) : (
            <div className={"trace-icon" + (busy ? " scanning" : "")} aria-hidden="true">⌕</div>
          )}
          <div className="trace-file">{file ? base(file) : current ? t("当前选中：{name}", { name: current.name }) : t("或把文件拖到这里")}</div>
          <div className="trace-buttons">
            {current && (
              <button type="button" className="primary" onClick={() => run(current.path)} disabled={busy} title={current.path}>
                {t("使用当前选中的文件")}
              </button>
            )}
            <button type="button" onClick={pick} disabled={busy}>{t("选择文件…")}</button>
          </div>
        </div>
        {busy && (
          <div className="trace-status" role="status" aria-live="polite">
            <span className="trace-spinner" aria-hidden="true" />
            <span>{t("正在查找水印…")}</span>
            <span className="ac-hint">{t("大文件或多页 PDF 可能需要几十秒")}</span>
          </div>
        )}
        {error && <p className="pe-error">{error}</p>}
        {result === null && !busy && <p className="pe-error">{t("没有找到水印。可能不是用本资料库加的水印，或图片被裁剪、压缩得太厉害。")}</p>}
        {result && !busy && (
          <div className={"trace-result" + (d ? " found" : " unknown")}>
            {d ? (
              <>
                <div className="trace-label">{t("收件人")}</div>
                <div className="trace-who">{d.recipient}</div>
                <div className="trace-meta">
                  <span>{t("编号 {id}", { id: String(d.id) })}</span>
                  {d.note && <span>{d.note}</span>}
                  <span>{t("原文件：{name}", { name: base(d.document) })}</span>
                  {d.output && <span>{t("发出的副本：{name}", { name: base(d.output) })}</span>}
                </div>
              </>
            ) : (
              <p className="pe-error">{t("读到编号 {id}，但本资料库里没有这条记录。", { id: String(result.detection.id) })}</p>
            )}
            <span className={"trace-badge " + (result.detection.repaired ? "mid" : result.detection.confidence >= 5 ? "high" : "mid")}>
              {result.detection.repaired
                ? t("可信度：一般（读出时纠正过几位）")
                : result.detection.confidence >= 5
                  ? t("可信度：高")
                  : t("可信度：中")}
            </span>
          </div>
        )}
        <div className="ac-actions">
          <button type="button" onClick={onClose}>{t("关闭")}</button>
        </div>
      </div>
    </div>
  );
}
