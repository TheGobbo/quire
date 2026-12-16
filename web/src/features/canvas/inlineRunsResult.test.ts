import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Inline, ReadableBlock, TypographyDiffSample } from '@/client/types';
import { buildChapterMarks } from '@/features/editReview/editReviewModel';
import type { EditTextMark } from '@/state/store/types';
import { InlineRuns } from './InlineRuns';
import { CaptionRuns, ReadOnlyBlockContent } from './ReadOnlyBlockContent';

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
    // Struck through for the eye, and inside <del> so a screen reader reads it as removed too.
    expect(tags[0]).toMatch(/><del>very <\/del><\/mark>$/);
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
    for (const tag of tags) {
      expect(tag).toContain('data-ed-deleted=""');
      expect(tag).toContain('<del>-</del>');
    }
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
      // One stale mark hides every mark of the block: the text reads as it is now.
      for (const runs of [applied, shifted]) {
        expect(markTags(html(runs, '', marks, showAfter))).toEqual([]);
      }
      expect(render(applied, '', marks, showAfter)).toBe('“Wait,” she said -- "no"');
      expect(render(shifted, '', marks, showAfter)).toBe('Wait... "Wait," she said -- "no"');
    }
  });

  it('never draws half of a change whose first leaf was edited since the scan', () => {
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
    const marks = buildChapterMarks([spanning], 1, null, new Set())[0];
    // The later leaf still holds its dash, but the first leaf no longer holds its own.
    const edited: Inline[] = [
      { type: 'text', data: 'xa-' },
      { type: 'emphasis', data: [{ type: 'text', data: '-b' }] },
    ];
    expect(markTags(html(edited, 'xa--b', marks, true))).toEqual([]);
    expect(render(edited, 'xa--b', marks, true)).toBe('xa--b');
  });

  it('never curls quotes the wrong way after a quoted word was deleted', () => {
    const quotes: TypographyDiffSample = {
      ...SAMPLE,
      before: '"a" "b"',
      after: '“a” “b”',
      count: 4,
      segments: [
        { text: '"', after: '“', ordinal: 0, marks: [{ leaf: [0], start: 0, end: 1 }] },
        { text: 'a' },
        { text: '"', after: '”', ordinal: 1, marks: [{ leaf: [0], start: 2, end: 3 }] },
        { text: ' ' },
        { text: '"', after: '“', ordinal: 2, marks: [{ leaf: [0], start: 4, end: 5 }] },
        { text: 'b' },
        { text: '"', after: '”', ordinal: 3, marks: [{ leaf: [0], start: 6, end: 7 }] },
      ],
    };
    const marks = buildChapterMarks([quotes], 1, null, new Set())[0];
    const edited = '" "b"';
    expect(render([{ type: 'text', data: edited }], edited, marks, true)).toBe(edited);
    expect(render([], edited, marks, true)).toBe(edited);
  });

  it('checks a change spanning several leaves on the plain-text fallback as one span', () => {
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
          plain_start: 1,
          plain_end: 3,
          marks: [
            { leaf: [0], start: 1, end: 2 },
            { leaf: [1, 0], start: 0, end: 1 },
          ],
        },
        { text: 'b' },
      ],
    };
    const marks = buildChapterMarks([spanning], 1, null, new Set())[0];
    expect(render([], 'a--b', marks, true)).toBe('a—b');
    expect(markTags(html([], 'xa--b', marks, true))).toEqual([]);
    expect(render([], 'xa--b', marks, true)).toBe('xa--b');
  });
});

