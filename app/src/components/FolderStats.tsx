import { fmtSize } from "../format";
import { t } from "../i18n";
import type { SourceStats } from "../types";

/** The processing states, in the order they are listed. `ok` is what is wanted, the others need a look. */
export const STATUS: [string, () => string, "" | "busy" | "bad" | "warn"][] = [
  ["ok", () => t("已索引"), ""],
  ["pending", () => t("处理中"), "busy"],
  ["error", () => t("失败"), "bad"],
  ["protected", () => t("需要密码"), "warn"],
  ["needs_ocr", () => t("需要 OCR"), "warn"],
  ["ocr_unavailable", () => t("OCR 不可用"), "warn"],
  ["partial", () => t("大文件（部分索引）"), "warn"],
  ["too_large", () => t("文件过大"), "warn"],
  ["unsupported", () => t("不支持"), "warn"],
];

export function count(stats: SourceStats | undefined, status: string): number {
  return stats?.statuses.find((s) => s.key === status)?.files ?? 0;
}

/** One line: how many files, how big, and what is being processed or went wrong. */
export function StatsSummary({ stats }: { stats: SourceStats | undefined }) {
  if (!stats) return null;
  const chips = STATUS.filter(([k]) => k !== "ok" && count(stats, k) > 0);
  return (
    <span className="stats-summary">
      <span>{t("{n} 个文件", { n: stats.files })} · {fmtSize(stats.bytes)}</span>
      {chips.map(([k, label, tone]) => (
        <span key={k} className={"stat-chip " + tone}>{label()} {count(stats, k)}</span>
      ))}
    </span>
  );
}

/** Folder details: files by format, by status, the largest file and the failures. */
export function FolderStats({ stats }: { stats: SourceStats | undefined }) {
  if (!stats) return null;
  if (stats.files === 0) return <p className="hint">{t("这个文件夹里还没有收集到文档。")}</p>;
  const top = Math.max(1, ...stats.formats.map((f) => f.files));
  const known = new Set(STATUS.map(([k]) => k));
  const other = stats.statuses.filter((s) => !known.has(s.key));
  return (
    <div className="folder-stats">
      <div className="stats-grid">
        <div>
          <h4>{t("按格式")}</h4>
          <table className="format-table">
            <tbody>
              {stats.formats.map((f) => (
                <tr key={f.key}>
                  <td className="ext">.{f.key}</td>
                  <td className="bar"><div style={{ width: `${(f.files / top) * 100}%` }} /></td>
                  <td className="num">{f.files}</td>
                  <td className="num muted">{fmtSize(f.bytes)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div>
          <h4>{t("处理状态")}</h4>
          <ul className="status-list">
            {STATUS.filter(([k]) => count(stats, k) > 0).map(([k, label, tone]) => (
              <li key={k} className={tone}>
                <span>{label()}</span>
                <span className="num">{count(stats, k)}</span>
              </li>
            ))}
            {other.map((o) => (
              <li key={o.key}>
                <span>{o.key}</span>
                <span className="num">{o.files}</span>
              </li>
            ))}
          </ul>
          {stats.largest && (
            <p className="hint largest" title={stats.largest.name}>
              {t("最大的文件")}：{stats.largest.name} · {fmtSize(stats.largest.size)}
            </p>
          )}
        </div>
      </div>
      {stats.failed.length > 0 && (
        <div className="failed">
          <h4>
            {t("处理失败的文件")}
            {count(stats, "error") > stats.failed.length && <span className="muted"> · {t("显示最近 {n} 个", { n: stats.failed.length })}</span>}
          </h4>
          <ul>
            {stats.failed.map((f) => (
              <li key={f.id} title={f.error ?? ""}>
                <span className="name">{f.name}</span>
                <span className="muted">{f.error ?? ""}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
