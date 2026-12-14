import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { QButton } from './QButton';

const buttonsCss = readFileSync(new URL('./buttons.module.css', import.meta.url), 'utf8');

/** The `width` and `height` the top-level rule for `.name` sets in buttons.module.css. */
function slotSize(name: string): string | undefined {
  const body = new RegExp(`^\\.${name} \\{([^}]*)\\}`, 'm').exec(buttonsCss)?.[1] ?? '';
  const width = /\bwidth: ([^;]+);/.exec(body)?.[1];
  const height = /\bheight: ([^;]+);/.exec(body)?.[1];
  return width && height ? `${width} x ${height}` : undefined;
}

/** The empty `aria-hidden` slots inside the rendered button, in order, with what stands between them. */
function slotsAround(html: string): { first: string; last: string; between: string } {
  const inner = /^<button[^>]*>(.*)<\/button>$/.exec(html)?.[1] ?? '';
  const slot = /<span class="([^"]*)" aria-hidden="true"><\/span>/g;
  const found = [...inner.matchAll(slot)];
  const first = found.at(0);
  const last = found.at(-1);
  return {
    first: first && first.index === 0 ? first[1] : '',
    last: last && last.index + last[0].length === inner.length ? last[1] : '',
    between: first && last ? inner.slice(first.index + first[0].length, last.index) : inner,
  };
}

describe('a button that reserves the busy spinner slot keeps its label centred', () => {
  it('draws the spinner in a slot the same size as the reserved one', () => {
    expect(slotSize('btnSpinnerReserve')).toBeDefined();
    expect(slotSize('btnSpinner')).toBe(slotSize('btnSpinnerReserve'));
  });

  for (const busy of [false, true]) {
    it(`balances the leading slot with an equal one after the label when ${busy ? 'busy' : 'idle'}`, () => {
      const html = renderToStaticMarkup(createElement(QButton, { reserveBusyWidth: true, busy }, 'Apply'));
      const { first, last, between } = slotsAround(html);
      expect(between).toBe('Apply');
      expect(first, 'leading slot').not.toBe('');
      expect(last, 'trailing slot').not.toBe('');
    });
  }

  it('leaves a button with an icon as icon and label, with no extra slot', () => {
    const html = renderToStaticMarkup(
      createElement(QButton, { reserveBusyWidth: true, icon: createElement('svg') }, 'Apply'),
    );
    expect(/^<button[^>]*><svg><\/svg>Apply<\/button>$/.test(html)).toBe(true);
  });
});

describe('button links', () => {
  it('opens external references in an isolated tab only when requested', () => {
    const href = 'https://example.org/';
    const link = (newTab: boolean) =>
      renderToStaticMarkup(createElement(QButton, { href, newTab }, 'Reference'));
    expect(link(true)).toContain('target="_blank"');
    expect(link(true)).toContain('rel="noopener noreferrer"');
    expect(link(false)).not.toMatch(/ (target|rel)=/);
    expect(renderToStaticMarkup(createElement(QButton, { newTab: true }, 'Save'))).not.toMatch(/ (target|rel)=/);
  });
});
