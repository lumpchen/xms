import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, pngToUrl } from "../api";

// Small LRU of object URLs so scrolling back doesn't re-fetch thumbnails. An entry is for one version of the
// file (its `indexed_at`): a file that was saved again under the same name is a new version, and its old picture
// must not be shown for it.
interface Entry {
  v: number | undefined;
  url: string | null;
}
const cache = new Map<number, Entry>();

/** The cached picture of document `id` at version `v` (any version when `v` is not given); undefined when there is none. */
function cached(id: number, v?: number): string | null | undefined {
  const e = cache.get(id);
  return e && (v === undefined || e.v === v) ? e.url : undefined;
}
const MAX = 400;

// A thumbnail asked for before the file was processed comes back empty. Forget those when a scan ends
// (documents are processed by then) so the tiles ask again instead of showing the placeholder for good.
let epoch = 0;
const waiting = new Set<() => void>();
void listen("scan-finished", () => {
  for (const [id, e] of [...cache]) if (e.url === null) cache.delete(id);
  epoch++;
  waiting.forEach((f) => f());
}).catch(() => {});

function remember(id: number, url: string | null, v?: number) {
  // a replaced picture is not needed again; refreshing the position keeps the least recently used one first
  const old = cache.get(id);
  if (old?.url && old.url !== url) URL.revokeObjectURL(old.url);
  cache.delete(id);
  cache.set(id, { v, url });
  if (cache.size > MAX) {
    const oldest = cache.keys().next().value as number;
    const u = cache.get(oldest)?.url;
    if (u) URL.revokeObjectURL(u);
    cache.delete(oldest);
  }
}

/** Thumbnail object URL for a document: from the shared cache when present, else fetched and cached. */
export async function loadThumb(id: number, version?: number): Promise<string | null> {
  const hit = cached(id, version);
  if (hit !== undefined) return hit;
  const u = pngToUrl(await api.getThumbnail(id));
  remember(id, u, version);
  return u;
}

export function Thumb({ id, ext, version }: { id: number; ext: string; version: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const [url, setUrl] = useState<string | null | undefined>(cached(id, version));
  const [seen, setSeen] = useState(epoch);
  useEffect(() => {
    const f = () => setSeen(epoch);
    waiting.add(f);
    return () => void waiting.delete(f);
  }, []);

  useEffect(() => {
    // `version` (the document's indexed_at) changes when the file is re-indexed.
    const have = cached(id, version);
    setUrl(have);
    if (have !== undefined) return;
    const el = ref.current;
    if (!el) return;
    let cancelled = false;
    const io = new IntersectionObserver((entries) => {
      if (!entries[0].isIntersecting) return;
      io.disconnect();
      api
        .getThumbnail(id)
        .then((buf) => {
          const u = pngToUrl(buf);
          remember(id, u, version);
          if (!cancelled) setUrl(u);
        })
        .catch(() => remember(id, null, version));
    });
    io.observe(el);
    return () => {
      cancelled = true;
      io.disconnect();
    };
  }, [id, version, seen]);

  return (
    <div className="thumb" ref={ref}>
      {url ? <img src={url} alt="" draggable={false} /> : <span className="thumb-ext">{ext}</span>}
    </div>
  );
}
