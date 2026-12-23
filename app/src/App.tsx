import { SearchHistory } from "./components/SearchHistory";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, confirmAction, onScan, pickFolder } from "./api";
import { t, useLang } from "./i18n";
import { DetailPane } from "./components/DetailPane";
import { AskDialog } from "./components/AskDialog";
import { SettingsDialog, type Tab as SettingsTab } from "./components/SettingsDialog";
import { ResultList, type ViewMode } from "./components/ResultList";
import { TraceDialog } from "./components/TraceDialog";
import { SourceTypesDialog } from "./components/SourceTypesDialog";
import { Sidebar } from "./components/Sidebar";
import type { FontDir, ScanReport, SearchHit, Source, Tag } from "./types";
import "./styles.css";

const PAGE = 50;

export type SortKey = "relevance" | "name" | "size" | "mtime" | "type" | "added";
/** the direction a column starts in when first picked: names A→Z, everything else biggest / newest first */
const firstDesc = (k: SortKey) => k !== "name" && k !== "type";

function savedSort(): { key: SortKey; desc: boolean } {
  try {
    const v = JSON.parse(localStorage.getItem("xms.sort") ?? "");
    if (["relevance", "name", "size", "mtime", "type", "added"].includes(v.key)) return { key: v.key, desc: !!v.desc };
  } catch {}
  return { key: "relevance", desc: false };
}

