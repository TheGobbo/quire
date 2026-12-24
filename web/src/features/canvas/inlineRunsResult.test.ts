import { readFileSync } from 'node:fs';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeAll, describe, expect, it, onTestFinished } from 'vitest';
import type { CoreCommand } from '@/client/generated/core';
import type {
  ChangeOccurrence, ChapterView, Inline, ReadableBlock, ReplaceReport, TypographyDiffSample,
} from '@/client/types';
import {
  buildChapterMarks, buildOccurrenceList, collectOccurrenceKeys, countChanges, settleBlocks,
} from '@/features/editReview/editReviewModel';
import { runCore } from '@/state/store/testRealCore';
import type { EditTextMark } from '@/state/store/types';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { InlineRuns } from './InlineRuns';
import { CaptionRuns, ReadOnlyBlockContent } from './ReadOnlyBlockContent';
import styles from './TextEditView.module.css';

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

/** The sides on which each mark has an edge. */
function edges(markup: string): string[] {
  return markTags(markup).map((tag) =>
    [tag.includes(styles.edHitOpenStart!) ? '' : 'start', tag.includes(styles.edHitOpenEnd!) ? '' : 'end'].join(' ').trim());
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

  it('draws what a pattern keeps on the run that holds it, as one change with no edge inside', () => {
    // `"(\w+ \w+) \w+"` replaced by `$1`: the bold quote goes, the emphasis stays, the tail goes.
    const kept: TypographyDiffSample = {
      ...SAMPLE,
      before: '"keep warm now" twice',
      after: 'keep warm twice',
      count: 1,
      segments: [
        {
          text: '"keep warm now"',
          after: 'keep warm',
          ordinal: 0,
          plain_start: 0,
          plain_end: 15,
          runs: [{ path: [1], text: 'keep ' }, { path: [2, 0], text: 'warm' }],
          marks: [
            { leaf: [0, 0], start: 0, end: 1 },
            { leaf: [1], start: 0, end: 5 },
            { leaf: [2, 0], start: 0, end: 4 },
            { leaf: [3], start: 0, end: 5 },
          ],
        },
        { text: ' twice' },
      ],
    };
    const runs: Inline[] = [
      { type: 'strong', data: [{ type: 'text', data: '"' }] },
      { type: 'text', data: 'keep ' },
      { type: 'emphasis', data: [{ type: 'text', data: 'warm' }] },
      { type: 'text', data: ' now" twice' },
    ];
    const marks = buildChapterMarks([kept], 1, null, new Set())[0];

    const after = html(runs, kept.before, marks, true);
    expect(visibleText(after)).toBe(kept.after);
    expect(after).toMatch(/<em><mark[^>]*>warm<\/mark><\/em>/);
    // The runs that still hold text close the change, though those around them lost theirs.
    expect(edges(after)).toEqual(['start', 'end']);

    const now = html(runs, kept.before, marks, false);
    expect(visibleText(now)).toBe(kept.before);
    expect(edges(now)).toEqual(['start', '', '', 'end']);

    // A caption has no runs, so its fallback draws the whole replacement once.
    expect(render([], kept.before, marks, true)).toBe(kept.after);
  });

  it('gives the current mark an edge on each side but where a letter or another mark touches it', () => {
    /** Every text of up to four characters: a match, a letter, a space or a line break. */
    const texts = ['a', 'b', ' ', '|'];
    for (const text of texts) if (text.length < 4) texts.push(...['a', 'b', ' ', '|'].map((char) => text + char));
    for (const text of texts) {
      // Formatting between two characters does not keep them apart.
      const runs = Array.from(text, (data, i): Inline => data === '|' ? { type: 'line_break' }
        : i % 2 ? { type: 'emphasis', data: [{ type: 'text', data }] } : { type: 'text', data });
      const found = [...text.matchAll(/a/g)].map((match) => match.index);
      for (const current of found) {
        const marks = found.map((i): EditTextMark => ({
          key: `1:0:${i}`, nodeId: 1, blockIndex: 0, ordinal: i, leaf: i % 2 ? [i, 0] : [i], start: 0, end: 1,
          skipped: false, current: i === current,
        }));
        const touched = (i: number, beside: number) =>
          i === current ? /[ab]/.test(text[beside] ?? '') : beside === current;
        expect(edges(html(runs, '', marks, false)), `"${text}" at ${current}`).toEqual(found.map((i) =>
          [touched(i, i - 1) ? '' : 'start', touched(i, i + 1) ? '' : 'end'].join(' ').trim()));
      }
    }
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

  it('checks a change that takes its note along against the text the note still holds', () => {
    // The change counts the note's brackets to its text, and its mark covers the leaf alone.
    const note: TypographyDiffSample = {
      ...DELETION,
      before: 'Bound [by hand] twice',
      after: 'Bound twice',
      segments: [
        { text: 'Bound' },
        { text: ' [by hand]', after: '', ordinal: 0, plain_start: 5, plain_end: 15, marks: [{ leaf: [1, 0], start: 0, end: 7 }] },
        { text: ' twice' },
      ],
    };
    const marks = buildChapterMarks([note], 1, null, new Set())[0];
    const paragraph = (inNote: string): Inline[] => [
      { type: 'text', data: 'Bound' },
      { type: 'footnote', data: [{ type: 'text', data: inNote }] },
      { type: 'text', data: ' twice' },
    ];
    expect(markTags(html(paragraph('by hand'), '', marks, true))).toHaveLength(1);
    for (const edited of ['in haste', 'by han', 'by machine']) {
      expect(markTags(html(paragraph(edited), '', marks, true)), edited).toEqual([]);
    }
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

/** A small deterministic generator, so a failure names the case that broke. */
function lcg(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

describe('review of a search, against the block the core leaves', () => {
  beforeAll(() => {
    initSync({ module: readFileSync('src/wasm-pkg/quire_wasm_bg.wasm') });
  });

  interface Search { find: string; replace: string; regex: boolean }

  const PARAGRAPH = 'x';
  const CODE = '```\nx\n```';

  /** One block in the real engine, with what a search shows there and what it leaves. */
  function openBlock(source = PARAGRAPH) {
    const engine = new WasmQuireSession();
    onTestFinished(() => engine.free());
    engine.import_source_named('a.md', new TextEncoder().encode(`# A\n\n${source}\n`));
    const run = <T,>(command: CoreCommand): T => runCore(engine, command);
    const inlines = (): Inline[] => run<ChapterView>({
      read_chapter: { node_id: 1, offset: 0, limit: 1, include_inlines: true },
    }).blocks[0]?.inlines ?? [];
    return async (
      markup: string, { find, replace, regex }: Search, skips: (key: string) => boolean = () => false,
      current: string | null = null,
    ) => {
      run({ edit_text: { edit_block: { node_id: 1, block_index: 0, new_text: markup, format: 'markup' } } });
      const written = inlines();
      const search = (dry_run: boolean, skip: ChangeOccurrence[]) => run<ReplaceReport>({ edit_text: { replace: {
        find, replace, dry_run, options: { case_sensitive: false, include_titles: false, regex, skip },
      } } });
      const { samples } = search(true, []);
      let keys = [...collectOccurrenceKeys(samples)];
      const skipped = keys.filter(skips);
      const settle = () => settleBlocks(
        samples, buildOccurrenceList(skipped), async (_, skip = []) => search(true, skip).samples,
      );
      // A reader can also leave out the changes that show up without the first ones.
      const more = [...collectOccurrenceKeys((await settle())!)].filter((key) => !keys.includes(key));
      skipped.push(...more.filter(skips));
      const shown = (await settle())!;
      keys = [...collectOccurrenceKeys(shown)];
      const marks = buildChapterMarks(shown, 1, current, new Set(skipped))[0] ?? [];
      const [now, after] = [false, true].map((showAfter) => html(written, '', marks, showAfter));
      const { replacements } = search(false, buildOccurrenceList(skipped));
      const counted = countChanges(shown) - skipped.filter((key) => keys.includes(key)).length;
      return {
        found: countChanges(samples), keys, skipped, more, counted, replacements, now: now!, after: after!,
        written: html(written, '', [], false), left: html(inlines(), '', [], false),
      };
    };
  }

  /** A line of text for each line on the page. */
  const lines = (markup: string) => visibleText(markup.replaceAll('<br/>', '\n')).split('\n');
  const marked = (markup: string) => markTags(markup).map(visibleText);

  it('marks a line break a search takes in, and ends the line only where the core still does', async () => {
    const review = openBlock();
    const verse = 'Roses are red,<br/><i>violets</i> are blue';
    for (const [search, nowMarks, afterMarks, afterLines] of [
      // A pattern that puts the space of the break back keeps the break.
      [{ find: String.raw`red,\s(\w+)`, replace: 'white, $1', regex: true },
        ['red,', '↵', 'violets'], ['white,', '↵', 'violets'], ['Roses are white,↵', 'violets are blue']],
      [{ find: String.raw`,\s`, replace: ' and ', regex: true },
        [',', '↵'], [' and', '↵'], ['Roses are red and↵', 'violets are blue']],
      [{ find: String.raw`\s`, replace: ' ', regex: true },
        [], [], ['Roses are red,↵', 'violets are blue']],
      [{ find: String.raw`\s`, replace: '_', regex: true },
        [' ', ' ', '↵', ' ', ' '], ['_', '_', '_', '_', '_'], ['Roses_are_red,_violets_are_blue']],
      // Plain text always takes its place, a space too, which changes nothing where a space was.
      [{ find: ' ', replace: ' ', regex: false }, ['↵'], [' '], ['Roses are red, violets are blue']],
      [{ find: 'red, violets', replace: 'white', regex: false },
        ['red,', '↵', 'violets'], ['white'], ['Roses are white are blue']],
      // A deletion shows all it removes, the break's sign with it.
      [{ find: ', violets', replace: '', regex: false },
        [',', '↵', 'violets'], [',', '↵', 'violets'], ['Roses are red,↵violets are blue']],
    ] as const) {
      const { now, after } = await review(verse, search);
      const name = `${search.find} -> ${search.replace}`;
      expect(marked(now), name).toEqual(nowMarks);
      expect(lines(now), name).toEqual(['Roses are red,↵', 'violets are blue']);
      expect(marked(after), name).toEqual(afterMarks);
      expect(lines(after), name).toEqual(afterLines);
    }
  });

  it('takes a ruby reading away with the text it is for', async () => {
    const review = openBlock();
    const markup = 'See <ruby>漢字<rt>かんじ</rt></ruby> here';
    for (const [find, replace, shown] of [
      ['字 here', '学', 'See 漢学(かんじ)'],
      ['See 漢字', 'Read', 'Read here'],
      ['漢字', '', 'See 漢字 here'],
    ] as const) {
      expect(visibleText((await review(markup, { find, replace, regex: false })).after), find).toBe(shown);
    }
  });

  it('draws text a group puts back with the formatting and the reading it was caught with', async () => {
    const review = openBlock();
    const rubies = '<ruby>生<rt>せい</rt></ruby> <ruby>生<rt>なま</rt></ruby>';
    const life = '生(せい)', raw = '生(なま)';
    const person = (base: string) => `<ruby>${base}<rt>ひと</rt></ruby>`;
    for (const [markup, find, replace, shown] of [
      [rubies, '^(生) (生)$', '$2', raw],
      [rubies, '^(生) (生)$', '$2 $1', `${raw} ${life}`],
      [rubies, '^(生) (生)$', '$1 $1', `${life} ${life}`],
      [rubies, '生$', '$0$0', `${life} ${raw}${raw}`],
      // Two rubies with one reading stay apart, and each half of the first keeps it.
      [person('大人') + person('人'), '(人)(人)', '$2$1', '大(ひと)人(ひと)人(ひと)'],
      ['word <i>word</i>', '(word) (word)', '$2', '<em>word</em>'],
      ['word <i>word</i>', '(word) (word)', '$2 $1', '<em>word</em> word'],
      ['<b>Red<br/>ink</b> dry', String.raw`(\w+)(\s)(\w+) (\w+)`, '$4$2$1', 'dry<strong>↵<br/>Red</strong>'],
    ] as const) {
      const { after, left } = await review(markup, { find, replace, regex: true });
      const name = `${replace} in ${markup}`;
      const drawn = after.replace(/<\/?mark[^>]*>/g, '');
      expect(drawn, name).toBe(left);
      // Only the tags of rubies and signs carry classes, which say nothing here.
      expect(drawn.replace(/<\/?(?:ruby|rp|rt|span)[^>]*>/g, ''), name).toBe(shown);
    }
  });

  it('takes a note away with the last of its text, and only then', async () => {
    const review = openBlock();
    const markup = 'Bound<fn>by hand</fn> twice';
    const words: Search = { find: String.raw`by |hand`, replace: '', regex: true };
    const badge = (view: string) => view.match(/<span[^>]*inline-footnote[^>]*>/)![0];

    const gone = await review(markup, words);
    expect(gone.keys).toHaveLength(2);
    expect(badge(gone.after)).toContain('data-ed-deleted=""');
    expect(gone.after).toMatch(/<del><span[^>]*>Note<\/span><\/del>/);
    expect(gone.left).toBe('Bound twice');

    const [first] = gone.keys;
    const stays = await review(markup, words, (key) => key === first);
    expect(badge(stays.after)).not.toContain('data-ed-deleted');
    expect(visibleText(stays.left)).toBe('BoundNoteby  twice');
  });

  it('takes the line of a note away with it at an edge of code, where no blank line is kept', async () => {
    const review = openBlock(CODE);
    for (const [markup, struck, left] of [
      ['<fn>head</fn><br/>body', ['head', '↵'], 'body'],
      ['body<br/><fn>head</fn>', ['↵', 'head'], 'body'],
      ['top<br/><fn>head</fn><br/>body', ['head'], 'top↵\n↵\nbody'],
    ] as const) {
      const shown = await review(markup, { find: 'head', replace: '', regex: false });
      expect(marked(shown.after), markup).toEqual(struck);
      expect(lines(kept(shown.after)).join('\n'), markup).toBe(left);
      expect(kept(shown.after), markup).toBe(kept(shown.left));
    }
  });

  it('marks an unticked change also in the blank lines of code that go with a ticked one', async () => {
    const review = openBlock(CODE);
    const ordinal = (text: string) => /1:0:(\d+)/.exec(text)![1]!;
    /** The number and the text of the change at each of `tags`. */
    const changes = (tags: string[]) => tags.map((tag) => ordinal(tag) + visibleText(tag));
    const columns = ' '.repeat(8);
    for (const [markup, find, replace, ticked, inNow, inAfter, left] of [
      ['a<br/>body', 'a| ', '', '0', ['0a', '1↵'], ['0a', '1↵'], 'body'],
      ['body<br/>a', 'a| ', '', '1', ['0↵', '1a'], ['0↵', '1a'], 'body'],
      ['a  <br/>body', 'a| ', '', '02', ['0a', '1 ', '2 ', '3↵'], ['0a', '1 ', '2 ', '3↵'], 'body'],
      // The unticked one has more text, which stays.
      ['a<br/>body', String.raw`a|\sb`, '', '0', ['0a', '1↵', '1b'], ['0a', '1↵', '1b'], 'body'],
      // The ticked one leaves text.
      ['body<br/> a', String.raw`(y)\s|\s|a`, '$1 ', '02', ['0y', '0↵', '1 ', '2a'], ['0y', '1 ', '2a'], 'body'],
      // Without the breaks a tab over the columns is a change too, and would take both of them.
      [`a${columns}<br/><br/>b`, String.raw` {8}|a|\s(b)|\s`, '$1\t', '0',
        ['0a', `1${columns}`, '2↵', '3↵', '3b'], ['0a', `1${columns}`, '2↵', '3↵', '3b'], 'b'],
    ] as const) {
      const name = `${find} -> ${replace} in ${markup}`;
      for (const active of new Set(inNow.map((change) => change[0]!))) {
        const shown = await review(
          markup, { find, replace, regex: true }, (key) => !ticked.includes(ordinal(key)), `1:0:${active}`,
        );
        for (const [view, marks] of [[shown.now, inNow], [shown.after, inAfter]] as const) {
          const tags = markTags(view);
          expect(changes(tags), name).toEqual(marks);
          expect(changes(tags.filter((tag) => tag.includes('aria-current="true"'))), name)
            .toEqual(marks.filter((change) => change[0] === active));
        }
        expect(kept(shown.after), name).toBe(kept(shown.left));
        expect(visibleText(shown.left), name).toBe(left);
      }
    }
  });

  it('opens the current mark beside results and struck text too, and keeps it whole at both ends of a note', async () => {
    const [paragraph, code] = [openBlock(), openBlock(CODE)];
    for (const [review, markup, find, replace, current, inNow, inAfter = inNow] of [
      [paragraph, 'The colour of colours', 'our', 'or', 0, ['end', 'start end']],
      [paragraph, 'mama', 'm|a', 'w', 1, ['start', '', 'end', 'start end']],
      // The badge and the padding of a note leave room for a ring.
      [paragraph, 'glue<fn>hide</fn>, then', 'glue|hide', 'x', 0, ['start end', 'start end']],
      [paragraph, 'glue<fn>hide</fn>, then', 'glue|hide', 'x', 1, ['start end', 'start end']],
      // A break ends its line, until it goes with the letter before it.
      [code, 'a<br/>body', 'a| ', '', 1, ['start', 'end'], ['start', '']],
    ] as const) {
      const { now, after } = await review(markup, { find, replace, regex: true }, undefined, `1:0:${current}`);
      expect(edges(now), `${find} in ${markup}`).toEqual(inNow);
      expect(edges(after), `${find} in ${markup}`).toEqual(inAfter);
    }
  });

  it('counts and draws what applying any choice of matches leaves, where some undo each other', async () => {
    const review = openBlock();
    // "aaa" is two matches: one puts in the letter that the other takes out.
    const search: Search = { find: 'a(a)?|Z', replace: '$1$1$1', regex: true };
    const ordinal = (key: string) => Number(key.split(':')[2]);
    const nothingLeft: string[] = [];
    for (const markup of ['Zaaa', 'aaa.Zaaa', 'Z<fn>aaa</fn>', 'Z<i>aaa</i>', 'Zaa<i>a</i>']) {
      const { found } = await review(markup, search);
      for (let left = 0; left < 2 ** found; left += 1) {
        const shown = await review(markup, search, (key) => Boolean(left & (1 << ordinal(key))));
        const name = `${markup} without ${shown.skipped.map(ordinal)}`;
        expect(shown.counted, name).toBe(shown.replacements);
        expect(kept(shown.after), name).toBe(kept(shown.left));
        // An unticked match stays in the list, to be ticked again.
        expect(shown.keys, name).toEqual(expect.arrayContaining(shown.skipped));
        if (!shown.counted && shown.skipped.length < found) nothingLeft.push(name);
      }
    }
    // In the last text the letters differ in their formatting, so there the pair is a change.
    expect(nothingLeft).toEqual([
      'Zaaa without 0', 'aaa.Zaaa without 2', 'aaa.Zaaa without 0,1,2', 'aaa.Zaaa without 2,3,4',
      'Z<fn>aaa</fn> without 0', 'Z<i>aaa</i> without 0',
    ]);
  });

  it('keeps text that a change moves inside its own item, cell or quote', () => {
    const engine = new WasmQuireSession();
    onTestFinished(() => engine.free());
    engine.import_source_named('a.md', new TextEncoder().encode([
      '# A', '- one *two*\n- plain **bold** end', '| a *b* | c |\n| --- | --- |\n| **d** e | f *g* |',
      '> Said *so* twice\n>\n> > And *again* here',
    ].join('\n\n')));
    const blocks = () => runCore(engine, {
      read_chapter: { node_id: 1, offset: 0, limit: 20, include_inlines: true },
    }).blocks as ReadableBlock[];
    const draw = (block: ReadableBlock, marks: EditTextMark[]) => renderToStaticMarkup(
      createElement(ReadOnlyBlockContent, {
        block, marks, showAfter: true, footnoteLabel: 'Note', bookDir: 'ltr', sceneBreakGlyph: '*',
      }),
    );
    const before = blocks();
    expect(before.map((block) => block.kind)).toEqual(['unordered_list', 'table', 'blockquote']);
    const search = (dry_run: boolean): ReplaceReport => runCore(engine, { edit_text: { replace: {
      find: String.raw`(\w+) (\w+)`, replace: '$2 $1', dry_run,
      options: { case_sensitive: false, include_titles: false, regex: true },
    } } });
    const marks = buildChapterMarks(search(true).samples, 1, null, new Set());
    search(false);
    const after = blocks();
    for (const [index, block] of before.entries()) {
      expect(markTags(draw(block, marks[index]!)).length, block.kind).toBeGreaterThan(2);
      expect(kept(draw(block, marks[index]!)), block.kind).toBe(draw(after[index]!, []));
    }
  });

  const RUNS = ['Sewn', ' ', '  ', 'in ', '12', '. ', ', ', '"', 'é', '漢字', '𝒜b', '-', '(', ')', 'a a'];
  const SEARCHES: [find: string, regex: boolean][] = [
    [String.raw`\s+`, true], [String.raw`\s`, true], [String.raw`(\w+) (\w+)`, true], ['.+', true],
    [String.raw`[^\w\s]+`, true], ['"([^"]*)"', true], [String.raw`(\w+)\s(\w*)`, true], [String.raw`(\w+)(\W*)$`, true],
    [' ', false], ['  ', false], ['a a', false], ['in ', false], [', ', false], ['漢字', false], [' S', false],
  ];
  const REPLACEMENTS = [
    '', '$0', '$1', '$2', '$2 $1', '$2$1', '[$0]', '[$2]', 'x', '$1$1', ' ', '  ', 'x y', '$1\t', '\t',
  ];

  /** What stays once struck text and notes are gone, the marks are lifted and equal runs are joined. */
  function kept(markup: string): string {
    let out = markup.replace(/<mark[^>]*data-ed-deleted.*?<\/mark>/g, '').replace(/<\/?mark[^>]*>/g, '');
    for (let last = ''; last !== out;) {
      last = out;
      out = out
        .replace(/<(\w+)[^<>/]*><\/\1>|<\/(em|strong|sup|sub)><\2>/g, '')
        .replace(/<span[^>]*data-ed-deleted[^>]*><del><span[^>]*>Note<\/span><\/del><\/span>/g, '');
    }
    return out;
  }

  it.each([['a paragraph', PARAGRAPH], ['a code block', CODE]])('shows any change in formatted text as applying it leaves %s', async (_, source) => {
    const review = openBlock(source);
    const rand = lcg(7);
    const below = (n: number) => Math.floor(rand() * n);
    const pick = <T,>(from: readonly T[]) => from[below(from.length)]!;
    // A tab in place of the spaces of a column can leave the next one where it is, and blank text that
    // is unticked can go with the words around it.
    const inColumns = () => source === CODE && below(2) === 0;
    const inCode = [[String.raw`(\w) +`, true, '$1\t'], [String.raw`\S+|\s`, true, '']] as const;
    const column = () => pick(['a', 'b', 'cd']) + ' '.repeat(1 + below(8));
    const text = () => Array.from({ length: 1 + below(3) }, inColumns() ? column : () => pick(RUNS)).join('');
    const passage = (depth: number, inNote = false): string => Array.from({ length: 1 + below(5) }, () => {
      switch (below(depth ? 9 : 6)) {
        case 3: return '<br/>';
        case 4: return '<ruby>漢字<rt>かんじ</rt></ruby>';
        case 5: return pick(['<sup>12</sup>', '<sub>a a</sub>']);
        case 6: return `<i>${passage(depth - 1, inNote)}</i>`;
        case 7: return `<b>${passage(depth - 1, inNote)}</b>`;
        case 8: return inNote ? text() : `<fn>See ${passage(depth - 1, true)}</fn>`;
        default: return text();
      }
    }).join('');
    let compared = 0;
    let appeared = 0;
    let taken = 0;
    for (let round = 0; round < 500; round += 1) {
      const markup = passage(2);
      const [find, regex, replace] = inColumns()
        ? pick(inCode) : [...pick(SEARCHES), pick(REPLACEMENTS)] as const;
      const some = below(2) === 1;
      const shown = await review(markup, { find, replace, regex }, () => some && below(3) === 0);
      const name = `${regex ? 'pattern' : 'text'} "${find}" -> "${replace}" in ${markup}`;
      expect(kept(shown.now), name).toBe(kept(shown.written));
      expect(kept(shown.after), name).toBe(kept(shown.left));
      expect(shown.counted, name).toBe(shown.replacements);
      for (const key of shown.keys) {
        for (const view of [shown.now, shown.after]) expect(view, name).toContain(`data-ed-mark-key="${key}"`);
      }
      compared += Number(shown.keys.length > 0);
      appeared += Number(shown.more.length > 0);
      taken += Number(markTags(shown.after).some((tag) =>
        tag.includes('data-ed-deleted') && shown.skipped.some((key) => tag.includes(`"${key}"`))));
    }
    expect(compared).toBeGreaterThan(250);
    expect([appeared, taken].map((rounds) => rounds > 0)).toEqual([source === CODE, source === CODE]);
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
