import { useEffect, useRef, useState } from "react";
import { api, onAsk, type AddSpec } from "../api";
import { getLang, t } from "../i18n";
import type { EditAction, EditOp, LlmStatus, MarkState, Passage, WatermarkPlan } from "../types";
import type { PdfEditor } from "./usePdfEditor";

interface Msg {
  role: "user" | "ai" | "error";
  text: string;
  /** the editor revision the turn left: "undo" is offered while it is the latest */
  rev?: number;
  /** the watermarks before the turn, which "undo" brings back */
  before?: Mark[];
  /** a turn that changed pages or made an invisible watermark: "undo" takes the editor back to this revision */
  undoTo?: number;
  /** an answer about the document: its id (the events that fill it in carry it) and the passages it rests on */
  qid?: number;
  passages?: Passage[];
}

/** A watermark made in this chat and kept in the document, with the pages it is on and the editor revision it left. */
interface Mark {
  id: number;
  plan: WatermarkPlan;
  pages: number[];
  rev: number;
}

const ASK_EXAMPLES = () => [t("总结这份文档"), t("列出文档的主要要点"), t("这份文档适合谁看？")];

/** Ids of document questions: far from the ones the main Q&A panel uses, since the events go to everyone. */
let nextQid = 1_000_000_000;

/** An answer with its `[n]` marks turned into buttons that go to that page. */
function DocAnswer({ text, passages, onGoto }: { text: string; passages: Passage[]; onGoto: (page: number) => void }) {
  return (
    <div className="aic-text">
      {text.split(/(\[\d+\])/).map((part, i) => {
        const m = /^\[(\d+)\]$/.exec(part);
        const p = m ? passages[Number(m[1]) - 1] : undefined;
        return p?.page != null ? (
          <button key={i} className="cite" title={t("跳到第 {n} 页", { n: p.page + 1 })} onClick={() => onGoto(p.page!)}>{t("第 {n} 页", { n: p.page + 1 })}</button>
        ) : (
          <span key={i}>{part}</span>
        );
      })}
    </div>
  );
}

const EXAMPLES = () => [t("加一个红色的“机密”水印，淡一点"), t("给奇数页加上 DRAFT 水印"), t("给张三做一份带隐形水印的副本"), t("把第 3 页顺时针转 90 度"), t("删掉第 2 页")];

/** The 0-based pages a plan's `pages` names, in a document of `count` pages whose shown page is `current`. */
export function resolvePages(spec: string, count: number, current: number): number[] {
  const all = Array.from({ length: count }, (_, i) => i);
  if (spec === "all") return all;
  if (spec === "odd") return all.filter((i) => i % 2 === 0);
  if (spec === "even") return all.filter((i) => i % 2 === 1);
  if (spec === "current") return [Math.min(current, count - 1)];
  const keep = new Set<number>();
  for (const part of spec.split(",")) {
    const [a, b] = part.split("-");
    const from = parseInt(a, 10);
    const to = b === undefined ? from : b === "" ? count : parseInt(b, 10);
    for (let n = from; n <= Math.min(to, count); n++) keep.add(n - 1);
  }
  return all.filter((i) => keep.has(i));
}

function pagesLabel(spec: string, n: number): string {
  if (spec === "all") return t("所有页面");
  return spec === "odd" ? t("奇数页（{n} 页）", { n }) : spec === "even" ? t("偶数页（{n} 页）", { n }) : t("第 {pages} 页", { pages: spec });
}

const hex = (c: [number, number, number]) => "#" + c.map((v) => Math.round(v * 255).toString(16).padStart(2, "0")).join("");

function describe(p: WatermarkPlan, n: number): string {
  const how = [hex(p.color), `${Math.round(p.opacity * 100)}%`, `${p.rotation}°`, p.font_size ? `${Math.round(p.font_size)}pt` : t("自动字号"), p.behind ? t("在内容下面") : t("在内容上面")];
  return `“${p.text}” · ${pagesLabel(p.pages, n)} · ${how.join(" · ")}`;
}

