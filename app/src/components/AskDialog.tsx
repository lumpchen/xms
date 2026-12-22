import { useEffect, useRef, useState } from "react";
import { api, onAsk } from "../api";
import { getLang, t } from "../i18n";
import type { AskEntry, LlmStatus, Passage } from "../types";
import { AskHistory } from "./AskHistory";

interface Props {
  /** shown (true) or kept hidden in the background */
  active: boolean;
  /** the question lives in the main search box */
  question: string;
  setQuestion: (q: string) => void;
  /** bumped each time Enter is pressed in the search box while asking */
  submitTick: number;
  /** open the settings window on the model page */
  onSettings: () => void;
  /** open a source: the document and the page (from 0) it was taken from */
  onOpen: (id: number, page: number) => void;
  onClose: () => void;
}

/** Turns the `[1]` marks in an answer into buttons that open that source. */
function Answer({ text, passages, onPick }: { text: string; passages: Passage[]; onPick: (p: Passage) => void }) {
  return (
    <>
      {text.split(/(\[\d+\])/).map((part, i) => {
        const m = /^\[(\d+)\]$/.exec(part);
        const p = m ? passages[Number(m[1]) - 1] : undefined;
        return p ? (
          <button key={i} className="cite" title={p.name} onClick={() => onPick(p)}>
            {part}
          </button>
        ) : (
          <span key={i}>{part}</span>
        );
      })}
    </>
  );
}

/** The documents an answer rests on: the ones it cites by `[n]`, or else the best-matching ones (a small model often forgets to cite). */
function AnswerFrom({ text, passages, onPick }: { text: string; passages: Passage[]; onPick: (p: Passage) => void }) {
  const cited = [...new Set([...text.matchAll(/\[(\d+)\]/g)].map((m) => Number(m[1])))].filter((n) => n >= 1 && n <= passages.length);
  const shown = cited.length > 0 ? cited : [1, 2, 3].filter((n) => n <= passages.length);
  // one button per document
  const seen = new Set<number>();
  const items = shown.filter((n) => {
    const id = passages[n - 1].doc_id;
    if (seen.has(id)) return false;
    seen.add(id);
    return true;
  });
  if (items.length === 0) return null;
  return (
    <div className="ask-from">
      <span className="hint">{cited.length > 0 ? t("答案来自：") : t("相关文档（回答里没有标明具体出处）：")}</span>
      {items.map((n) => {
        const p = passages[n - 1];
        return (
          <button key={n} className="cite from" title={p.name} onClick={() => onPick(p)}>
            [{n}] {p.name}
            {p.page != null && ` · ${t("第 {n} 页", { n: p.page + 1 })}`}
          </button>
        );
      })}
    </div>
  );
}

