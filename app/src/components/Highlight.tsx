/** Splits a search query into the words worth highlighting (quotes dropped, duplicates removed). */
export function queryTerms(query: string): string[] {
  const words = query.replace(/["']/g, " ").split(/\s+/).filter(Boolean);
  return [...new Set(words.map((w) => w.toLowerCase()))];
}

/** Plain text with every occurrence of the query terms wrapped in `<mark>` (case-insensitive).
 * Built from React nodes, never HTML, so file names can contain anything. */
export function Highlight({ text, terms }: { text: string; terms: string[] }) {
  if (terms.length === 0) return <>{text}</>;
  const lower = text.toLowerCase();
  // lower-casing can change the length for a few scripts; then the offsets would be wrong
  if (lower.length !== text.length) return <>{text}</>;
  const on = new Array<boolean>(text.length).fill(false);
  for (const t of terms) {
    for (let at = lower.indexOf(t); at !== -1 && t; at = lower.indexOf(t, at + t.length)) {
      on.fill(true, at, at + t.length);
    }
  }
  const out: React.ReactNode[] = [];
  let start = 0;
  for (let i = 1; i <= text.length; i++) {
    if (i === text.length || on[i] !== on[start]) {
      const part = text.slice(start, i);
      out.push(on[start] ? <mark key={start}>{part}</mark> : <span key={start}>{part}</span>);
      start = i;
    }
  }
  return <>{out}</>;
}