const specOf = (p: WatermarkPlan): AddSpec => ({ kind: "watermark", text: p.text, fontSize: p.font_size, color: p.color, opacity: p.opacity, rotation: p.rotation, behind: p.behind });

/**
 * "Edit with AI": a chat beside the page. Say what to change; a model turns it into operations on the watermarks
 * this chat has made (add, change, remove), knowing the conversation so far and the watermarks the document has now.
 * They are applied to the working copy, so they show at once and Undo takes them back; "Save as new file…" writes it out.
 *
 * The watermarks stay changeable while nothing else is edited: a change undoes them and puts them back as they should
 * be. After any other edit (or an undo outside the chat) they are part of the document and the chat starts afresh.
 */
export function AiChatPanel({ ed, docId, page, onGoto, onClose }: { ed: PdfEditor; docId: number; /** the page shown (from 0) */ page: number; /** show a page (from 0) */ onGoto: (page: number) => void; onClose: () => void }) {
  const [status, setStatus] = useState<LlmStatus | null>(null);
  const [msgs, setMsgs] = useState<Msg[]>([]);
  const [mode, setMode] = useState<"edit" | "ask">("edit");
  const [input, setInput] = useState("");
  const [thinking, setThinking] = useState(false);
  const endRef = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const marks = useRef<Mark[]>([]);
  /** the editor revision before the first watermark: undoing back to it removes them all */
  const baseRev = useRef<number | null>(null);
  const nextId = useRef(1);
  /** the conversation as the model gets it: what the person asked, and the model's own answers */
  const history = useRef<[string, string][]>([]);

  // the answer to a question about the document arrives as events
  useEffect(() => {
    const un = onAsk({
      sources: (id, ps) => setMsgs((m) => m.map((x) => (x.qid === id ? { ...x, passages: ps } : x))),
      token: (id, text) => setMsgs((m) => m.map((x) => (x.qid === id ? { ...x, text: x.text + text } : x))),
    });
    return () => {
      un.then((fns) => fns.forEach((f) => f()));
      api.askCancel().catch(() => {});
    };
  }, []);
  useEffect(() => {
    api.llmStatus().then(setStatus).catch(() => {});
  }, []);
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [msgs, thinking]);

  const noModel = status != null && !status.ready;
  const st = ed.st;

  /** the marks still in the document as the chat made them */
  function current(rev: number): Mark[] {
    let ms = marks.current;
    const k = ms.findIndex((m) => m.rev === rev);
    ms = k >= 0 ? ms.slice(0, k + 1) : [];
    marks.current = ms;
    return ms;
  }

  /** Brings the document to `target`: back to before the chat's watermarks, then each of them added. */
  async function rebuild(from: Mark[], target: Mark[], rev: number): Promise<Mark[]> {
    const fail = () => new Error(t("没能应用这个修改，原因见窗口下方的提示。"));
    if (baseRev.current == null || !from.length) baseRev.current = rev;
    for (let i = 0; i < from.length && rev !== baseRev.current; i++) {
      const n = await ed.undo();
      if (!n) throw fail();
      rev = n.revision;
    }
    const out: Mark[] = [];
    for (const m of target) {
      const n = await ed.addContent(m.pages, specOf(m.plan));
      if (!n) {
        marks.current = out;
        throw fail();
      }
      out.push({ ...m, rev: n.revision });
    }
    marks.current = out;
    return out;
  }

  /** The marks after `ops`, with the pages they name worked out. */
  function applyOps(ops: EditOp[], before: Mark[], count: number): { next: Mark[]; notes: string[] } {
    let next = before.map((m) => ({ ...m }));
    const notes: string[] = [];
    const place = (plan: WatermarkPlan, old?: Mark): { plan: WatermarkPlan; pages: number[] } => {
      if (old && old.plan.pages === plan.pages) return { plan, pages: old.pages };
      const pages = resolvePages(plan.pages, count, page);
      if (!pages.length) throw new Error(t("文档共 {n} 页，没有符合“{pages}”的页。", { n: count, pages: plan.pages }));
      // “current” is remembered as the page it was said on
      return { plan: plan.pages === "current" ? { ...plan, pages: String(pages[0] + 1) } : plan, pages };
    };
    for (const op of ops) {
      if (op.op === "add") {
        const p = place(op.plan);
        next.push({ id: nextId.current++, plan: p.plan, pages: p.pages, rev: 0 });
        notes.push(t("加上水印：") + describe(p.plan, p.pages.length));
      } else if (op.op === "update") {
        const i = next.findIndex((m) => m.id === op.id);
        if (i < 0) throw new Error(t("没有编号 {id} 的水印", { id: op.id }));
        const p = place(op.plan, next[i]);
        next[i] = { ...next[i], plan: p.plan, pages: p.pages };
        notes.push(t("修改水印：") + describe(p.plan, p.pages.length));
      } else if (op.op === "remove") {
        next = next.filter((m) => m.id !== op.id);
        notes.push(t("删除水印 {id}", { id: op.id }));
      } else {
        next = [];
        notes.push(t("删除所有水印"));
      }
    }
    return { next, notes };
  }

  /** A question about what the document says, answered from its text. */
  async function askDoc(request: string) {
    const qid = nextQid++;
    setMsgs((m) => [...m, { role: "user", text: request }, { role: "ai", text: "", qid }]);
    setThinking(true);
    try {
      const r = await api.askDocument(qid, docId, request, getLang());
      if (!r.passages.length) setMsgs((m) => m.map((x) => (x.qid === qid ? { ...x, text: t("文档里没有可用的文字内容。") } : x)));
      else if (!r.text.trim()) setMsgs((m) => m.filter((x) => x.qid !== qid));
    } catch (e) {
      setMsgs((m) => [...m.filter((x) => x.qid !== qid), { role: "error", text: String(e) }]);
    } finally {
      setThinking(false);
    }
  }

  /** Does `actions` to the working copy, one after the other; returns what to tell the person. */
  async function doActions(actions: EditAction[], pageCount: number): Promise<string[]> {
    // the page count changes as pages are deleted or added
    let count = pageCount;
    const notes: string[] = [];
    const fail = () => new Error(ed.error ?? t("没能应用这个修改，原因见窗口下方的提示。"));
    const pagesOf = (spec: string): number[] => {
      const pages = resolvePages(spec, count, page);
      if (!pages.length) throw new Error(t("文档共 {n} 页，没有符合“{pages}”的页。", { n: count, pages: spec }));
      return pages;
    };
    for (const a of actions) {
      if (a.op === "rotate_pages") {
        const pages = pagesOf(a.pages);
        if (!(await ed.rotate(pages, a.degrees))) throw fail();
        notes.push(t("已旋转 {n} 页 {deg}°", { n: pages.length, deg: a.degrees }));
      } else if (a.op === "delete_pages") {
        const pages = pagesOf(a.pages);
        if (pages.length >= count) throw new Error(t("不能把所有页都删掉。"));
        if (!(await ed.remove(pages))) throw fail();
        count -= pages.length;
        notes.push(t("已删除 {n} 页", { n: pages.length }));
      } else if (a.op === "move_pages") {
        const pages = pagesOf(a.pages);
        const to = Math.min(Math.max(a.to, 1), count - pages.length + 1) - 1;
        if (!(await ed.move(pages, to))) throw fail();
        notes.push(t("已把 {n} 页移到第 {to} 页", { n: pages.length, to: to + 1 }));
      } else if (a.op === "blank_page") {
        const at = Math.min(Math.max(a.at, 1), count + 1) - 1;
        if (!(await ed.insertBlank(at))) throw fail();
        count += 1;
        notes.push(t("已在第 {at} 页的位置插入空白页", { at: at + 1 }));
      } else if (a.recipients.length === 1) {
        // one recipient: the working copy itself carries the invisible watermark
        const id = await ed.forensic(a.recipients[0], a.note, 1.4);
        if (id == null) throw fail();
        notes.push(t("已为“{name}”加上隐形水印（编号 {id}），保存后可用“追溯泄露”查到是谁。", { name: a.recipients[0], id }));
      } else {
        // several: a file for each, beside each other; the document being edited is not changed
        const r = await ed.forensicBatch(a.recipients, a.note, 1.4);
        if (!r || r.folder == null) throw fail();
        notes.push(t("已为 {n} 位收件人各生成一份带隐形水印的文件：{folder}", { n: r.made.length, folder: r.folder }) + (r.failed.length ? "\n" + t("失败：{names}", { names: r.failed.map((f) => f[0]).join("、") }) : ""));
      }
    }
    return notes;
  }

  /** An example goes into the box, not to the model: the person may want to change it first. */
  function fill(text: string) {
    setInput(text);
    box.current?.focus();
  }

  async function send(text: string) {
    const request = text.trim();
    if (!request || thinking || ed.busy || !st) return;
    setInput("");
    if (mode === "ask") return askDoc(request);
    setMsgs((m) => [...m, { role: "user", text: request }]);
    setThinking(true);
    try {
      const before = current(st.revision);
      const state: MarkState[] = before.map((m) => ({ id: m.id, ...m.plan }));
      const answer = await api.planEdit(request, history.current, state);
      history.current = [...history.current, ["user", request], ["assistant", answer.raw]].slice(-16) as [string, string][];
      if (!answer.ops.length && !answer.actions.length) {
        setMsgs((m) => [...m, { role: "ai", text: answer.reply || t("没听懂这个要求，可以换个说法，例如“加一个红色的机密水印”") }]);
        return;
      }
      const startRev = st.revision;
      const { next, notes } = applyOps(answer.ops, before, st.pages);
      const changing = answer.ops.some((o) => o.op !== "add");
      let result: Mark[];
      if (!answer.ops.length) {
        result = [...before];
      } else if (changing) {
        result = await rebuild(before, next, st.revision);
      } else {
        // only additions: the ones there are stay as they are
        if (baseRev.current == null || !before.length) baseRev.current = st.revision;
        result = [...before];
        for (const m of next.slice(before.length)) {
          const n = await ed.addContent(m.pages, specOf(m.plan));
          if (!n) throw new Error(t("没能应用这个修改，原因见窗口下方的提示。"));
          result.push({ ...m, rev: n.revision });
          marks.current = result;
        }
      }
      marks.current = result;
      if (answer.actions.length) {
        // a change to the pages, or an invisible watermark: the watermarks made so far are part of the document from here on,
        // and this turn is undone by taking the editor back
        const more = await doActions(answer.actions, st.pages);
        notes.push(...more);
        marks.current = [];
        baseRev.current = null;
        setMsgs((m) => [...m, { role: "ai", text: [answer.reply, ...notes].filter(Boolean).join("\n"), rev: ed.revision(), undoTo: startRev }]);
        return;
      }
      const rev = result.length ? result[result.length - 1].rev : baseRev.current ?? st.revision;
      setMsgs((m) => [...m, { role: "ai", text: [answer.reply, ...notes].filter(Boolean).join("\n"), rev, before }]);
    } catch (e) {
      setMsgs((m) => [...m, { role: "error", text: e instanceof Error ? e.message : String(e) }]);
    } finally {
      setThinking(false);
    }
  }

  /** Takes the editor back to `rev`, the revision before a turn that changed pages. */
  async function undoActions(rev: number) {
    if (!st || ed.busy) return;
    setThinking(true);
    try {
      for (let i = 0; i < 30 && ed.revision() !== rev; i++) {
        if (!(await ed.undo())) throw new Error(t("没能撤销。"));
      }
      marks.current = [];
      baseRev.current = null;
      history.current = history.current.slice(0, -2);
      setMsgs((m) => [...m, { role: "ai", text: t("已撤销上一步。") }]);
    } catch (e) {
      setMsgs((m) => [...m, { role: "error", text: e instanceof Error ? e.message : String(e) }]);
    } finally {
      setThinking(false);
    }
  }

  /** Puts the watermarks back as they were before a turn. */
  async function undoTurn(before: Mark[]) {
    if (!st || ed.busy) return;
    setThinking(true);
    try {
      const from = current(st.revision);
      await rebuild(from, before, st.revision);
      history.current = history.current.slice(0, -2);
      setMsgs((m) => [...m, { role: "ai", text: t("已撤销上一步。") }]);
    } catch (e) {
      setMsgs((m) => [...m, { role: "error", text: e instanceof Error ? e.message : String(e) }]);
    } finally {
      setThinking(false);
    }
  }

  return (
    <aside className="aic" aria-label={t("AI 对话")}>
      <div className="aic-head">
        <strong>✦ {t("AI")}</strong>
        <div className="aic-modes" role="group">
          <button className={mode === "edit" ? "on" : ""} aria-pressed={mode === "edit"} onClick={() => setMode("edit")}>{t("编辑")}</button>
          <button className={mode === "ask" ? "on" : ""} aria-pressed={mode === "ask"} onClick={() => setMode("ask")}>{t("问文档")}</button>
        </div>
        <button onClick={onClose} aria-label={t("收起")} title={t("收起")}>›</button>
      </div>
      <div className="aic-msgs">
        {mode === "edit" ? (
          <div className="aic-msg ai">
            {t("描述想怎么改这份 PDF，改动会直接显示在左边，满意后点“保存为新文件”。可以：加/改/删水印、做带隐形水印的副本、旋转/删除/移动页面、插入空白页。")}
          <div className="chips">
            {EXAMPLES().map((x) => (
              <button key={x} className="chip" disabled={!st || noModel || thinking} onClick={() => fill(x)}>{x}</button>
            ))}
          </div>
        </div>
        ) : (
          <div className="aic-msg ai">
            {t("问我这份文档里写了什么，我会根据文档的文字回答，并标出出处页码（点回答里的“第 N 页”跳到那一页）。目前看的是原文件，还没保存的修改不计入。")}
            <div className="chips">
              {ASK_EXAMPLES().map((x) => (
                <button key={x} className="chip" disabled={!st || noModel || thinking} onClick={() => fill(x)}>{x}</button>
              ))}
            </div>
          </div>
        )}
        {noModel && <div className="aic-msg error">{t("还没有可用的模型，请先在设置的“模型”页下载或配置。")}</div>}
        {status?.backend === "api" && status.ready && (
          <div className="aic-note">{mode === "ask" ? t("在线接口：问题和相关的文档片段会发送到 {host}", { host: status.host ?? "" }) : t("在线接口：你的描述和聊天记录会发送到 {host}（不包含文档内容）", { host: status.host ?? "" })}</div>
        )}
        {msgs.map((m, i) => (
          <div key={i} className={`aic-msg ${m.role}`}>
            {m.passages ? <DocAnswer text={m.text} passages={m.passages} onGoto={onGoto} /> : m.text}
            {m.before && i === msgs.length - 1 && m.rev === st?.revision && !thinking && (
              <div><button className="chip" disabled={ed.busy} onClick={() => undoTurn(m.before!)}>{t("撤销")}</button></div>
            )}
            {m.undoTo != null && i === msgs.length - 1 && m.rev === st?.revision && !thinking && (
              <div><button className="chip" disabled={ed.busy} onClick={() => undoActions(m.undoTo!)}>{t("撤销")}</button></div>
            )}
          </div>
        ))}
        {thinking && <div className="aic-msg ai"><span className="spinner" role="status" aria-label={t("思考中…")} /> {t("正在理解你的要求…")}</div>}
        <div ref={endRef} />
      </div>
      <form
        className="aic-input"
        onSubmit={(e) => {
          e.preventDefault();
          send(input);
        }}
      >
        <textarea
          ref={box}
          rows={2}
          value={input}
          placeholder={mode === "ask" ? t("问这份文档，例如：总结这份文档") : t("描述想要的修改，例如：加一个红色的“机密”水印")}
          disabled={noModel || !st}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              send(input);
            }
          }}
        />
        <button className="primary" type="submit" disabled={!input.trim() || thinking || ed.busy || noModel || !st}>{t("发送")}</button>
      </form>
    </aside>
  );
}
