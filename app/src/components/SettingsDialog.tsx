import { useEffect, useMemo, useState } from "react";
import { api, confirmAction, pickKeyFile, pickKeySavePath } from "../api";
import { fmtSize } from "../format";
import { getLang, LANGS, setLang, t } from "../i18n";
import type { FontDir, Source, SourceStats } from "../types";
import { FolderStats, StatsSummary } from "./FolderStats";
import { FolderTypes } from "./FolderTypes";
import { IndexSettings } from "./IndexSettings";
import { ModelSettings } from "./ModelSettings";

export type Tab = "library" | "index" | "fonts" | "models" | "watermark" | "language";

interface Props {
  /** the page to open on */
  initialTab?: Tab;
  sources: Source[];
  scanning: boolean;
  fontDirs: FontDir[];
  onAddSource: () => void;
  onRemoveSource: (s: Source) => void;
  onSetExtensions: (s: Source, extensions: string[]) => Promise<void>;
  onScan: () => void;
  onAddFontDir: () => void;
  onRemoveFontDir: (path: string) => void;
  onClose: () => void;
}

/** Most fonts listed at once; the filter narrows a long list down. */
const SHOWN = 400;

/** The settings window: the folders xms collects documents from, the fonts documents are drawn with, the language. */
export function SettingsDialog(p: Props) {
  const [tab, setTab] = useState<Tab>(p.initialTab ?? "library");
  const [fonts, setFonts] = useState<string[] | null>(null);
  const [filter, setFilter] = useState("");
  const [stats, setStats] = useState<SourceStats[]>([]);
  const [open, setOpen] = useState<number | null>(null);

  useEffect(() => {
    const h = (e: KeyboardEvent) => e.key === "Escape" && p.onClose();
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  }, [p.onClose]);

  // the fonts available now; asked again when the font folders change
  const dirKey = p.fontDirs.map((d) => d.path).join("\n");
  useEffect(() => {
    if (tab !== "fonts") return;
    let live = true;
    setFonts(null);
    api
      .listFonts()
      .then((f) => live && setFonts(f))
      .catch(() => live && setFonts([]));
    return () => {
      live = false;
    };
  }, [tab, dirKey]);

  // what each folder holds: asked again as files are processed, and when the folders change
  const srcKey = p.sources.map((s) => s.id).join(",");
  useEffect(() => {
    if (tab !== "library") return;
    let live = true;
    const load = () =>
      api
        .sourceStats()
        .then((s) => live && setStats(s))
        .catch(() => {});
    load();
    const timer = p.scanning ? window.setInterval(load, 1500) : undefined;
    return () => {
      live = false;
      if (timer) window.clearInterval(timer);
    };
  }, [tab, p.scanning, srcKey]);
  const statsOf = (id: number) => stats.find((s) => s.source_id === id);
  const total = stats.reduce((n, s) => ({ files: n.files + s.files, bytes: n.bytes + s.bytes, pending: n.pending + (s.statuses.find((x) => x.key === "pending")?.files ?? 0), failed: n.failed + (s.statuses.find((x) => x.key === "error")?.files ?? 0) }), { files: 0, bytes: 0, pending: 0, failed: 0 });

  const shown = useMemo(() => {
    if (!fonts) return [];
    const q = filter.trim().toLowerCase();
    return q ? fonts.filter((f) => f.toLowerCase().includes(q)) : fonts;
  }, [fonts, filter]);

  const [keyId, setKeyId] = useState<string | null>(null);
  const [keyNote, setKeyNote] = useState<string | null>(null);
  useEffect(() => {
    if (tab !== "watermark") return;
    api.forensicKeyId().then(setKeyId).catch((e) => setKeyNote(String(e)));
  }, [tab]);
  const exportKey = async () => {
    const out = await pickKeySavePath("xms-app-watermark-key.txt");
    if (!out) return;
    try {
      await api.exportForensicKey(out);
      setKeyNote(t("已导出到 {path}", { path: out }));
    } catch (e) {
      setKeyNote(String(e));
    }
  };
  const importKey = async () => {
    const file = await pickKeyFile();
    if (!file) return;
    if (!(await confirmAction(t("导入后，用当前密钥做的隐形水印将无法再被识别。请先导出当前密钥备份。继续导入吗？")))) return;
    try {
      await api.importForensicKey(file);
      setKeyId(await api.forensicKeyId());
      setKeyNote(t("密钥已导入"));
    } catch (e) {
      setKeyNote(String(e));
    }
  };

  const tabs: [Tab, string][] = [
    ["library", t("文件夹")],
    ["index", t("索引")],
    ["fonts", t("字体")],
    ["models", t("模型")],
    ["watermark", t("水印密钥")],
    ["language", t("语言")],
  ];

  return (
    <div className="viewer-backdrop" onMouseDown={(e) => e.target === e.currentTarget && p.onClose()}>
      <div className="settings" role="dialog" aria-modal="true" aria-label={t("设置")}>
        <div className="viewer-bar">
          <span className="viewer-title">{t("设置")}</span>
          <button className="viewer-close" title={t("关闭")} onClick={p.onClose}>×</button>
        </div>
        <div className="settings-body">
          <nav className="settings-nav">
            {tabs.map(([key, label]) => (
              <button key={key} className={tab === key ? "on" : ""} onClick={() => setTab(key)}>{label}</button>
            ))}
          </nav>

          <div className="settings-page">
            {tab === "library" && (
              <>
                <h3>{t("文件夹")}</h3>
                <p className="hint">{t("xms-app 收集这些文件夹里的文档，供搜索和预览。")}</p>
                {p.sources.length === 0 && <p className="hint">{t("添加一个文件夹，xms-app 会收集其中的文档。")}</p>}
                {p.sources.length > 0 && (
                  <p className="stats-total">
                    {t("共 {n} 个文件", { n: total.files })} · {fmtSize(total.bytes)}
                    {total.pending > 0 && <span className="stat-chip busy">{t("处理中")} {total.pending}</span>}
                    {total.failed > 0 && <span className="stat-chip bad">{t("失败")} {total.failed}</span>}
                  </p>
                )}
                <ul className="sources roomy">
                  {p.sources.map((s) => (
                    <li key={s.id} className="src-block">
                      <div className="src-row" title={s.path}>
                        <button className="twisty" aria-expanded={open === s.id} title={t("详情")} onClick={() => setOpen(open === s.id ? null : s.id)}>{open === s.id ? "▾" : "▸"}</button>
                        <span className="path">{s.path}</span>
                        <button className="icon danger" title={t("移除（不删除文件）")} onClick={() => p.onRemoveSource(s)}>×</button>
                      </div>
                      <StatsSummary stats={statsOf(s.id)} />
                      {open === s.id && <FolderTypes source={s} scanning={p.scanning} onApply={(exts) => p.onSetExtensions(s, exts)} />}
                      {open === s.id && <FolderStats stats={statsOf(s.id)} />}
                    </li>
                  ))}
                </ul>
                <div className="settings-actions">
                  <button onClick={p.onAddSource}>{t("添加文件夹…")}</button>
                  <button className="primary" disabled={p.scanning || p.sources.length === 0} onClick={p.onScan}>
                    {p.scanning ? t("扫描中…") : t("扫描")}
                  </button>
                </div>
              </>
            )}

            {tab === "index" && <IndexSettings />}

            {tab === "fonts" && (
              <>
                <h3>{t("字体文件夹")}</h3>
                <p className="hint">{t("文档用到系统里没有的字体时，可添加存放字体的文件夹（.ttf .otf .ttc）。")}</p>
                <ul className="sources roomy">
                  {p.fontDirs.map((d) => (
                    <li key={d.path} title={d.exists ? d.path : t("{path}（文件夹不存在）", { path: d.path })}>
                      <span className={"path" + (d.exists ? "" : " missing")}>{d.path}</span>
                      <span className="muted">{d.exists ? t("{n} 个字体", { n: d.files }) : "!"}</span>
                      <button className="icon danger" title={t("移除（不删除文件）")} onClick={() => p.onRemoveFontDir(d.path)}>×</button>
                    </li>
                  ))}
                </ul>
                <div className="settings-actions">
                  <button onClick={p.onAddFontDir}>{t("添加字体文件夹…")}</button>
                </div>
                {p.fontDirs.length > 0 && <p className="hint">{t("新添加的字体对之后打开的文档生效；移除后需重启应用。")}</p>}

                <h3>
                  {t("可用字体")}
                  {fonts && <span className="muted"> · {t("{n} 个", { n: fonts.length })}</span>}
                </h3>
                <input
                  className="settings-filter"
                  type="search"
                  value={filter}
                  placeholder={t("按名称筛选")}
                  onChange={(e) => setFilter(e.target.value)}
                />
                {fonts === null ? (
                  <p className="hint">{t("正在读取字体…")}</p>
                ) : (
                  <ul className="font-list">
                    {shown.slice(0, SHOWN).map((f) => (
                      <li key={f}>{f}</li>
                    ))}
                    {shown.length === 0 && <li className="muted">{t("没有匹配的字体")}</li>}
                    {shown.length > SHOWN && <li className="muted">{t("还有 {n} 个，输入名称筛选", { n: shown.length - SHOWN })}</li>}
                  </ul>
                )}
              </>
            )}

            {tab === "models" && <ModelSettings />}

            {tab === "watermark" && (
              <>
                <h3>{t("水印密钥")}</h3>
                <p className="hint">{t("隐形水印由这把密钥生成，也只有用它才能识别。换电脑或重装前请先导出备份；拿到密钥文件的人可以识别并伪造水印，请妥善保管。")}</p>
                <p>{t("当前密钥标识")}: <code>{keyId ?? "…"}</code></p>
                <div className="settings-actions">
                  <button onClick={exportKey}>{t("导出密钥…")}</button>
                  <button onClick={importKey}>{t("导入密钥…")}</button>
                </div>
                {keyNote && <p className="hint" role="status">{keyNote}</p>}
              </>
            )}

            {tab === "language" && (
              <>
                <h3>{t("语言")}</h3>
                <div className="smenu-langs" role="group" aria-label={t("语言")}>
                  {LANGS.map((l) => (
                    <button key={l.code} className={"smenu-lang" + (getLang() === l.code ? " on" : "")} onClick={() => setLang(l.code)}>
                      {l.label}
                    </button>
                  ))}
                </div>
              </>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
