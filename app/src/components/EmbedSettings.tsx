import { useEffect, useRef, useState } from "react";
import { api, confirmAction, onEmbed, onModelDownload, pickModelFile } from "../api";
import { fmtSize } from "../format";
import { t } from "../i18n";
import type { EmbedConfigView, EmbedStatus, ModelInfo } from "../types";

/** Settings → Model: the embedding model, which gives every chunk of document text a vector so that
 *  questions can be matched by meaning and not only by words. */
export function EmbedSettings() {
  const [cfg, setCfg] = useState<EmbedConfigView | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [dir, setDir] = useState("");
  const [status, setStatus] = useState<EmbedStatus | null>(null);
  const [progress, setProgress] = useState<Record<string, { done: number; total: number }>>({});
  const [error, setError] = useState<string | null>(null);
  const live = useRef(true);

  async function refresh() {
    const [c, m, s] = await Promise.all([api.getEmbedConfig(), api.listEmbedModels(), api.embedStatus()]);
    if (!live.current) return;
    setCfg(c);
    setModels(m.models);
    setDir(m.dir);
    setStatus(s);
  }

  useEffect(() => {
    live.current = true;
    refresh().catch((e) => setError(String(e)));
    const dl = onModelDownload((p) => setProgress((s) => (p.id in s ? { ...s, [p.id]: { done: p.done, total: p.total } } : s)));
    const em = onEmbed({
      progress: (done, total) => setStatus((s) => (s ? { ...s, done, total, running: true } : s)),
      finished: (e) => {
        if (e) setError(e);
        api.embedStatus().then((s) => live.current && setStatus(s)).catch(() => {});
      },
    });
    return () => {
      live.current = false;
      dl.then((f) => f());
      em.then((fs) => fs.forEach((f) => f()));
    };
  }, []);

  async function save(next: EmbedConfigView) {
    setError(null);
    try {
      setCfg(await api.setEmbedConfig(next));
      // the job starts again in the background: look again shortly
      setTimeout(() => live.current && refresh().catch(() => {}), 800);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function download(m: ModelInfo) {
    setError(null);
    setProgress((s) => ({ ...s, [m.id]: { done: 0, total: m.size } }));
    try {
      await api.downloadEmbedModel(m.id);
    } catch (e) {
      if (!String(e).includes("已取消")) setError(String(e));
    } finally {
      setProgress((s) => {
        const { [m.id]: _, ...rest } = s;
        return rest;
      });
      refresh().catch(() => {});
    }
  }

  async function remove(m: ModelInfo) {
    if (!m.path || !(await confirmAction(t("删除模型文件 {name}？", { name: m.name })))) return;
    try {
      await api.deleteEmbedModel(m.path);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function choose() {
    const p = await pickModelFile();
    if (p && cfg) await save({ ...cfg, path: p });
  }

  if (!cfg) return error ? <div className="error">{error}</div> : null;
  const pct = status && status.total > 0 ? Math.min(100, (status.done / status.total) * 100) : 0;

  return (
    <>
      <h3>{t("语义检索（向量模型）")}</h3>
      <p className="hint">{t("给文档的每一段文字生成向量后，问答可以按意思而不只是按字面找资料，问法和原文用词不同也能找到。全程在本机完成。")}</p>
      {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
      <label className="check">
        <input type="checkbox" checked={cfg.enabled} onChange={(e) => save({ ...cfg, enabled: e.target.checked })} /> {t("为文档生成向量")}
      </label>
      <p className="hint">{t("模型文件保存在：{dir}", { dir })}</p>
      <ul className="model-list">
        {models.map((m) => {
          const pr = progress[m.id];
          return (
            <li key={m.id} className={m.active ? "active" : ""}>
              <div className="model-main">
                <div className="model-name">{m.name}{m.active && <span className="badge">{t("使用中")}</span>}</div>
                <div className="hint">{m.custom ? m.desc : t(m.desc)} · {fmtSize(m.size)}</div>
                {pr && (
                  <div className="progress" title={`${fmtSize(pr.done)} / ${fmtSize(pr.total)}`}>
                    <div style={{ width: `${Math.min(100, (pr.done / Math.max(1, pr.total)) * 100)}%` }} />
                  </div>
                )}
              </div>
              <div className="model-actions">
                {pr ? (
                  <button onClick={() => api.cancelDownload(m.id)}>{t("取消")}</button>
                ) : m.downloaded ? (
                  <>
                    {!m.active && <button className="primary" onClick={() => save({ ...cfg, path: m.path })}>{t("使用")}</button>}
                    {m.path && (!m.custom || m.path.startsWith(dir)) && <button className="danger" onClick={() => remove(m)}>{t("删除")}</button>}
                  </>
                ) : (
                  <button onClick={() => download(m)}>{t("下载")}</button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      <div className="settings-actions">
        <button onClick={choose}>{t("选择已下载的 .gguf 文件…")}</button>
      </div>
      {status && status.model && (
        <div className="embed-status">
          <div className="hint">
            {status.total === 0
              ? t("还没有可处理的文档内容。")
              : status.done >= status.total
                ? t("向量已全部生成：{done} 段（{model}）", { done: status.done, model: status.model })
                : t("正在生成向量：{done} / {total} 段（{model}）", { done: status.done, total: status.total, model: status.model })}
          </div>
          {status.total > 0 && status.done < status.total && (
            <div className="progress"><div style={{ width: `${pct}%` }} /></div>
          )}
        </div>
      )}
      {cfg.enabled && !status?.model && <p className="hint">{t("下载或选择一个向量模型后开始生成。")}</p>}
    </>
  );
}
