import { useEffect, useRef, useState } from "react";
import { api, confirmAction, onModelDownload, pickModelFile } from "../api";
import { fmtSize } from "../format";
import { EmbedSettings } from "./EmbedSettings";
import { t } from "../i18n";
import type { LlmConfigView, ModelInfo } from "../types";

/** Online services that speak the OpenAI chat protocol. Names and addresses are the providers' own and can be edited. */
const PRESETS: { id: string; name: string; base_url: string; model: string; needsKey: boolean }[] = [
  { id: "openai", name: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini", needsKey: true },
  { id: "deepseek", name: "DeepSeek", base_url: "https://api.deepseek.com", model: "deepseek-chat", needsKey: true },
  { id: "moonshot", name: "Moonshot (Kimi)", base_url: "https://api.moonshot.cn/v1", model: "moonshot-v1-8k", needsKey: true },
  { id: "qwen", name: "Qwen (DashScope)", base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1", model: "qwen-plus", needsKey: true },
  { id: "zhipu", name: "Zhipu GLM", base_url: "https://open.bigmodel.cn/api/paas/v4", model: "glm-4-flash", needsKey: true },
  { id: "openrouter", name: "OpenRouter", base_url: "https://openrouter.ai/api/v1", model: "openai/gpt-4o-mini", needsKey: true },
  { id: "ollama", name: "Ollama (localhost)", base_url: "http://localhost:11434/v1", model: "qwen2.5:3b", needsKey: false },
  { id: "custom", name: "", base_url: "", model: "", needsKey: false },
];

/** Settings → Model: which model answers questions about the documents, a local one or an online API. */
export function ModelSettings() {
  const [sub, setSub] = useState<"local" | "api" | "embed" | null>(null);
  const [cfg, setCfg] = useState<LlmConfigView | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [dir, setDir] = useState("");
  const [progress, setProgress] = useState<Record<string, { done: number; total: number }>>({});
  const [error, setError] = useState<string | null>(null);
  // the online form
  const [provider, setProvider] = useState("custom");
  const [baseUrl, setBaseUrl] = useState("");
  const [model, setModel] = useState("");
  const [key, setKey] = useState("");
  const [hf, setHf] = useState("");
  const [test, setTest] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState<"test" | "save" | null>(null);
  const live = useRef(true);

  async function refresh() {
    const [c, m] = await Promise.all([api.getLlmConfig(), api.listModels()]);
    if (!live.current) return;
    setCfg(c);
    setModels(m.models);
    setDir(m.dir);
    return c;
  }

  useEffect(() => {
    live.current = true;
    refresh()
      .then((c) => {
        if (!c) return;
        setProvider(c.api.provider || "custom");
        setBaseUrl(c.api.base_url);
        setModel(c.api.model);
        setHf(c.hf_endpoint);
      })
      .catch((e) => setError(String(e)));
    const un = onModelDownload((p) => setProgress((s) => ({ ...s, [p.id]: { done: p.done, total: p.total } })));
    return () => {
      live.current = false;
      un.then((f) => f());
    };
  }, []);

  const input = (over: Partial<{ mode: "local" | "api"; local_path: string | null; hf_endpoint: string }> = {}) => ({
    mode: over.mode ?? cfg?.mode ?? "local",
    local_path: over.local_path === undefined ? (cfg?.local_path ?? null) : over.local_path,
    api: { provider, base_url: baseUrl, model },
    hf_endpoint: over.hf_endpoint ?? hf,
  });

  async function save(over: Parameters<typeof input>[0] = {}, withKey = false) {
    setError(null);
    try {
      const next = await api.setLlmConfig({ ...input(over), api: { ...input(over).api, key: withKey ? key : undefined } });
      setCfg(next);
      if (withKey) setKey("");
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function download(m: ModelInfo) {
    setError(null);
    setProgress((s) => ({ ...s, [m.id]: { done: 0, total: m.size } }));
    try {
      await api.setLlmConfig(input()); // keeps the hosting address typed above
      await api.downloadModel(m.id);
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
      await api.deleteModel(m.path);
      await refresh();
    } catch (e) {
      setError(String(e));
    }
  }

  async function choose() {
    const p = await pickModelFile();
    if (p) await save({ mode: "local", local_path: p });
  }

  function pickProvider(id: string) {
    setProvider(id);
    const p = PRESETS.find((x) => x.id === id);
    if (p && id !== "custom") {
      setBaseUrl(p.base_url);
      setModel(p.model);
    }
    setTest(null);
  }

  async function runTest() {
    setBusy("test");
    setTest(null);
    try {
      const r = await api.testApi({ provider, base_url: baseUrl, model, key: key || undefined });
      setTest({ ok: true, text: t("连接成功，模型回复：{r}", { r: r || "…" }) });
    } catch (e) {
      setTest({ ok: false, text: String(e) });
    } finally {
      setBusy(null);
    }
  }

  if (!cfg) return error ? <div className="error">{error}</div> : null;
  const preset = PRESETS.find((p) => p.id === provider);
  const apiReady = baseUrl.trim() && model.trim();
  const host = (() => {
    try {
      return new URL(baseUrl).host;
    } catch {
      return baseUrl;
    }
  })();

  // the page opens on the tab of the mode in use
  const shown = sub ?? (cfg.mode === "api" ? "api" : "local");

  return (
    <>
      <h3>{t("回答问题用的模型")}</h3>
      <p className="hint">{t("“问答”会先在你的文档里找出相关片段，再交给下面选中的模型作答。")}</p>
      {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
      <div className="mode-switch">
        <label>
          <input type="radio" checked={cfg.mode === "local"} onChange={() => save({ mode: "local" })} /> {t("本地模型（完全离线）")}
        </label>
        <label>
          <input type="radio" checked={cfg.mode === "api"} onChange={() => save({ mode: "api" })} /> {t("在线接口")}
        </label>
      </div>

      <div className="sub-tabs" role="tablist">
        {(
          [
            ["local", t("本地模型")],
            ["api", t("在线接口")],
            ["embed", t("语义检索")],
          ] as const
        ).map(([k, label]) => (
          <button key={k} role="tab" aria-selected={shown === k} className={shown === k ? "on" : ""} onClick={() => setSub(k)}>
            {label}
          </button>
        ))}
      </div>

      {shown === "local" && (
        <>
      <h3>{t("本地模型")}</h3>
      <p className="hint">{t("模型文件保存在：{dir}", { dir })}</p>
      <ul className="model-list">
        {models.map((m) => {
          const pr = progress[m.id];
          return (
            <li key={m.id} className={m.active && cfg.mode === "local" ? "active" : ""}>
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
                    {!(m.active && cfg.mode === "local") && <button className="primary" onClick={() => save({ mode: "local", local_path: m.path })}>{t("使用")}</button>}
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
      <label className="field">
        <span>{t("下载地址（连不上时会自动改用镜像站）")}</span>
        <select
          value={hf === "https://huggingface.co" || hf === "https://hf-mirror.com" ? hf : "custom"}
          onChange={(e) => {
            if (e.target.value !== "custom") {
              setHf(e.target.value);
              save({ hf_endpoint: e.target.value });
            }
          }}
        >
          <option value="https://huggingface.co">{t("官方 huggingface.co")}</option>
          <option value="https://hf-mirror.com">{t("国内镜像 hf-mirror.com")}</option>
          <option value="custom">{t("自定义")}</option>
        </select>
        <input value={hf} onChange={(e) => setHf(e.target.value)} onBlur={() => save()} spellCheck={false} />
      </label>

        </>
      )}

      {shown === "api" && (
        <>
      <h3>{t("在线接口")}</h3>
      <p className="warn">{t("使用在线接口时，你的问题和检索到的文档片段会发送到对方服务器。涉及机密文档请用本地模型。")}</p>
      <label className="field">
        <span>{t("服务商")}</span>
        <select value={provider} onChange={(e) => pickProvider(e.target.value)}>
          {PRESETS.map((p) => (
            <option key={p.id} value={p.id}>{p.id === "custom" ? t("自定义（兼容 OpenAI 接口）") : p.name}</option>
          ))}
        </select>
      </label>
      <label className="field">
        <span>{t("接口地址")}</span>
        <input value={baseUrl} onChange={(e) => { setBaseUrl(e.target.value); setTest(null); }} placeholder="https://api.example.com/v1" spellCheck={false} />
      </label>
      <label className="field">
        <span>{t("模型名")}</span>
        <input value={model} onChange={(e) => { setModel(e.target.value); setTest(null); }} placeholder="deepseek-chat" spellCheck={false} />
      </label>
      <label className="field">
        <span>API Key</span>
        <input
          type="password"
          value={key}
          onChange={(e) => { setKey(e.target.value); setTest(null); }}
          placeholder={cfg.api.has_key ? t("已保存（留空保持不变）") : preset?.needsKey === false ? t("本地服务可留空") : ""}
          autoComplete="off"
          spellCheck={false}
        />
      </label>
      <p className="hint">{t("Key 保存在本机的资料库里，只会发给上面的接口地址。")}</p>
      {test && <div className={test.ok ? "ok-note" : "error"}>{test.text}</div>}
      <div className="settings-actions">
        <button disabled={!apiReady || busy !== null} onClick={runTest}>{busy === "test" ? t("测试中…") : t("测试连接")}</button>
        <button className="primary" disabled={!apiReady || busy !== null} onClick={() => save({ mode: "api" }, true)}>{t("保存并使用")}</button>
      </div>
      {cfg.mode === "api" && cfg.api.base_url && <p className="hint">{t("当前使用：{model} · {host}", { model: cfg.api.model, host })}</p>}

        </>
      )}

      {shown === "embed" && <EmbedSettings />}
    </>
  );
}
