import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Inline, TypographyDiffSample } from '@/client/types';
import { buildChapterMarks } from '@/features/editReview/editReviewModel';
import type { EditTextMark } from '@/state/store/types';
import { InlineRuns } from './InlineRuns';

/** Text the reader sees: markup stripped, entities decoded. */
function visibleText(html: string): string {
  return html
    .replace(/<[^>]*>/g, '')
    .replace(/&quot;/g, '"')
    .replace(/&#x27;/g, "'")
    .replace(/&amp;/g, '&');
}

function render(inlines: Inline[], fallbackText: string, marks: EditTextMark[], showAfter: boolean): string {
  return visibleText(
    renderToStaticMarkup(
      createElement(InlineRuns, { inlines, fallbackText, footnoteLabel: 'Note', marks, showAfter }),
    ),
  );
}

// A paragraph with straight quotes, a -- dash, and a quote inside an emphasis.
const INLINES: Inline[] = [
  { type: 'text', data: '"Wait," she said -- ' },
  { type: 'emphasis', data: [{ type: 'text', data: '"no' }] },
  { type: 'text', data: '"' },
];
const SAMPLE: TypographyDiffSample = {
  node_id: 1,
  block_index: 0,
  location_kind: 'paragraph',
  before: '"Wait," she said -- "no"',
  after: '“Wait,” she said — “no”',
  count: 5,
  segments: [
    { text: '"', after: '“', ordinal: 0, marks: [{ leaf: [0], start: 0, end: 1 }] },
    { text: 'Wait,' },
    { text: '"', after: '”', ordinal: 1, marks: [{ leaf: [0], start: 6, end: 7 }] },
    { text: ' she said ' },
    { text: '--', after: '—', ordinal: 2, marks: [{ leaf: [0], start: 17, end: 19 }] },
    { text: ' ' },
    { text: '"', after: '“', ordinal: 3, marks: [{ leaf: [1, 0], start: 0, end: 1 }] },
    { text: 'no' },
    { text: '"', after: '”', ordinal: 4, marks: [{ leaf: [2], start: 0, end: 1 }] },
  ],
};

describe('Text view result of Smart Typography marks', () => {
  it('reads as the core result when showing the result, and as the current text otherwise', () => {
    const marks = buildChapterMarks([SAMPLE], 1, null, new Set())[0];
    expect(render(INLINES, SAMPLE.before, marks, true)).toBe(SAMPLE.after);
    expect(render(INLINES, SAMPLE.before, marks, false)).toBe(SAMPLE.before);
  });

  it('keeps an unticked change as it is, because it will not apply', () => {
    const marks = buildChapterMarks([SAMPLE], 1, null, new Set(['1:0:2']))[0];
    expect(render(INLINES, SAMPLE.before, marks, true)).toBe('“Wait,” she said -- “no”');
  });

  it('draws a change that spans several leaves once', () => {
    const spanning: TypographyDiffSample = {
      ...SAMPLE,
      before: 'a--b',
      after: 'a—b',
      count: 1,
      segments: [
        { text: 'a' },
        {
          text: '--',
          after: '—',
          ordinal: 0,
          marks: [
            { leaf: [0], start: 1, end: 2 },
            { leaf: [1, 0], start: 0, end: 1 },
          ],
        },
        { text: 'b' },
      ],
    };
    const runs: Inline[] = [
      { type: 'text', data: 'a-' },
      { type: 'emphasis', data: [{ type: 'text', data: '-b' }] },
    ];
    const marks = buildChapterMarks([spanning], 1, null, new Set())[0];
    expect(render(runs, 'a--b', marks, true)).toBe('a—b');
  });

  it('reads as the core result on the plain-text fallback too', () => {
    const plain: TypographyDiffSample = {
      ...SAMPLE,
      segments: SAMPLE.segments!.map((seg) => {
        const { marks: _marks, ...rest } = seg;
        return rest;
      }),
    };
    let offset = 0;
    plain.segments = plain.segments!.map((seg) => {
      const start = offset;
      offset += seg.text.length;
      return seg.after === undefined ? seg : { ...seg, plain_start: start, plain_end: offset };
    });
    const marks = buildChapterMarks([plain], 1, null, new Set())[0];
    expect(render([], SAMPLE.before, marks, true)).toBe(SAMPLE.after);
  });
});