/** Ask a question about the indexed documents; a local model answers from the best-matching passages. */
export function AskDialog({ active, question, setQuestion, submitTick, onSettings, onOpen, onClose }: Props) {
  const [status, setStatus] = useState<LlmStatus | null>(null);
  const [passages, setPassages] = useState<Passage[]>([]);
  const [keywords, setKeywords] = useState<string[] | null>(null);
  const [semantic, setSemantic] = useState(false);
  const [answer, setAnswer] = useState("");
  const [phase, setPhase] = useState<"idle" | "search" | "write">("idle");
  const [asked, setAsked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [history, setHistory] = useState(false);
  const seq = useRef(0);

  // the model state may have changed in the settings while this was hidden
  useEffect(() => {
    if (active) api.llmStatus().then(setStatus).catch(() => {});
  }, [active]);

  useEffect(() => {
    api.llmStatus().then(setStatus).catch((e) => setError(String(e)));
  }, []);

  // the passages and the answer arrive as events; ones for an older question are ignored
  useEffect(() => {
    const un = onAsk({
      keywords: (id, words, sem) => {
        if (id !== seq.current) return;
        setKeywords(words);
        setSemantic(sem);
      },
      sources: (id, ps) => {
        if (id !== seq.current) return;
        setPassages(ps);
        setPhase("write");
      },
      token: (id, text) => {
        if (id === seq.current) setAnswer((a) => a + text);
      },
    });
    return () => {
      un.then((fns) => fns.forEach((f) => f()));
      api.askCancel().catch(() => {});
    };
  }, []);

  const sendRef = useRef<() => void>(() => {});
  const handled = useRef(0);
  // a request made before the model status arrived waits for it
  useEffect(() => {
    if (submitTick === handled.current || !status) return;
    handled.current = submitTick;
    sendRef.current();
  }, [submitTick, status]);

  async function submit() {
    const q = question.trim();
    if (!q || phase !== "idle" || !status?.ready) return;
    const id = ++seq.current;
    setHistory(false);
    setAsked(true);
    setError(null);
    setPassages([]);
    setKeywords(null);
    setAnswer("");
    setPhase("search");
    try {
      await api.ask(id, q, getLang());
    } catch (e) {
      if (id === seq.current) setError(String(e));
    } finally {
      if (id === seq.current) setPhase("idle");
    }
  }

  sendRef.current = submit;

  // show a past question again, as it was answered
  function restore(e: AskEntry) {
    seq.current++;
    setQuestion(e.question);
    setAnswer(e.answer);
    setPassages(e.passages);
    setKeywords(null);
    setSemantic(false);
    setPhase("idle");
    setAsked(true);
    setError(null);
    setHistory(false);
  }

  const pick = (p: Passage) => onOpen(p.doc_id, p.page ?? 0);
  const noModel = status && !status.ready;
  const title = status?.backend === "api" ? t("问答（在线接口）") : t("问答（本地模型）");

  return (
    <div className="ask-pane" hidden={!active}>
      <div className="ask" aria-label={title}>
        <div className="ask-head">
          <h3>{title}</h3>
          {status?.ready && <span className="model">{status.label}</span>}
          {phase !== "idle" && <button onClick={() => api.askCancel()}>{t("停止")}</button>}
          <button onClick={() => setHistory((h) => !h)} className={history ? "on" : ""} title={t("以前问过的问题")}>{t("历史")}</button>
          <button onClick={onSettings}>{t("模型设置")}</button>
          <button onClick={onClose} title={t("回到搜索结果")}>{t("返回搜索")}</button>
        </div>
        <div className="ask-body">
          {history && <AskHistory onPick={restore} onBack={() => setHistory(false)} />}
          {!history && (<>
          {noModel && (
            <p className="hint">
              {status.backend === "api"
                ? t("当前选的是在线接口，但接口地址或模型名还没填。请在“模型设置”里补全，或切回“本地模型”。")
                : t("还没有可用的本地模型。请在“模型设置”里下载或选择模型，或改用在线接口。")}
            </p>
          )}
          {status?.backend === "api" && status.ready && (
            <p className="warn">{t("在线接口：问题和相关文档片段会发送到 {host}", { host: status.host ?? "" })}</p>
          )}
          {error && <div className="error" onClick={() => setError(null)}>{error}</div>}
          {phase === "search" && <p className="hint">{keywords ? t("正在查找相关内容…") : t("正在分析问题…")}</p>}
          {keywords && (
            <div className="ask-keywords" aria-label={t("检索词")}>
              <span className="label">{t("检索词")}</span>
              {keywords.length === 0 ? <span className="hint">{t("（模型没有给出额外的检索词）")}</span> : keywords.map((k) => <span key={k} className="chip">{k}</span>)}
              {semantic && <span className="chip semantic" title={t("同时按意思查找了相近的内容")}>{t("语义检索")}</span>}
            </div>
          )}
          {asked && phase !== "search" && passages.length === 0 && !error && <p className="hint">{t("没有找到和问题相关的文档内容。")}</p>}
          {(answer || phase === "write") && (
            <div className="ask-answer">
              <Answer text={answer} passages={passages} onPick={pick} />
              {phase === "write" && !answer && <span className="hint">{t("正在生成回答…")}</span>}
              {phase !== "write" && answer && passages.length > 0 && <AnswerFrom text={answer} passages={passages} onPick={pick} />}
            </div>
          )}
          {passages.length > 0 && (
            <div className="ask-sources">
              <h4>{t("来源（点击打开）")}</h4>
              {passages.map((p, i) => (
                <button key={i} className="ask-source" onClick={() => pick(p)}>
                  <div className="src-title">
                    [{i + 1}] {p.name}
                    {p.page != null && ` · ${t("第 {n} 页", { n: p.page + 1 })}`}
                  </div>
                  <div className="src-text">{p.text}</div>
                </button>
              ))}
            </div>
          )}
          </>)}
        </div>
      </div>
    </div>
  );
}
