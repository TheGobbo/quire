import { describe, expect, it } from 'vitest';
import type { Inline, TextFormat } from '@/client/types';
import { preformattedEditFormat, preformattedEditorText } from './preformattedText';

/** Small deterministic PRNG so the generated cases are stable across runs. */
function rng(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

const PIECES = [' ', '  ', '    ', 'x', 'if', '&lt;', '&amp;', '<b>', '</b>', '<i>a</i>', '<br/>', '　', 'é'];

const LEAVES: Inline[] = [
  { type: 'text', data: 'if (a < b && c)' },
  { type: 'text', data: '#include <stdio.h>' },
  { type: 'line_break' },
];
const STYLED: Inline[] = [
  { type: 'emphasis', data: [{ type: 'text', data: 'x' }] },
  { type: 'strong', data: [{ type: 'text', data: 'y' }] },
  { type: 'footnote', data: [{ type: 'text', data: 'n' }] },
  { type: 'superscript', data: '2' },
  { type: 'ruby', data: { base: '漢', annotation: 'kan' } },
];

describe('preformatted editor text', () => {
  it('shows every line break of canonical markup as one newline and keeps all else', () => {
    const next = rng(7);
    for (let n = 0; n < 300; n++) {
      let markup = '';
      const len = Math.floor(next() * 24);
      for (let i = 0; i < len; i++) markup += PIECES[Math.floor(next() * PIECES.length)];
      const shown = preformattedEditorText(markup);
      expect(shown).not.toContain('<br/>');
      expect(shown.split('\n').join('<br/>')).toBe(markup);
    }
  });

  it('edits plain exactly when the block holds only text and line breaks and no markup was picked', () => {
    const next = rng(11);
    const picks: Array<TextFormat | undefined> = [undefined, 'plain', 'markup'];
    for (let n = 0; n < 300; n++) {
      const inlines: Inline[] = [];
      const len = Math.floor(next() * 6);
      for (let i = 0; i < len; i++) inlines.push(LEAVES[Math.floor(next() * LEAVES.length)]);
      const styled = next() < 0.4;
      if (styled) {
        inlines.splice(Math.floor(next() * (inlines.length + 1)), 0, STYLED[Math.floor(next() * STYLED.length)]);
      }
      const picked = picks[Math.floor(next() * picks.length)];
      expect(preformattedEditFormat({ inlines }, picked)).toBe(
        !styled && picked !== 'markup' ? 'plain' : 'markup',
      );
    }
    expect(preformattedEditFormat({ inlines: null }, undefined)).toBe('markup');
  });
});
