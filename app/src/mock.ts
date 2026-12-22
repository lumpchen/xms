// Development-only stand-in for the Rust backend, so the UI can be run and inspected in a plain
// browser (`npm run dev`, no Tauri). Never imported in production builds.
import { mockIPC } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import type { Doc, SearchHit, Source, Tag } from "./types";

const now = Math.floor(Date.now() / 1000);
let nextId = 1;
function doc(name: string, ext: string, extra: Partial<Doc> = {}): Doc {
  return {
    id: nextId++, source_id: 1, path: `D:\\Docs\\${name}`, name, ext, size: 20000 + nextId * 91234,
    mtime: now - nextId * 86400 * 9, hash: "", title: null, author: null, created: null, modified: null,
    pages: null, status: "ok", error: null, indexed_at: now, tags: [], ...extra,
  };
}

const docs: Doc[] = [
  doc("2026 Q3 预算报告.xlsx", "xlsx", { title: "Q3 预算", author: "Alice", tags: ["finance"] }),
  doc("合同-付款条款.docx", "docx", { title: "采购合同", author: "法务部", pages: 6, tags: ["finance/contract", "legal"] }),
  doc("Aurora Photography.pptx", "pptx", { title: "Aurora Photography", pages: 8, tags: ["talk"] }),
  doc("Annual Report 2025.pdf", "pdf", { title: "Annual Report", author: "ACME Corp", pages: 42, tags: ["finance"] }),
  doc("meeting-notes.md", "md"),
  doc("扫描件-发票.pdf", "pdf", { pages: 2, status: "needs_ocr", tags: ["finance/invoice"] }),
  doc("whiteboard.png", "png", { status: "ocr_unavailable" }),
  doc("legacy-spec.doc", "doc", { status: "unsupported" }),
  doc("broken.docx", "docx", { status: "error", error: "docx read: invalid zip" }),
  ...Array.from({ length: 24 }, (_, i) => doc(`备忘录-${i + 1}.txt`, "txt")),
];
const sources: Source[] = [{ id: 1, path: "D:\\Docs", extensions: ["pdf", "docx", "xlsx", "pptx", "txt", "md"] }];

function tags(): Tag[] {
  const m = new Map<string, number>();
  docs.forEach((d) => d.tags.forEach((t) => m.set(t, (m.get(t) ?? 0) + 1)));
  return [...m].sort().map(([name, count], i) => ({ id: i + 1, name, color: null, count }));
}

function snippet(d: Doc, q: string): string | null {
  if (!q) return null;
  return `…本季度${d.name.slice(0, 4)}相关内容，其中 <mark>${q}</mark> 出现在第三节，需要进一步确认付款与预算…`;
}

/** A fake "page" image: white sheet with the file name, as a PNG ArrayBuffer. */
async function fakePage(d: Doc, page: number, w: number, h: number): Promise<ArrayBuffer> {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  const g = c.getContext("2d")!;
  g.fillStyle = "#fff";
  g.fillRect(0, 0, w, h);
  g.fillStyle = "#222";
  g.font = `${Math.round(h / 18)}px sans-serif`;
  g.fillText(d.title ?? d.name, w * 0.08, h * 0.12);
  g.fillStyle = "#999";
  for (let i = 0; i < 14; i++) g.fillRect(w * 0.08, h * (0.2 + i * 0.04), w * (0.84 - (i % 3) * 0.2), h * 0.012);
  g.fillStyle = "#c33";
  g.font = `${Math.round(h / 30)}px sans-serif`;
  g.fillText(`${d.ext.toUpperCase()}  page ${page + 1}`, w * 0.08, h * 0.95);
  const blob: Blob = await new Promise((r) => c.toBlob((b) => r(b!), "image/png"));
  return blob.arrayBuffer();
}

