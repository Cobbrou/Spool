/// The option a listbox's type-ahead lands on (UX-13): the first label after
/// `from` that starts with `query`, wrapping around, case-insensitive. A query
/// of one repeated letter cycles through the labels starting with it, as in a
/// native `<select>`. `-1` when none matches.
export function typeahead(labels: string[], query: string, from: number): number {
  const q = query.toLowerCase();
  if (!q) return -1;
  const cycle = [...q].every((c) => c === q[0]);
  const needle = cycle ? q[0] : q;
  // A longer query refines the current match, a repeated letter moves past it.
  const start = cycle ? from + 1 : Math.max(from, 0);
  for (let i = 0; i < labels.length; i++) {
    const at = (start + i) % labels.length;
    if (labels[at].toLowerCase().startsWith(needle)) return at;
  }
  return -1;
}
