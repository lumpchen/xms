import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import { t } from "../i18n";
import type { Source } from "../types";

/** The file types offered when the folder has no other: what xms knows how to read. */
let offered: string[] | null = null;

/**
 * Which file types a folder collects. Unticking a type leaves it out of this folder only (another folder can still
 * collect it); the files stay on disk, and leave the index at the next scan.
 */
export function FolderTypes({ source, scanning, onApply }: { source: Source; scanning: boolean; onApply: (exts: string[]) => Promise<void> }) {
  const [all, setAll] = useState<string[]>(offered ?? []);
  const [on, setOn] = useState<Set<string>>(() => new Set(source.extensions));
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (offered) return;
    api.defaultExtensions().then((e) => {
      offered = e;
      setAll(e);
    }).catch(() => {});
  }, []);
  // the folder's own list may hold types the defaults do not (set from the command line)
  const types = useMemo(() => [...new Set([...all, ...source.extensions])], [all, source.extensions]);
  const saved = source.extensions.join(",");
  useEffect(() => setOn(new Set(source.extensions)), [saved]);
  const changed = on.size !== source.extensions.length || source.extensions.some((e) => !on.has(e));
  const toggle = (e: string) =>
    setOn((cur) => {
      const n = new Set(cur);
      if (n.has(e)) n.delete(e);
      else n.add(e);
      return n;
    });
  const apply = async () => {
    setBusy(true);
    try {
      await onApply(types.filter((e) => on.has(e)));
    } finally {
      setBusy(false);
    }
  };
  const dropped = source.extensions.filter((e) => !on.has(e));
  return (
    <div className="folder-types">
      <h4>{t("要收集的文件类型")}</h4>
      <div className="type-chips" role="group" aria-label={t("要收集的文件类型")}>
        {types.map((e) => (
          <button key={e} type="button" className={"type-chip" + (on.has(e) ? " on" : "")} aria-pressed={on.has(e)} onClick={() => toggle(e)}>
            .{e}
          </button>
        ))}
      </div>
      <div className="type-actions">
        <button className="primary" disabled={!changed || on.size === 0 || busy || scanning} onClick={apply}>
          {t("应用并重新扫描")}
        </button>
        <button disabled={!changed || busy} onClick={() => setOn(new Set(source.extensions))}>{t("还原")}</button>
        {on.size === 0 && <span className="hint">{t("至少要选一种类型")}</span>}
        {changed && on.size > 0 && dropped.length > 0 && <span className="hint">{t("去掉的类型会从索引里移除，磁盘上的文件不受影响。")}</span>}
      </div>
    </div>
  );
}