export default function App() {
  useLang(); // re-render the whole tree when the language changes
  const [sources, setSources] = useState<Source[]>([]);
  const [tags, setTags] = useState<Tag[]>([]);
  const [fontDirs, setFontDirs] = useState<FontDir[]>([]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [traceOpen, setTraceOpen] = useState(false);
  const [askOpen, setAskOpen] = useState(false);
  // the Q&A panel keeps its conversation once opened, so it stays mounted (hidden) when you go back to the results
  const [askSeen, setAskSeen] = useState(false);
  // in Q&A mode the search box takes the question; Enter sends it
  const [question, setQuestion] = useState("");
  const [askTick, setAskTick] = useState(0);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("library");
  /** a folder picked in settings, waiting for the user to choose file types before it is added and scanned */
  const [pendingSource, setPendingSource] = useState<{ path: string; types: string[]; initial: string[] } | null>(null);
  // a page picked from an answer's sources, shown instead of the search hit's page
  const [jump, setJump] = useState<{ id: number; page: number } | null>(null);
  const [total, setTotal] = useState(0);
  /** documents per processing state */
  const [statuses, setStatuses] = useState<[string, number][]>([]);
  const [formats, setFormats] = useState<[string, number][]>([]);

  const [query, setQuery] = useState("");
  const [searchFocused, setSearchFocused] = useState(false);
  const [ext, setExt] = useState<string | null>(null);
  const [scope, setScope] = useState<string | null>(null);
  const [activeTags, setActiveTags] = useState<string[]>([]);
  const [sort, setSort] = useState(savedSort);
  const [view, setView] = useState<ViewMode>(() => {
    const v = localStorage.getItem("xms.view");
    return v === "list" || v === "compact" ? v : "gallery";
  });
  const [hits, setHits] = useState<SearchHit[]>([]);
  const [hasMore, setHasMore] = useState(false);
  const [loading, setLoading] = useState(false);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  /** documents ticked for a group action; empty when only `selectedId` is chosen */
  const [checked, setChecked] = useState<Set<number>>(new Set());
  /** where a Shift-click range starts */
  const anchor = useRef<number | null>(null);
  // bumped to force the current search to re-run (after a scan or a tag change)
  const [reload, setReload] = useState(0);

  const [scanning, setScanning] = useState(false);
  const [progress, setProgress] = useState<ScanReport | null>(null);
  const [indexing, setIndexing] = useState<{ done: number; total: number } | null>(null);
  const [scanNote, setScanNote] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const seq = useRef(0);
  const loadingMore = useRef(false);
  /** rows the search returned that were already shown (a page can overlap), so the next page starts after them too */
  const skipped = useRef(0);
  const sortArg = sort.key === "relevance" ? null : sort.key;

  function pickSort(key: SortKey) {
    const next = { key, desc: key === sort.key ? sort.desc : firstDesc(key) };
    localStorage.setItem("xms.sort", JSON.stringify(next));
    setSort(next);
  }
  function flipSort() {
    const next = { ...sort, desc: !sort.desc };
    localStorage.setItem("xms.sort", JSON.stringify(next));
    setSort(next);
  }

  const lastSummary = useRef(0);
  const refreshMeta = useCallback(async () => {
    const [s, t, n, f, sm] = await Promise.all([api.listSources(), api.listTags(), api.countDocuments(), api.formatCounts(), api.statusCounts()]);
    setStatuses(sm);
    setSources(s);
    setTags(t);
    setTotal(n);
    setFormats(f);
  }, []);

  // the file type being filtered on has no files left (all deleted): drop the filter, or the list stays empty
  useEffect(() => {
    if (ext != null && formats.length > 0 && !formats.some(([e]) => e === ext)) setExt(null);
  }, [formats, ext]);

  // initial load + scan events
  useEffect(() => {
    refreshMeta().catch((e) => setError(String(e)));
    api.isScanning().then(setScanning).catch(() => {});
    const un = onScan({
      started: () => {
        setScanning(true);
        setProgress(null);
        setIndexing(null);
        setScanNote(null);
      },
      progress: setProgress,
      listed: () => {
        // every file is known now: show them (searchable by name) while contents are still being extracted
        refreshMeta();
        setReload((n) => n + 1);
      },
      indexing: (done, total) => {
        setIndexing({ done, total });
        // keep the side bar's numbers moving while contents are extracted (at most every 3 s)
        const now = Date.now();
        if (now - lastSummary.current > 3000) {
          lastSummary.current = now;
          api.statusCounts().then(setStatuses).catch(() => {});
        }
      },
      finished: (r) => {
        setScanning(false);
        setProgress(null);
        setIndexing(null);
        setScanNote(t("新增 {added}，更新 {updated}，移除 {removed}", { ...r }) + (r.failed ? t("，失败 {failed}", { ...r }) : ""));
        refreshMeta();
        setReload((n) => n + 1);
      },
      error: (m) => {
        setScanning(false);
        setError(t("扫描失败：{m}", { m }));
      },
    });
    return () => {
      un.then((fns) => fns.forEach((f) => f()));
    };
  }, [refreshMeta]);

  // remember a search once typing has settled (a search that was only passed through on the way is not kept)
  useEffect(() => {
    const q = query.trim();
    if (q.length < 2) return;
    const timer = setTimeout(() => api.searchHistoryAdd(q).catch(() => {}), 2000);
    return () => clearTimeout(timer);
  }, [query]);

  // a ticked row that is no longer in the list must not be deleted by mistake
  useEffect(() => {
    setChecked(new Set());
  }, [query, ext, scope, activeTags]);

  // run the search (debounced) whenever its inputs change
  useEffect(() => {
    const mine = ++seq.current;
    const timer = setTimeout(async () => {
      setLoading(true);
      try {
        const r = await api.search(query, activeTags, ext, scope, PAGE, 0, sortArg, sort.desc);
        if (mine !== seq.current) return;
        skipped.current = 0;
        setHits(r);
        setHasMore(r.length === PAGE);
      } catch (e) {
        if (mine === seq.current) setError(String(e));
      } finally {
        if (mine === seq.current) setLoading(false);
      }
    }, query ? 180 : 0);
    return () => clearTimeout(timer);
  }, [query, ext, scope, activeTags, reload, sort]);

  async function loadMore() {
    if (loadingMore.current) return;
    loadingMore.current = true;
    const mine = ++seq.current;
    setLoading(true);
    try {
      const r = await api.search(query, activeTags, ext, scope, PAGE, hits.length + skipped.current, sortArg, sort.desc);
      if (mine !== seq.current) return;
      const seen = new Set(hits.map((x) => x.doc.id));
      const fresh = r.filter((x) => !seen.has(x.doc.id));
      skipped.current += r.length - fresh.length;
      setHits((h) => {
        const have = new Set(h.map((x) => x.doc.id));
        return [...h, ...fresh.filter((x) => !have.has(x.doc.id))];
      });
      setHasMore(r.length === PAGE);
    } catch (e) {
      setError(String(e));
    } finally {
      loadingMore.current = false;
      setLoading(false);
    }
  }

  async function startScan() {
    setError(null);
    try {
      await api.startScan();
    } catch (e) {
      setError(String(e));
    }
  }

  async function addSource() {
    setError(null);
    try {
      const dir = await pickFolder();
      if (!dir) return;
      const types = await api.defaultExtensions();
      // offer every supported type, but start with the four most common document types ticked
      const preferred = new Set(["pdf", "docx", "pptx", "xlsx"]);
      const initial = types.filter((e) => preferred.has(e.toLowerCase()));
      setPendingSource({ path: dir, types, initial: initial.length ? initial : types });
    } catch (e) {
      setError(String(e));
    }
  }

  /** The folder is added only now, with the chosen types; saving the types starts the scan. */
  async function confirmNewSource(exts: string[]) {
    const p = pendingSource;
    if (!p) return;
    const id = await api.addSource(p.path);
    await api.setSourceExtensions(id, exts);
    await refreshMeta();
    setPendingSource(null);
  }

  useEffect(() => {
    api.getFontDirs().then(setFontDirs).catch(() => {});
  }, []);

  async function addFontDir() {
    setError(null);
    try {
      const dir = await pickFolder();
      if (!dir) return;
      setFontDirs(await api.setFontDirs([...fontDirs.map((d) => d.path), dir]));
    } catch (e) {
      setError(String(e));
    }
  }

  async function removeFontDir(path: string) {
    try {
      setFontDirs(await api.setFontDirs(fontDirs.map((d) => d.path).filter((p) => p !== path)));
    } catch (e) {
      setError(String(e));
    }
  }

  async function removeSource(s: Source) {
    try {
      if (!(await confirmAction(t("移除“{path}”及其已索引的文档？\n（磁盘上的文件不会被删除）", { path: s.path })))) return;
      await api.removeSource(s.id);
      await refreshMeta();
      setReload((n) => n + 1);
    } catch (e) {
      setError(String(e));
    }
  }

  async function setSourceExtensions(s: Source, extensions: string[]) {
    setError(null);
    try {
      await api.setSourceExtensions(s.id, extensions);
      await refreshMeta();
      setReload((n) => n + 1);
    } catch (e) {
      setError(String(e));
    }
  }

  /** a click or key on a row: plain = just that one; Ctrl = add or remove it; Shift = everything from the last one clicked */
  function selectRow(id: number, mods: { ctrl: boolean; shift: boolean }) {
    if (mods.shift && anchor.current != null) {
      const a = hits.findIndex((h) => h.doc.id === anchor.current);
      const b = hits.findIndex((h) => h.doc.id === id);
      if (a >= 0 && b >= 0) {
        setChecked(new Set(hits.slice(Math.min(a, b), Math.max(a, b) + 1).map((h) => h.doc.id)));
        setSelectedId(id);
        return;
      }
    }
    if (mods.ctrl) {
      const next = new Set(checked);
      if (next.size === 0 && selectedId != null) next.add(selectedId);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      setChecked(next);
      anchor.current = id;
    } else {
      setChecked(new Set());
      anchor.current = id;
    }
    setSelectedId(id);
    api.touchDocument(id).catch(() => {});
  }

  /** the documents a delete acts on: the ticked ones, else the shown one */
  function targets(): number[] {
    return checked.size > 0 ? [...checked] : selectedId != null ? [selectedId] : [];
  }

  async function deleteSelected() {
    const ids = targets();
    if (ids.length === 0) return;
    const names = ids.length === 1 ? hits.find((h) => h.doc.id === ids[0])?.doc.name ?? "" : "";
    const msg = ids.length === 1
      ? t("把“{name}”移到回收站吗？文件会从磁盘上移走，之后可以在回收站里恢复。", { name: names })
      : t("把选中的 {n} 个文件移到回收站吗？文件会从磁盘上移走，之后可以在回收站里恢复。", { n: ids.length });
    if (!(await confirmAction(msg))) return;
    try {
      const [gone, failed] = await api.trashDocuments(ids);
      setChecked(new Set());
      if (selectedId != null && gone.includes(selectedId)) setSelectedId(null);
      setReload((n) => n + 1);
      refreshMeta();
      if (failed.length > 0) setError(t("有 {n} 个文件没能删除：", { n: failed.length }) + failed.slice(0, 3).join("；"));
    } catch (e) {
      setError(String(e));
    }
  }

  function toggleTag(name: string) {
    setActiveTags((t) => (t.includes(name) ? t.filter((x) => x !== name) : [...t, name]));
  }

  return (
    <div className="app">
      <Sidebar
        total={total}
        statuses={statuses}
        formats={formats}
        sources={sources}
        tags={tags}
        activeTags={activeTags}
        ext={ext}
        scope={scope}
        onScope={setScope}
        scanning={scanning}
        progress={progress}
        indexing={indexing}
        scanNote={scanNote}
        onOpenSettings={() => setSettingsOpen(true)}
        onOpenTrace={() => setTraceOpen(true)}
        onToggleTag={toggleTag}
        onExt={setExt}
      />
      <main className="main">
        <div className="searchbar">
          <div className="searchfield">
            <svg className="searchfield-icon" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" aria-hidden="true">
              <circle cx="10.5" cy="10.5" r="6.5" />
              <path d="M15.5 15.5L21 21" />
            </svg>
            <input
              autoFocus
              type="search"
              placeholder={askOpen ? t("输入问题，按回车提问") : t("搜索文件名、标题和正文（支持中文）")}
              value={askOpen ? question : query}
              onChange={(e) => (askOpen ? setQuestion(e.target.value) : setQuery(e.target.value))}
              onKeyDown={(e) => {
                if (askOpen && e.key === "Enter" && !e.nativeEvent.isComposing) setAskTick((n) => n + 1);
              }}
              onFocus={() => setSearchFocused(true)}
              onBlur={() => setSearchFocused(false)}
            />
            {searchFocused && !askOpen && <SearchHistory query={query} onPick={(q) => setQuery(q)} />}
            {loading && <span className="spinner" role="status" aria-label={t("加载中…")} />}
            <button className={`ask-btn${askOpen ? " on" : ""}`} onClick={() => {
              // from the search page, what is typed becomes the question; in Q&A mode, send what is typed
              if (!askOpen && query.trim()) setQuestion(query);
              setAskSeen(true);
              setAskOpen(true);
              if (!askOpen ? query.trim() : question.trim()) setAskTick((n) => n + 1);
            }} title={t("向本地模型提问，答案来自你的文档")} aria-label={t("问答")}>
              <span aria-hidden="true">✦</span> {t("问答")}
            </button>
          </div>
          {!askOpen && (<>
          <div className="pill sortpill" role="group" aria-label={t("排序")}>
            <span className="pill-label">{t("排序")}</span>
            <select value={sort.key} onChange={(e) => pickSort(e.target.value as SortKey)} title={t("排序")}>
              <option value="relevance">{t("相关度 / 最新")}</option>
              <optgroup label={t("按属性")}>
                <option value="name">{t("名称")}</option>
                <option value="size">{t("大小")}</option>
                <option value="type">{t("类型")}</option>
              </optgroup>
              <optgroup label={t("按时间")}>
                <option value="mtime">{t("修改时间")}</option>
                <option value="added">{t("加入时间")}</option>
              </optgroup>
            </select>
            {sort.key !== "relevance" && (
              <button className="pill-dir" onClick={flipSort} title={sort.desc ? t("降序（点击改为升序）") : t("升序（点击改为降序）")}>
                {sort.desc ? "↓" : "↑"}
              </button>
            )}
          </div>
          <div className="pill viewpill" role="group" aria-label={t("视图")}>
            {(["gallery", "list", "compact"] as ViewMode[]).map((v) => (
              <button
                key={v}
                className={view === v ? "on" : ""}
                aria-pressed={view === v}
                title={v === "gallery" ? t("画廊") : v === "list" ? t("列表") : t("紧凑")}
                onClick={() => {
                  localStorage.setItem("xms.view", v);
                  setView(v);
                }}
              >
                <svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
                  {v === "gallery" ? (
                    <>
                      <rect x="1.5" y="1.5" width="5.5" height="5.5" rx="1.2" />
                      <rect x="9" y="1.5" width="5.5" height="5.5" rx="1.2" />
                      <rect x="1.5" y="9" width="5.5" height="5.5" rx="1.2" />
                      <rect x="9" y="9" width="5.5" height="5.5" rx="1.2" />
                    </>
                  ) : v === "list" ? (
                    <>
                      <rect x="1.5" y="2.5" width="13" height="3" rx="1" />
                      <rect x="1.5" y="6.5" width="13" height="3" rx="1" />
                      <rect x="1.5" y="10.5" width="13" height="3" rx="1" />
                    </>
                  ) : (
                    <>
                      <rect x="1.5" y="2.5" width="13" height="1.6" rx="0.8" />
                      <rect x="1.5" y="5.7" width="13" height="1.6" rx="0.8" />
                      <rect x="1.5" y="8.9" width="13" height="1.6" rx="0.8" />
                      <rect x="1.5" y="12.1" width="13" height="1.6" rx="0.8" />
                    </>
                  )}
                </svg>
              </button>
            ))}
          </div>
          {activeTags.map((tg) => (
            <button key={tg} className="chip on" onClick={() => toggleTag(tg)} title={t("取消筛选")}>
              {tg} ×
            </button>
          ))}
          </>)}
        </div>
        {error && !askOpen && (
          <div className="error" onClick={() => setError(null)}>
            {error}
          </div>
        )}
        {!askOpen && checked.size > 0 && (
          <div className="selbar" role="toolbar" aria-label={t("多选")}>
            <span>{t("已选 {n} 项", { n: checked.size })}</span>
            <button className="danger" onClick={deleteSelected}>{t("删除")}</button>
            <button onClick={() => setChecked(new Set())}>{t("取消选择")}</button>
          </div>
        )}
        {!askOpen && <ResultList
          view={view}
          hits={hits}
          selectedId={selectedId}
          checked={checked}
          loading={loading}
          hasMore={hasMore}
          query={query}
          groupDuplicates={scope === "duplicates"}
          onSelect={selectRow}
          onSelectAll={() => {
            setChecked(new Set(hits.map((h) => h.doc.id)));
            if (selectedId == null && hits[0]) setSelectedId(hits[0].doc.id);
          }}
          onDelete={deleteSelected}
          onMore={loadMore}
        />}
        {askSeen && (
          <AskDialog
            active={askOpen}
            question={question}
            setQuestion={setQuestion}
            submitTick={askTick}
            onSettings={() => {
              setSettingsTab("models");
              setSettingsOpen(true);
            }}
            onOpen={(id, page) => {
              setJump({ id, page });
              setSelectedId(id);
              api.touchDocument(id).catch(() => {});
            }}
            onClose={() => setAskOpen(false)}
          />
        )}
      </main>
      <DetailPane
        id={selectedId}
        startPage={jump && jump.id === selectedId ? jump.page : (hits.find((h) => h.doc.id === selectedId)?.page ?? 0)}
        allTags={tags}
        onDeleted={() => {
          setChecked(new Set());
          setSelectedId(null);
          setReload((n) => n + 1);
          refreshMeta().catch(() => {});
        }}
        onChanged={() => {
          api.listTags().then(setTags);
          setReload((n) => n + 1);
        }}
      />
      {traceOpen && <TraceDialog onClose={() => setTraceOpen(false)} selectedId={selectedId} />}
      {pendingSource && (
        <SourceTypesDialog
          path={pendingSource.path}
          types={pendingSource.types}
          initial={pendingSource.initial}
          onConfirm={confirmNewSource}
          onCancel={() => setPendingSource(null)}
        />
      )}
      {settingsOpen && (
        <SettingsDialog
          initialTab={settingsTab}
          sources={sources}
          scanning={scanning}
          fontDirs={fontDirs}
          onAddSource={addSource}
          onRemoveSource={removeSource}
          onSetExtensions={setSourceExtensions}
          onScan={startScan}
          onAddFontDir={addFontDir}
          onRemoveFontDir={removeFontDir}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </div>
  );
}
