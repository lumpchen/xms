/** Find all occurrences of `query` in the visible text of `root` (across element boundaries) as DOM Ranges. */
export function collectTextRanges(root: HTMLElement, query: string, caseSensitive: boolean): Range[] {
  if (!query) return [];
  const nodes: { node: Text; start: number; end: number }[] = [];
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  let full = "";
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const node = n as Text;
    if (node.parentElement?.closest("script,style")) continue;
    const text = node.nodeValue ?? "";
    if (!text) continue;
    nodes.push({ node, start: full.length, end: full.length + text.length });
    full += text;
  }
  if (!nodes.length) return [];
  const hay = caseSensitive ? full : full.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  if (!needle) return [];
  const locate = (pos: number): { node: Text; offset: number } => {
    if (pos >= full.length) {
      const last = nodes[nodes.length - 1];
      return { node: last.node, offset: last.end - last.start };
    }
    for (const n of nodes) {
      if (pos >= n.start && pos < n.end) return { node: n.node, offset: pos - n.start };
    }
    const last = nodes[nodes.length - 1];
    return { node: last.node, offset: last.end - last.start };
  };
  const out: Range[] = [];
  let from = 0;
  while (out.length < 5000) {
    const i = hay.indexOf(needle, from);
    if (i < 0) break;
    const a = locate(i);
    const b = locate(i + needle.length);
    const r = document.createRange();
    try {
      r.setStart(a.node, a.offset);
      r.setEnd(b.node, b.offset);
      out.push(r);
    } catch {
      /* a boundary shifted between the text map and the DOM; skip that match */
    }
    from = i + Math.max(1, needle.length);
  }
  return out;
}

/** Paint all matches with CSS Custom Highlight API and the active one with a stronger colour. */
export function applyDomHighlights(ranges: Range[], active: number): boolean {
  const g = globalThis as unknown as { CSS?: { highlights?: Map<string, unknown> }; Highlight?: new () => { add: (r: Range) => void } };
  if (!g.CSS?.highlights || !g.Highlight) return false;
  const all = new g.Highlight();
  for (const r of ranges) all.add(r);
  g.CSS.highlights.set("xms-find", all);
  if (active >= 0 && ranges[active]) {
    const cur = new g.Highlight();
    cur.add(ranges[active]);
    g.CSS.highlights.set("xms-find-active", cur);
  } else {
    g.CSS.highlights.delete("xms-find-active");
  }
  return true;
}

export function clearDomHighlights() {
  const g = globalThis as unknown as { CSS?: { highlights?: Map<string, unknown> } };
  g.CSS?.highlights?.delete("xms-find");
  g.CSS?.highlights?.delete("xms-find-active");
}

export function scrollRangeIntoView(r: Range) {
  const el = r.startContainer.parentElement;
  el?.scrollIntoView({ block: "center", inline: "nearest" });
}
