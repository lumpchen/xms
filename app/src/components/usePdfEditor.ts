import { useCallback, useEffect, useRef, useState } from "react";
import { pdfEdit, type AddSpec, type EditState, type ItemKind, type TextFormat } from "../api";
import { t } from "../i18n";

/**
 * A PDF page-editing session for the open document (see `pdfEdit`): the working copy lives in the
 * backend, every operation returns the new state, and the original file is never changed.
 * Does nothing while `enabled` is false.
 */
export function usePdfEditor(docId: number, enabled: boolean) {
  const [st, setSt] = useState<EditState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [savedRev, setSavedRev] = useState(0);
  const session = useRef<number | null>(null);
  const working = useRef(false);

  // open the session; end it when the viewer closes or shows another document
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    setSt(null);
    setError(null);
    setNote(null);
    setSavedRev(0);
    pdfEdit
      .open(docId)
      .then((s) => {
        if (!live) {
          pdfEdit.close(s.session);
          return;
        }
        session.current = s.session;
        setSt(s);
        revRef.current = s.revision;
      })
      .catch((e) => live && setError(String(e)));
    return () => {
      live = false;
      if (session.current != null) pdfEdit.close(session.current);
      session.current = null;
    };
  }, [docId, enabled]);

  /** the revision the editor is at, as of the last operation that finished */
  const revRef = useRef(0);

  /** Run one backend operation; resolves to the new state, or null when it failed or was cancelled. */
  const run = useCallback(async (op: (session: number) => Promise<EditState | null>): Promise<EditState | null> => {
    const id = session.current;
    if (id == null || working.current) return null;
    working.current = true;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const next = await op(id);
      if (next) {
        setSt(next);
        revRef.current = next.revision;
      }
      return next;
    } catch (e) {
      setError(String(e));
      return null;
    } finally {
      working.current = false;
      setBusy(false);
    }
  }, []);

  /** Run an operation that writes a file; resolves to the saved path, or null. */
  const writeFile = useCallback(async (op: (session: number) => Promise<string | null>, message: (path: string) => string) => {
    const id = session.current;
    if (id == null || working.current) return null;
    working.current = true;
    setBusy(true);
    setError(null);
    setNote(null);
    try {
      const path = await op(id);
      if (path) setNote(message(path));
      return path;
    } catch (e) {
      setError(String(e));
      return null;
    } finally {
      working.current = false;
      setBusy(false);
    }
  }, []);

  return {
    st,
    busy,
    error,
    /** the editor revision as of the last operation that finished (the state in `st` may lag a render behind) */
    revision: () => revRef.current,
    note,
    setError,
    setNote,
    /** unsaved changes since the session opened or the last save */
    dirty: st != null && st.revision !== savedRev,
    rotate: (pages: number[], degrees: number) => run((s) => pdfEdit.rotate(s, pages, degrees)),
    remove: (pages: number[]) => run((s) => pdfEdit.delete(s, pages)),
    move: (pages: number[], to: number) => run((s) => pdfEdit.move(s, pages, to)),
    insertBlank: (at: number) => run((s) => pdfEdit.insertBlank(s, at)),
    insertPdf: (at: number) => run((s) => pdfEdit.insertPdf(s, at)),
    protect: async (openPassword: string, ownerPassword: string, allowPrint: boolean, allowCopy: boolean, allowEdit: boolean) =>
      (await run((s) => pdfEdit.protect(s, openPassword, ownerPassword, allowPrint, allowCopy, allowEdit))) != null,
    /** resolves the delivery ID the copy now carries, or null */
    forensic: async (recipient: string, note: string, strength: number) => {
      let id: number | null = null;
      await run(async (s) => {
        const r = await pdfEdit.forensic(s, recipient, note, strength);
        id = r.delivery.id;
        return r.state;
      });
      return id as number | null;
    },
    /** files for several recipients; does not change the document being edited */
    forensicBatch: async (recipients: string[], note: string, strength: number) => {
      const id = session.current;
      if (id == null || working.current) return null;
      working.current = true;
      setBusy(true);
      setError(null);
      try {
        return await pdfEdit.forensicBatch(id, recipients, note, strength);
      } catch (e) {
        setError(String(e));
        return null;
      } finally {
        working.current = false;
        setBusy(false);
      }
    },
    addContent: (pages: number[], spec: AddSpec) => run((s) => pdfEdit.addContent(s, pages, spec)),
    itemText: (page: number, kind: ItemKind, index: number, text: string, format: TextFormat) =>
      run((s) => pdfEdit.itemText(s, page, kind, index, text, format)),
    itemDelete: (page: number, kind: ItemKind, index: number) => run((s) => pdfEdit.itemDelete(s, page, kind, index)),
    itemPlace: (page: number, kind: ItemKind, index: number, rect: [number, number, number, number]) =>
      run((s) => pdfEdit.itemPlace(s, page, kind, index, rect)),
    imageReplace: (page: number, kind: ItemKind, index: number) => run((s) => pdfEdit.imageReplace(s, page, kind, index)),
    addTextAt: (page: number, rect: [number, number, number, number], text: string, format: TextFormat) =>
      run((s) => pdfEdit.addTextAt(s, page, rect, text, format)),
    addImageAt: (page: number, rect: [number, number, number, number]) => run((s) => pdfEdit.addImageAt(s, page, rect)),
    undo: () => run((s) => pdfEdit.undo(s)),
    redo: () => run((s) => pdfEdit.redo(s)),
    saveAs: async () => {
      const rev = st?.revision;
      const path = await writeFile((s) => pdfEdit.saveAs(s), (p) => t("已保存：{path}", { path: p }));
      if (path && rev != null) setSavedRev(rev);
      return path;
    },
    extract: (pages: number[]) => writeFile((s) => pdfEdit.extract(s, pages), (p) => t("已提取 {n} 页：{path}", { n: pages.length, path: p })),
  };
}

export type PdfEditor = ReturnType<typeof usePdfEditor>;
