import { t } from "../i18n";
import { STATUS } from "./FolderStats";
import type { ScanReport, Source, Tag } from "../types";

export const EXT_FILTERS = ["pdf", "docx", "xlsx", "pptx", "txt", "md", "png", "jpg"];

const views = (): [string | null, string][] => [
  [null, t("全部文件")],
  ["added", t("最近添加")],
  ["accessed", t("最近访问")],
  ["duplicates", t("重复文件")],
];

interface Props {
  total: number;
  /** documents per processing state, most first */
  statuses: [string, number][];
  /** documents per format (extension), most first */
  formats: [string, number][];
  sources: Source[];
  tags: Tag[];
  activeTags: string[];
  ext: string | null;
  scope: string | null;
  onScope: (scope: string | null) => void;
  scanning: boolean;
  progress: ScanReport | null;
  indexing: { done: number; total: number } | null;
  scanNote: string | null;
  onOpenSettings: () => void;
  onOpenTrace: () => void;
  onToggleTag: (name: string) => void;
  onExt: (ext: string | null) => void;
}

/** The formats present, with their counts; with nothing indexed yet, the usual ones; the chosen one always. */
function typeChips(formats: [string, number][], chosen: string | null): [string, number][] {
  const list = formats.length > 0 ? [...formats] : EXT_FILTERS.map((e): [string, number] => [e, 0]);
  if (chosen && !list.some(([e]) => e === chosen)) list.push([chosen, 0]);
  return list;
}

export function Sidebar(p: Props) {
  const done = p.progress ? p.progress.added + p.progress.updated + p.progress.unchanged : 0;
  return (
    <aside className="sidebar">
      <div className="brand">
        xms-app <span className="muted">{t("{n} 个文件", { n: p.total })}</span>
      </div>

      <section>
        <ul className="views">
          {views().map(([key, label]) => (
            <li key={label}>
              <button className={"view-row" + (p.scope === key ? " on" : "")} onClick={() => p.onScope(key)}>
                {label}
              </button>
            </li>
          ))}
        </ul>
      </section>

      <section>
        <header><h2>{t("状态")}</h2></header>
        <div className="chips status-chips">
          {STATUS.filter(([k]) => p.statuses.some(([s, n]) => s === k && n > 0)).map(([k, label, tone]) => {
            const n = p.statuses.find(([s]) => s === k)?.[1] ?? 0;
            const key = "status:" + k;
            return (
              <button key={k} className={"stat-chip " + (tone || "ok") + (p.scope === key ? " on" : "")} aria-pressed={p.scope === key} title={t("在文件列表中显示这些文档")} onClick={() => p.onScope(p.scope === key ? null : key)}>
                {label()} {n}
              </button>
            );
          })}
        </div>
      </section>

      <section>
        <header><h2>{t("类型")}</h2></header>
        <div className="chips">
          {typeChips(p.formats, p.ext).map(([e, n]) => (
            <button key={e} className={"chip" + (p.ext === e ? " on" : "") + (n === 0 ? " is-empty" : "")} onClick={() => p.onExt(p.ext === e ? null : e)}>
              {e}
              {n > 0 && <span className="chip-count">{n}</span>}
            </button>
          ))}
        </div>
      </section>

      <section className="grow">
        <header><h2>{t("标签")}</h2></header>
        {p.tags.length === 0 && <p className="hint">{t("还没有标签。选中文档后可在右侧添加。")}</p>}
        <ul className="tags">
          {p.tags.map((t) => (
            <li key={t.id}>
              <button className={"tag-row" + (p.activeTags.includes(t.name) ? " on" : "")} onClick={() => p.onToggleTag(t.name)}>
                <span>{t.name}</span>
                <span className="muted">{t.count}</span>
              </button>
            </li>
          ))}
        </ul>
      </section>

      <footer className="side-foot">
        {p.scanning && !p.indexing && <p className="hint">{t("扫描中，已发现 {n} 个文件", { n: done })}</p>}
        {p.scanning && p.indexing && (
          <p className="hint">{t("正在提取内容 {done} / {total}（此时已可按文件名搜索）", { done: p.indexing.done, total: p.indexing.total })}</p>
        )}
        {!p.scanning && p.scanNote && <p className="hint">{p.scanNote}</p>}
        <button className="smenu-btn" onClick={p.onOpenTrace}>
          <span className="smenu-ico">◌</span>
          <span className="grow-text">{t("追查泄漏")}</span>
        </button>
        <button className="smenu-btn" onClick={p.onOpenSettings}>
          <span className="smenu-ico">⚙</span>
          <span className="grow-text">{t("设置")}</span>
        </button>
      </footer>
    </aside>
  );
}
