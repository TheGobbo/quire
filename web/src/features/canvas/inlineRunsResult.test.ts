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

function html(inlines: Inline[], fallbackText: string, marks: EditTextMark[], showAfter: boolean): string {
  return renderToStaticMarkup(
    createElement(InlineRuns, { inlines, fallbackText, footnoteLabel: 'Note', marks, showAfter }),
  );
}

function render(inlines: Inline[], fallbackText: string, marks: EditTextMark[], showAfter: boolean): string {
  return visibleText(html(inlines, fallbackText, marks, showAfter));
}

/** Every `<mark>` element of the markup, opening tag and content. */
function markTags(markup: string): string[] {
  return markup.match(/<mark[^>]*>.*?<\/mark>/g) ?? [];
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

  // Find & Replace with an empty Replace field: the core's replacement is ''.
  const DELETION: TypographyDiffSample = {
    node_id: 1,
    block_index: 0,
    location_kind: 'paragraph',
    before: 'a very very old house',
    after: 'a very old house',
    count: 1,
    segments: [
      { text: 'a very ' },
      { text: 'very ', after: '', ordinal: 0, marks: [{ leaf: [0], start: 7, end: 12 }] },
      { text: 'old house' },
    ],
  };

  it('draws a deletion as its removed text struck through, still a mark you can find and click', () => {
    const marks = buildChapterMarks([DELETION], 1, '1:0:0', new Set())[0];
    const tags = markTags(html([{ type: 'text', data: DELETION.before }], DELETION.before, marks, true));
    expect(tags).toHaveLength(1);
    expect(tags[0]).toContain('data-ed-mark-key="1:0:0"');
    expect(tags[0]).toContain('data-ed-result=""');
    expect(tags[0]).toContain('data-ed-deleted=""');
    expect(tags[0]).toMatch(/>very <\/mark>$/);
  });

  it('strikes every leaf of a deletion that spans several leaves', () => {
    const spanning: TypographyDiffSample = {
      ...DELETION,
      before: 'a--b',
      after: 'ab',
      segments: [
        { text: 'a' },
        {
          text: '--',
          after: '',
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
    const tags = markTags(html(runs, 'a--b', marks, true));
    expect(tags).toHaveLength(2);
    for (const tag of tags) expect(tag).toContain('data-ed-deleted=""');
  });

  it('never draws marks from an older scan on text that has changed since', () => {
    const marks = buildChapterMarks([SAMPLE], 1, null, new Set())[0];
    // The first quote pair was applied, so every later change sits at other offsets now.
    const applied: Inline[] = [
      { type: 'text', data: '“Wait,” she said -- ' },
      { type: 'emphasis', data: [{ type: 'text', data: '"no' }] },
      { type: 'text', data: '"' },
    ];
    const shifted: Inline[] = [{ type: 'text', data: 'Wait... "Wait," she said -- "no"' }];
    for (const showAfter of [true, false]) {
      // Unchanged leaves keep their marks; a leaf whose text moved draws none.
      expect(render(applied, '', marks, showAfter)).toBe(
        showAfter ? '“Wait,” she said — “no”' : '“Wait,” she said -- "no"',
      );
      expect(markTags(html(shifted, '', marks, showAfter))).toEqual([]);
      expect(render(shifted, '', marks, showAfter)).toBe('Wait... "Wait," she said -- "no"');
    }
  });
});