export function installMock() {
  let scanning = false;
  mockIPC(
    async (cmd, args) => {
      const a = (args ?? {}) as Record<string, any>;
      switch (cmd) {
        case "list_sources": return sources;
        case "add_source": sources.push({ id: sources.length + 1, path: a.path, extensions: [] }); return sources.length;
        case "remove_source": sources.splice(0, sources.length, ...sources.filter((s) => s.id !== a.id)); return null;
        case "count_documents": return docs.length;
        case "format_counts": {
          const m = new Map<string, number>();
          for (const d of docs) m.set(d.ext, (m.get(d.ext) ?? 0) + 1);
          return [...m.entries()].sort((a, b) => b[1] - a[1]);
        }
        case "is_scanning": return scanning;
        case "start_scan": {
          if (scanning) return false;
          scanning = true;
          void (async () => {
            await emit("scan-started");
            for (let i = 1; i <= 5; i++) {
              await new Promise((r) => setTimeout(r, 400));
              await emit("scan-progress", { added: i * 6, updated: 0, unchanged: i, removed: 0, failed: 0 });
            }
            await emit("scan-listed", { added: 33, updated: 0, unchanged: 5, removed: 0, failed: 0 });
            for (let i = 0; i <= 33; i += 11) {
              await new Promise((r) => setTimeout(r, 400));
              await emit("index-progress", { done: i, total: 33 });
            }
            scanning = false;
            await emit("scan-finished", { added: 33, updated: 0, unchanged: 5, removed: 0, failed: 1 });
          })();
          return true;
        }
        case "search": {
          const q = String(a.text ?? "").trim();
          let list = docs.filter((d) => !q || d.name.includes(q) || (d.title ?? "").includes(q) || q.length > 1);
          if (q) list = list.filter((d) => d.name.toLowerCase().includes(q.toLowerCase()) || (d.title ?? "").toLowerCase().includes(q.toLowerCase()) || d.id % 3 === 0);
          if (a.ext) list = list.filter((d) => d.ext === a.ext);
          for (const t of a.tags ?? []) list = list.filter((d) => d.tags.includes(t));
          return list.slice(a.offset, a.offset + a.limit).map<SearchHit>((d) => ({ doc: d, snippet: snippet(d, q) }));
        }
        case "get_document": return docs.find((d) => d.id === a.id) ?? null;
        case "get_content":
          if (docs.find((d) => d.id === a.id)?.ext === "md")
            return "# 会议纪要\n\n## 议题\n\n- **预算**：Q3 超支 `12%`\n- 合同 [链接](https://example.com)\n\n| 项目 | 金额 |\n|---|---|\n| 采购 | 1,200 |\n\n| MoneyFactor | APR | RV | MoneyFactor | APR | RV | MoneyFactor | APR | RV | MoneyFactor | APR | RV | MoneyFactor |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n| 0.00125 | 3.0% | 55% | 0.00131 | 3.1% | 54% | 0.00140 | 3.4% | 53% | 0.00150 | 3.6% | 52% | 0.00160 |\n\n> 下次会议 12 月\n\n```\nnpm run build\n```\n\n<script>alert(1)</script>\n\n<p align=\"center\"><b>内嵌粗体</b> <kbd>Ctrl</kbd> <br> 换行</p>\n\n<details><summary>展开</summary>隐藏内容</details>\n\n<div style=\"color:red\" onclick=\"alert(2)\">带事件</div>\n\n<a href=\"javascript:alert(3)\">坏链接</a> <iframe src=\"https://example.com\"></iframe>\n";
          return `${docs.find((d) => d.id === a.id)?.name}\n\n这是提取出的正文预览。合同付款条款与违约责任，季度预算报告。\n`.repeat(8);
        case "get_thumbnail": {
          const d = docs.find((x) => x.id === a.id)!;
          return d.status === "ok" && ["pdf", "docx", "xlsx", "pptx"].includes(d.ext) ? fakePage(d, 0, 192, 250) : new ArrayBuffer(0);
        }
        case "render_preview": {
          const d = docs.find((x) => x.id === a.id)!;
          if (!["pdf", "docx", "xlsx", "pptx"].includes(d.ext)) throw `no in-process preview for .${d.ext}`;
          if (a.page >= (d.pages ?? 3)) throw `page ${a.page} out of range`;
          return fakePage(d, a.page, d.ext === "pptx" ? 960 : 612, d.ext === "pptx" ? 540 : 792);
        }
        case "list_tags": return tags();
        case "tag_document": { const d = docs.find((x) => x.id === a.id)!; if (!d.tags.includes(a.name)) d.tags.push(a.name); return null; }
        case "untag_document": { const d = docs.find((x) => x.id === a.id)!; d.tags = d.tags.filter((t) => t !== a.name); return null; }
        case "open_document":
        case "reveal_document": return null;
        default:
          if (cmd.startsWith("plugin:dialog")) return "D:\\Picked\\Folder";
          console.warn("mock: unhandled", cmd);
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}