describe('review marks across a chapter', () => {
  const text = (data: string): Inline => ({ type: 'text', data });
  const caption: ReadableBlock = {
    index: 0,
    kind: 'image',
    text: '[Image: plate]: 🏮...',
    caption: '🏮...',
  };
  const before = '1. ...\n2. ...\n... | ...\n... | ...\n[Image: plate]:   🏮...  ';
  const quote: ReadableBlock = {
    index: 0, kind: 'blockquote', text: before,
    children: [
      { index: 0, kind: 'ordered_list', text: '1. ...\n2. ...', list_items: [
        [text('...')], [{ type: 'emphasis', data: [text('...')] }],
      ] },
      { index: 1, kind: 'table', text: '... | ...\n... | ...',
        table_headers: [[text('...')], [text('...')]],
        table_rows: [[[text('...')], [text('...')]]],
      },
      { index: 2, kind: 'blockquote', text: '[Image: plate]:   🏮...  ', children: [caption] },
    ],
  };
  const paths = [
    [0, 0, 0], [0, 1, 0, 0], [1, 0, 0, 0], [1, 0, 1, 0], [1, 1, 0, 0], [1, 1, 1, 0], [2, 0],
  ];
  const sample: TypographyDiffSample = {
    node_id: 1, block_index: 0, location_kind: 'blockquote',
    before, after: before.replaceAll('...', '…'), count: paths.length,
    segments: Array.from(before.matchAll(/\.\.\./g), (match, ordinal) => {
      const start = ordinal === 6 ? 4 : 0;
      return {
        ordinal, text: '...', after: '…', plain_start: match.index, plain_end: match.index + 3,
        marks: [{ leaf: paths[ordinal], start, end: start + 3 }],
      };
    }),
  };
  function draw(block: ReadableBlock, marks: EditTextMark[], showAfter: boolean) {
    return renderToStaticMarkup(createElement(ReadOnlyBlockContent, {
      block, marks, showAfter, footnoteLabel: 'Note', bookDir: 'ltr', sceneBreakGlyph: '*',
    }));
  }

  it('keeps repeated items, headers, cells and nested captions distinct in both views', () => {
    const skipped = new Set(['1:0:0', '1:0:3', '1:0:4']);
    for (const filtered of [false, true]) {
      const selected = filtered
        ? { ...sample, segments: sample.segments!.filter((s) => !skipped.has(`1:0:${s.ordinal}`)) }
        : sample;
      const marks = buildChapterMarks([selected], 1, '1:0:1', skipped)[0];
      for (const after of [true, false]) {
        const shown = draw(quote, marks, after);
        expect(visibleText(shown)).toBe(after ? '...……......…[Image: plate]: 🏮…' : '...'.repeat(6) + caption.text);
        expect(markTags(shown)).toHaveLength(filtered ? 4 : 7);
        expect(shown).toMatch(/<em><mark[^>]*aria-current="true"/);
        expect(shown).toContain('<thead>');
        expect(shown).toContain('<tbody>');
        const plain = draw({ ...quote, children: undefined }, marks, after);
        expect(visibleText(plain)).toBe(after ? '1. ...\n2. …\n… | ...\n... | …\n[Image: plate]:   🏮…  ' : before);
      }
    }
  });

  it('hides every mark of an enclosing block when a sibling has changed since the scan', () => {
    const marks = buildChapterMarks([sample], 1, null, new Set())[0];
    const changed = { ...quote, text: before.replace('...', 'new') };
    expect(markTags(draw(changed, marks, true))).toEqual([]);
  });

  it('projects raw caption leaves onto trimmed cards, including changes to hidden padding', () => {
    const edge = caption.text.length - caption.caption!.length;
    const item: TypographyDiffSample = {
      ...sample, location_kind: 'caption_override', count: 3,
      segments: [
        { ordinal: 0, text: '  ', after: '+', plain_start: edge, plain_end: edge, marks: [{ start: 0, end: 2 }] },
        { ordinal: 1, text: '...', after: '…', plain_start: edge + 2, plain_end: edge + 5, marks: [{ start: 4, end: 7 }] },
        { ordinal: 2, text: '  ', after: ' ', plain_start: edge + 5, plain_end: edge + 5, marks: [{ start: 7, end: 9 }] },
      ],
    };
    const marks = buildChapterMarks([item], 1, null, new Set())[0];
    for (const showAfter of [false, true]) {
      const shown = renderToStaticMarkup(createElement(CaptionRuns, {
        block: caption, marks, showAfter, footnoteLabel: 'Note',
      }));
      expect(visibleText(shown)).toBe(showAfter ? '+🏮…' : '🏮...');
    }
  });
});
