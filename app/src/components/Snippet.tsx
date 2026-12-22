/** Renders an FTS snippet. Only the `<mark>` markers xms-core adds become highlights; everything
 * else (document text can contain anything, including HTML) is plain text. */
export function Snippet({ text }: { text: string }) {
  const parts = text.split(/(<mark>|<\/mark>)/);
  const out: React.ReactNode[] = [];
  let on = false;
  parts.forEach((p, i) => {
    if (p === "<mark>") on = true;
    else if (p === "</mark>") on = false;
    else if (p) out.push(on ? <mark key={i}>{p}</mark> : <span key={i}>{p}</span>);
  });
  return <>{out}</>;
}
