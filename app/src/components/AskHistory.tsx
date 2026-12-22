import { useEffect, useState } from "react";
import { api, confirmAction } from "../api";
import { fmtMetaDate } from "../format";
import { t } from "../i18n";
import type { AskEntry } from "../types";

/** The questions asked before, searchable by question or answer; picking one shows it again as it was answered. */
export function AskHistory({ onPick, onBack }: { onPick: (e: AskEntry) => void; onBack: () => void }) {
  const [filter, setFilter] = useState("");
  const [items, setItems] = useState<AskEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      api
        .askHistory(filter, 200)
        .then((r) => live && setItems(r))
        .catch((e) => live && setError(String(e)));
    }, filter ? 150 : 0);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [filter]);

  async function remove(id: number) {
    try {
      await api.askHistoryDelete(id);
      setItems((l) => l && l.filter((x) => x.id !== id));
    } catch (e) {
      setError(String(e));
    }
  }

  async function clear() {
    if (!(await confirmAction(t("清空全部提问历史？")))) return;
    try {
      await api.askHistoryClear();
      setItems([]);
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <div className="ask-history">
      <div className="ask-history-bar">
        <button onClick={onBack}>‹ {t("返回")}</button>
        <input autoFocus type="search" value={filter} placeholder={t("搜索提问和回答")} onChange={(e) => setFilter(e.target.value)} />
        <button disabled={!items || items.length === 0} onClick={clear}>{t("清空")}</button>
      </div>
      {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
      {items && items.length === 0 && <p className="hint">{filter ? t("没有符合的历史提问。") : t("还没有提问记录。回答完成后会自动保存在这里。")}</p>}
      <ul>
        {(items ?? []).map((e) => (
          <li key={e.id}>
            <button className="ask-history-item" onClick={() => onPick(e)}>
              <div className="ah-q">{e.question}</div>
              <div className="ah-a">{e.answer}</div>
              <div className="ah-meta">{fmtMetaDate(new Date(e.created_at * 1000).toISOString())}{e.backend === "api" ? ` · ${t("在线接口")}` : ""}</div>
            </button>
            <button className="ah-del" title={t("删除这条记录")} aria-label={t("删除这条记录")} onClick={() => remove(e.id)}>×</button>
          </li>
        ))}
      </ul>
    </div>
  );
}
