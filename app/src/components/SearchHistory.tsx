import { useEffect, useState } from "react";
import { api } from "../api";
import { t } from "../i18n";

/** The recent searches that match what is being typed, under the search box. Picking one runs it again. */
export function SearchHistory({ query, onPick }: { query: string; onPick: (q: string) => void }) {
  const [items, setItems] = useState<string[]>([]);
  const [tick, setTick] = useState(0);

  useEffect(() => {
    let live = true;
    const timer = setTimeout(() => {
      api.searchHistory(query, 8).then((r) => live && setItems(r)).catch(() => {});
    }, 80);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [query, tick]);

  // what is typed already is not a suggestion
  const list = items.filter((q) => q !== query.trim());
  if (list.length === 0) return null;
  return (
    <div className="search-history" role="listbox" aria-label={t("最近搜索")}>
      <div className="sh-head">
        <span>{t("最近搜索")}</span>
        <button
          // mouse down, not click: the search box must not lose focus (and close this list) first
          onMouseDown={(e) => {
            e.preventDefault();
            api.searchHistoryClear().then(() => setTick((n) => n + 1)).catch(() => {});
          }}
        >
          {t("清除")}
        </button>
      </div>
      {list.map((q) => (
        <div key={q} className="sh-item" role="option" aria-selected={false}>
          <button
            className="sh-q"
            onMouseDown={(e) => {
              e.preventDefault();
              onPick(q);
            }}
          >
            {q}
          </button>
          <button
            className="sh-del"
            title={t("删除这条记录")}
            aria-label={t("删除这条记录")}
            onMouseDown={(e) => {
              e.preventDefault();
              api.searchHistoryDelete(q).then(() => setTick((n) => n + 1)).catch(() => {});
            }}
          >
            ×
          </button>
        </div>
      ))}
    </div>
  );
}
