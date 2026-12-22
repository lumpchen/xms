import { useEffect, useRef, type RefObject } from "react";
import { t } from "../i18n";

interface Props {
  inputRef?: RefObject<HTMLInputElement | null>;
  query: string;
  onQueryChange: (q: string) => void;
  caseSensitive: boolean;
  onCaseSensitive: (v: boolean) => void;
  count: number;
  /** 0-based current match; -1 when there is none */
  index: number;
  loading?: boolean;
  onPrev: () => void;
  onNext: () => void;
  onClose: () => void;
}

/** The find bar used by every preview popup: input, match counter, previous/next, case toggle, close. */
export function FindBar({ inputRef, query, onQueryChange, caseSensitive, onCaseSensitive, count, index, loading, onPrev, onNext, onClose }: Props) {
  const own = useRef<HTMLInputElement>(null);
  const ref = inputRef ?? own;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.focus();
    el.select();
    // only when the bar first opens
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <div className="findbar" role="search">
      <input
        ref={ref}
        type="text"
        value={query}
        placeholder={t("在文档中查找")}
        aria-label={t("在文档中查找")}
        onChange={(e) => onQueryChange(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            e.stopPropagation();
            if (e.shiftKey) onPrev();
            else onNext();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            onClose();
          }
        }}
      />
      <span className="find-count" role="status">
        {query ? (loading ? "…" : count ? `${index + 1} / ${count}` : t("没有找到“{find}”", { find: query })) : "0 / 0"}
      </span>
      <button disabled={!count} onClick={onPrev} title={t("上一个 (Shift+Enter)")}>↑</button>
      <button disabled={!count} onClick={onNext} title={t("下一个 (Enter)")}>↓</button>
      <button className={"find-case" + (caseSensitive ? " on" : "")} aria-pressed={caseSensitive} onClick={() => onCaseSensitive(!caseSensitive)} title={t("区分大小写")}>Aa</button>
      <button onClick={onClose} title={t("关闭查找 (Esc)")}>×</button>
    </div>
  );
}
