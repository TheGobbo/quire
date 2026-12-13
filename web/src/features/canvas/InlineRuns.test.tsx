import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Inline } from '@/client/types';
import { InlineRuns } from './InlineRuns';

describe('InlineRuns', () => {
  it('renders every core Inline AST variant semantically', () => {
    const inlines: Inline[] = [
      { type: 'text', data: 'Start ' },
      {
        type: 'strong',
        data: [
          { type: 'text', data: 'bold ' },
          { type: 'emphasis', data: [{ type: 'text', data: 'nested' }] },
        ],
      },
      { type: 'text', data: ' H' },
      { type: 'subscript', data: '2' },
      { type: 'text', data: 'O' },
      { type: 'superscript', data: '1' },
      { type: 'line_break' },
      { type: 'ruby', data: { base: '漢字', annotation: 'かんじ' } },
      {
        type: 'footnote',
        data: [
          { type: 'text', data: 'See ' },
          { type: 'emphasis', data: [{ type: 'text', data: 'note' }] },
        ],
      },
    ];

    const html = renderToStaticMarkup(
      <InlineRuns inlines={inlines} fallbackText="fallback" footnoteLabel="Note" />,
    );
    expect(html).toContain('<strong>bold <em>nested</em></strong>');
    // A line break shows a ↵ marker that screen readers skip, then the break itself.
    expect(html).toMatch(/H<sub>2<\/sub>O<sup>1<\/sup><span class="[^"]*" aria-hidden="true">↵<\/span><br\/>/);
    expect(html).toContain('<ruby');
    expect(html).toContain('漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>');
    expect(html).toContain('data-testid="inline-footnote"');
    expect(html).toContain('Note');
    expect(html).toContain('See <em>note</em>');
  });

  it('falls back to plain text when inlines are omitted', () => {
    const html = renderToStaticMarkup(
      <InlineRuns inlines={null} fallbackText="Plain fallback" footnoteLabel="Note" />,
    );
    expect(html).toBe('Plain fallback');
  });
});
