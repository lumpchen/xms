import { useCallback, useEffect, useRef, useState } from "react";
import { docxEdit, pptxEdit, type DocxEdit } from "../api";
import { t } from "../i18n";

/**
 * A word-processor style editing session for an open Word document (see `docxEdit`): the working copy lives in
 * the backend, every operation returns the new state (caret, selection, formatting at the caret), and the original
 * file is never changed. Operations run one after another, in the order they were asked (typing must not be
 * dropped or reordered). Does nothing while `enabled` is false.
 */
export function useDocxEditor(docId: number, enabled: boolean, kind: "docx" | "pptx" = "docx") {
  const api = kind === "pptx" ? pptxEdit : docxEdit;
  const [st, setSt] = useState<DocxEdit | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [savedRev, setSavedRev] = useState(0);
  const session = useRef<number | null>(null);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const waiting = useRef(0);
  /** the hidden box that takes the keyboard; the toolbar gives the focus back to it */
  const inputRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    if (!enabled) return;
    let live = true;
    setSt(null);
    setError(null);
    setNote(null);
    setSavedRev(0);
    api
      .open(docId)
      .then((s) => {
        if (!live) {
          api.close(s.session);
          return;
        }
        session.current = s.session;
        setSt(s);
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
      if (session.current != null) api.close(session.current);
      session.current = null;
    };
  }, [docId, enabled, api]);

  /** Queue one operation; resolves to the new state, or null when it failed. */
  const enqueue = useCallback((op: (session: number) => Promise<DocxEdit>): Promise<DocxEdit | null> => {
    waiting.current++;
    setBusy(true);
    const run = queue.current.then(async () => {
      try {
        const id = session.current;
        if (id == null) return null;
        const next = await op(id);
        setError(null);
        setNote(null);
        setSt(next);
        return next;
      } catch (e) {
        setError(String(e));
        return null;
      } finally {
        waiting.current--;
        if (waiting.current === 0) setBusy(false);
      }
    });
    queue.current = run;
    return run;
  }, []);

  const click = useCallback((page: number, x: number, y: number, extend: boolean) => enqueue((s) => api.click(s, page, x, y, extend)), [enqueue]);
  const selectWord = useCallback((page: number, x: number, y: number) => enqueue((s) => api.selectWord(s, page, x, y)), [enqueue]);
  const selectAll = useCallback(() => enqueue((s) => api.selectAll(s)), [enqueue]);
  const type = useCallback((text: string) => enqueue((s) => api.type(s, text)), [enqueue]);
  const key = useCallback((k: string, shift = false, ctrl = false) => enqueue((s) => api.key(s, k, shift, ctrl)), [enqueue]);
  const format = useCallback((kind: string, value = "") => enqueue((s) => api.format(s, kind, value)), [enqueue]);
  const undo = useCallback(() => enqueue((s) => api.undo(s)), [enqueue]);
  const redo = useCallback(() => enqueue((s) => api.redo(s)), [enqueue]);
  // slide operations (PowerPoint only)
  const slideInsert = useCallback((at: number) => enqueue((s) => pptxEdit.slideInsert(s, at)), [enqueue]);
  const slideDuplicate = useCallback((pages: number[]) => enqueue((s) => pptxEdit.slideDuplicate(s, pages)), [enqueue]);
  const slideDelete = useCallback((pages: number[]) => enqueue((s) => pptxEdit.slideDelete(s, pages)), [enqueue]);
  const slideMove = useCallback((pages: number[], to: number) => enqueue((s) => pptxEdit.slideMove(s, pages, to)), [enqueue]);
  const slideHide = useCallback((pages: number[]) => enqueue((s) => pptxEdit.slideHide(s, pages)), [enqueue]);

  const table = useCallback((op: string, value?: string) => enqueue((s) => api.table(s, op, value)), [enqueue]);

  const object = useCallback((op: string, value?: string) => enqueue((s) => api.object(s, op, value)), [enqueue]);
  const insertPicture = useCallback((path: string) => enqueue((s) => api.insertPicture(s, path)), [enqueue]);
  const [cropping, setCropping] = useState(false);

  const saveAs = useCallback(async () => {
    await queue.current;
    const id = session.current;
    if (id == null || !st) return null;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const path = await api.saveAs(id);
      if (path) {
        setSavedRev(st.revision);
        setNote(t("已保存：{path}", { path }));
      }
      return path;
    } catch (e) {
      setError(String(e));
      return null;
    } finally {
      setBusy(false);
    }
  }, [st, api]);

  /** edits that are not in a saved file */
  const dirty = st != null && st.revision !== savedRev && st.revision > 0;
  return { st, busy, error, note, dirty, inputRef, click, selectWord, selectAll, type, key, format, undo, redo, saveAs, slideInsert, slideDuplicate, slideDelete, slideMove, slideHide, table, object, insertPicture, cropping, setCropping, setError };
}

export type DocxEditor = ReturnType<typeof useDocxEditor>;
