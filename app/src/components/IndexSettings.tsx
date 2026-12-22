import { useEffect, useState } from "react";
import { api } from "../api";
import { t } from "../i18n";
import type { IndexLimits } from "../types";

const MAX_LARGE_FILE_MB = 10240;
const MAX_PARTIAL_PAGES = 10000;
const MAX_OOXML_HEAD_MB = 1024;
const DEFAULTS: IndexLimits = { largeFileMb: 64, partialPages: 30, ooxmlHeadMb: 8 };

/** Settings → Indexing: which files are read whole and how much of a big file is indexed. */
export function IndexSettings() {
  const [large, setLarge] = useState("");
  const [pages, setPages] = useState("");
  const [head, setHead] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  function fill(l: IndexLimits) {
    setLarge(String(l.largeFileMb));
    setPages(String(l.partialPages));
    setHead(String(l.ooxmlHeadMb));
  }

  useEffect(() => {
    let live = true;
    api
      .getIndexLimits()
      .then((l) => {
        if (!live) return;
        fill(l);
        setLoaded(true);
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
    };
  }, []);

  const parse = (s: string): number | null => {
    if (!/^\d+$/.test(s.trim())) return null;
    return Number(s.trim());
  };
  const validInt = (s: string, max: number): number | null => {
    const n = parse(s);
    return n != null && n >= 1 && n <= max ? n : null;
  };

  async function save() {
    setError(null);
    setNote(null);
    const largeFileMb = validInt(large, MAX_LARGE_FILE_MB);
    if (largeFileMb == null) return setError(t("请输入 1 到 {max} 之间的整数。", { max: MAX_LARGE_FILE_MB }));
    const partialPages = validInt(pages, MAX_PARTIAL_PAGES);
    if (partialPages == null) return setError(t("请输入 1 到 {max} 之间的整数。", { max: MAX_PARTIAL_PAGES }));
    const ooxmlHeadMb = validInt(head, MAX_OOXML_HEAD_MB);
    if (ooxmlHeadMb == null) return setError(t("请输入 1 到 {max} 之间的整数。", { max: MAX_OOXML_HEAD_MB }));
    setBusy(true);
    try {
      const saved = await api.setIndexLimits({ largeFileMb, partialPages, ooxmlHeadMb });
      fill(saved);
      setNote(t("索引限制已保存，正在重新扫描受影响的文档。"));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  if (!loaded && !error) return <p className="hint">{t("正在读取…")}</p>;

  return (
    <>
      <h3>{t("扫描与索引限制")}</h3>
      <p className="hint">{t("大于大文件阈值的文档不会被完整读取：只索引前几页（Word/Excel 为正文开头）或仅文件名。")}</p>
      <p className="hint">{t("默认：大文件 64 MB、30 页、Word/Excel 正文 8 MB。")}</p>
      {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
      <label className="field">
        {t("大文件阈值（MB）")}
        <input type="number" min={1} max={MAX_LARGE_FILE_MB} step={1} value={large} disabled={busy} onChange={(e) => setLarge(e.target.value)} />
        <span className="hint">{t("大于此大小的文件不再完整提取，只索引前几页或正文开头。")}</span>
      </label>
      <label className="field">
        {t("大文件索引页数")}
        <input type="number" min={1} max={MAX_PARTIAL_PAGES} step={1} value={pages} disabled={busy} onChange={(e) => setPages(e.target.value)} />
        <span className="hint">{t("PDF / PPT 大文件只索引前多少页的正文。")}</span>
      </label>
      <label className="field">
        {t("Word/Excel 正文大小（MB）")}
        <input type="number" min={1} max={MAX_OOXML_HEAD_MB} step={1} value={head} disabled={busy} onChange={(e) => setHead(e.target.value)} />
        <span className="hint">{t("超大 Word / Excel 文件只读取正文 XML 的前多少 MB。")}</span>
      </label>
      <div className="settings-actions">
        <button className="primary" disabled={busy} onClick={save}>{busy ? t("保存中…") : t("保存并重新扫描")}</button>
        <button
          disabled={busy}
          onClick={() => {
            fill(DEFAULTS);
            setError(null);
            setNote(null);
          }}
        >
          {t("恢复默认值")}
        </button>
      </div>
      {note && <div className="ok-note" role="status">{note}</div>}
    </>
  );
}
