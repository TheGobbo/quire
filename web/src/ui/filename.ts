interface SharedEdges {
  start: number;
  end: number;
}

/** In each sort order a longest shared prefix or suffix is always present on a neighbor. */
export function filenameEdges(names: readonly string[]): ReadonlyMap<string, SharedEdges> {
  const edges = new Map(names.map((name) => [name, { start: 0, end: 0 }]));
  for (const edge of ['start', 'end'] as const) {
    const ordered = Array.from(edges, ([name, shared]) => ({
      key: edge === 'start' ? name : name.split('').reverse().join(''),
      shared,
    })).sort((a, b) => a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
    for (let i = 1; i < ordered.length; i++) {
      const a = ordered[i - 1];
      const b = ordered[i];
      let n = 0;
      while (n < a.key.length && a.key[n] === b.key[n]) n++;
      a.shared[edge] = Math.max(a.shared[edge], n);
      b.shared[edge] = n;
    }
  }
  return edges;
}

const graphemes = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter() : null;
const words = graphemes && new Intl.Segmenter(undefined, { granularity: 'word' });

/** Called only on overflow. A null result asks the row to wrap the complete name. */
export function fitFilename(
  name: string,
  shared: SharedEdges,
  width: number,
  measure: (text: string) => number,
  fixed: boolean,
): string | null {
  if (!graphemes) return null;
  const cuts = Array.from(graphemes.segment(name), ({ index }) => index);
  const count = cuts.length;
  cuts.push(name.length);

  // Search the number of visible graphemes, balancing the ends after reserving each minimum.
  function fit(head: number, tail: number, middle?: [number, number]) {
    let low = head + tail;
    let high = count - 1;
    let result;
    const gap = middle ? `…${name.slice(cuts[middle[0]], cuts[middle[1]])}…` : '…';
    while (low <= high) {
      const keep = Math.floor((low + high) / 2);
      const before = Math.max(head, Math.min(Math.ceil(keep / 2), keep - tail));
      const after = count - keep + before;
      const left = cuts[before];
      const right = cuts[after];
      const separated = !middle || (before < middle[0] && after > middle[1]);
      const text = name.slice(0, left) + gap + name.slice(right);
      if (separated && measure(text) <= width) {
        result = { left, right, text };
        low = keep + 1;
      } else high = keep - 1;
    }
    return result;
  }

  const balanced = fit(1, 1);
  if (!balanced || balanced.left > shared.start || name.length - balanced.right > shared.end) {
    return balanced?.text ?? null;
  }

  // Keep the differentiating word together. A windowed row cannot wrap, so only there
  // show an isolated middle if the word cannot fit alongside either end.
  const difference = cuts.findIndex((offset) => offset > shared.start) - 1;
  const word = words?.segment(name).containing(shared.start);
  const start = word?.index ?? shared.start;
  const end = Math.max(name.length - shared.end, start + (word?.segment.length ?? 1));
  const first = cuts.indexOf(start);
  const last = cuts.findIndex((offset) => offset >= end);
  if (difference < 0 || first < 0 || last < 1) return fixed ? balanced.text : null;
  const dot = name.lastIndexOf('.');
  const suffix = cuts.findIndex((offset) => offset >= Math.max(dot, balanced.right));
  const shifted = fit(1, count - first) ?? fit(last, count - suffix);
  if (shifted || !fixed) return shifted?.text ?? null;
  const distinct = fit(1, 1, [first, last]) ?? fit(1, 1, [difference, difference + 1]);
  return distinct?.text ?? balanced.text;
}
