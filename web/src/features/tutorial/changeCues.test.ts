import { describe, expect, it } from 'vitest';
import type { BookDiagnostics, ChapterView, LineBounds, WidowOrphanIssue } from '@/client/types';
import { movedEndings, pageToReveal, sameBreaks, shownCues } from './changeCues';
import { SAMPLE_MANIFEST as M } from './manifest';
import { type ChangeCue, type CueContext, STEPS, type StepId, type TutorialSlice } from './steps';

const BOX: LineBounds = { left: 0.1, top: 0.1, width: 0.8, height: 0.05 };
const FIRST = 7;

function diagnostics(over: Partial<BookDiagnostics> = {}): BookDiagnostics {
  return {
    total_pages: 32,
    blank_verso_pages: [],
    estimated_spine_mm: 2,
    chapters: [],
    short_trailing_pages: [],
    widows_and_orphans: [],
    image_warnings: [],
    signature_plan: {} as BookDiagnostics['signature_plan'],
    ...over,
  } as BookDiagnostics;
}

function chapter(quote: string): ChapterView {
  return {
    node_id: FIRST,
    blocks: [
      { index: M.targets.markerBlock, kind: 'paragraph', text: M.markerParagraph },
      { index: M.targets.markerBlock + 1, kind: 'paragraph', text: `${quote[0]}We have not cared,${quote[1]} said Lord Canterville, and so on.` },
    ],
  } as unknown as ChapterView;
}

/** The store fields the cues read, with a compiled, current book. */
function slice(over: Partial<TutorialSlice> = {}): TutorialSlice {
  return {
    structure: { volumes: [{ first_node: FIRST }], tree: [] },
    activeChapter: null,
    compileState: 'ready',
    typographyPending: false,
    diagnostics: diagnostics(),
    volumeSettings: { layout: { widow_orphan_control: false, chapter_overrides: {} } },
    ...over,
  } as unknown as TutorialSlice;
}

function ctx(starter: TutorialSlice, over: Partial<CueContext> = {}): CueContext {
  return { starter, manifest: M, latched: 0, done: false, seenBreaks: [], ...over };
}

function cues(id: StepId, s: TutorialSlice, c: CueContext): readonly ChangeCue[] {
  return STEPS.find((step) => step.id === id)!.changeCues!(s, c);
}

const settings = (guard: boolean, overrides: Record<number, object> = {}) =>
  ({ layout: { widow_orphan_control: guard, chapter_overrides: overrides } }) as unknown as TutorialSlice['volumeSettings'];

describe('change cues', () => {
  it('every step that changes the book marks the change, or says why its result needs no mark', () => {
    const unmarked = STEPS.filter((step) => step.changesBook && !step.changeCues).map((step) => step.id);
    // `edit` changes the paragraph under the learner's cursor; `impose` shows its marked sheet.
    expect(unmarked).toEqual(['edit', 'impose']);
    expect(STEPS.filter((step) => !step.changesBook && step.changeCues)).toEqual([]);
  });

  it('marks the curled passage once Smart Typography has run, and only then', () => {
    const starter = slice({ activeChapter: chapter('""') });
    const curled = slice({ activeChapter: chapter('“”') });
    expect(cues('quotes', curled, ctx(starter, { latched: 0 }))).toEqual([]);
    expect(cues('quotes', starter, ctx(starter, { latched: 1 }))).toEqual([]);
    expect(cues('quotes', curled, ctx(starter, { latched: 1 }))).toEqual([
      { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: FIRST, block: M.targets.markerBlock + 1 } },
    ]);
  });

  it('marks the first printed page number where the core says it prints, once the step is done', () => {
    const folio = { page: 3, bounds: BOX };
    const typeset = slice({ diagnostics: diagnostics({ first_folio: folio }) });
    expect(cues('typeset', typeset, ctx(slice(), { latched: 3, done: true }))).toEqual([
      { key: 'folio', kind: 'folio', mode: 'here', anchor: folio },
    ]);
    expect(cues('typeset', typeset, ctx(slice(), { latched: 2 }))).toEqual([]);
    // No folio printed, or a stale compile: never a guessed spot.
    expect(cues('typeset', slice(), ctx(slice(), { latched: 3, done: true }))).toEqual([]);
    expect(cues('typeset', { ...typeset, compileState: 'compiling' }, ctx(slice(), { latched: 3, done: true }))).toEqual([]);
  });

  it('marks where each isolated line printed once the guard has put it back', () => {
    const seen: WidowOrphanIssue[] = [
      { page: 26, kind: 'widow', snippet: 'a', bounds: BOX },
      { page: 27, kind: 'orphan', snippet: 'b', bounds: BOX },
      { page: 12, kind: 'widow', snippet: 'c' },
    ];
    const guarded = slice({ volumeSettings: settings(true) });
    expect(cues('inspect', guarded, ctx(slice(), { seenBreaks: seen }))).toEqual([
      { key: 'widow-26', kind: 'widow', mode: 'gone', anchor: { page: 26, bounds: BOX } },
      { key: 'orphan-27', kind: 'orphan', mode: 'gone', anchor: { page: 27, bounds: BOX } },
    ]);
    // Guard off, pending compile, or the line still isolated: nothing claims a fix.
    expect(cues('inspect', slice(), ctx(slice(), { seenBreaks: seen }))).toEqual([]);
    expect(cues('inspect', { ...guarded, diagnostics: null }, ctx(slice(), { seenBreaks: seen }))).toEqual([]);
    const still = slice({ volumeSettings: settings(true), diagnostics: diagnostics({ widows_and_orphans: [seen[0]] }) });
    expect(cues('inspect', still, ctx(slice(), { seenBreaks: seen })).map((c) => c.key)).toEqual(['orphan-27']);
  });

  it('marks the short page before Tighten and the page the chapter now ends on after it, never both', () => {
    const short = { node_id: 4, title: 'Chapter II', page: 10, trailing_lines: 3, trailing_fill_ratio: 0.1, bounds: BOX };
    const metrics = (end: number) => ({
      node_id: 4, title: 'Chapter II', start_page: 4, end_page: end, page_span: end - 3, trailing_lines: 20, trailing_fill_ratio: 1,
    });
    const starter = slice({ diagnostics: diagnostics({ short_trailing_pages: [short], chapters: [metrics(10)] }) });
    expect(cues('endings', starter, ctx(starter, { latched: 1 }))).toEqual([]);
    expect(cues('endings', starter, ctx(starter, { latched: 2 }))).toEqual([
      { key: 'short-4', kind: 'short_page', mode: 'here', anchor: { page: 10, bounds: BOX }, facts: { lines: 3 } },
    ]);
    const tightened = slice({
      diagnostics: diagnostics({ chapters: [metrics(9)] }),
      volumeSettings: settings(false, { 4: { leading_delta_pt: -0.5, tracking_em: -0.01 } }),
    });
    expect(cues('endings', tightened, ctx(starter, { latched: 4, done: true }))).toEqual([
      { key: 'ending-4', kind: 'ending_moved', mode: 'here', anchor: { page: 9 }, facts: { lines: 3, from: 10, to: 9 } },
    ]);
  });

  it('gives every cue of one step a unique key', () => {
    const seen: WidowOrphanIssue[] = [26, 26, 27].map((page, i) => ({ page, kind: i === 1 ? 'orphan' : 'widow', snippet: '', bounds: BOX }));
    const keys = cues('inspect', slice({ volumeSettings: settings(true) }), ctx(slice(), { seenBreaks: seen })).map((c) => c.key);
    expect(new Set(keys).size).toBe(keys.length);
  });
});

describe('change cue lifetime', () => {
  const at = (key: string, page: number): ChangeCue => ({ key, kind: 'folio', mode: 'here', anchor: { page } });
  const block: ChangeCue = { key: 'quotes', kind: 'quotes', mode: 'here', anchor: { nodeId: FIRST, block: 2 } };

  it('hides only the cues the learner dismissed', () => {
    const all = [at('a', 3), at('b', 9)];
    expect(shownCues(all, [])).toBe(all);
    expect(shownCues(all, ['a']).map((c) => c.key)).toEqual(['b']);
  });

  it('turns to the first new page cue once, and never away from one already in view', () => {
    // Step 4: the canvas sits on the title page; the first number prints on page 3.
    expect(pageToReveal([at('folio', 3)], new Set(), 1, 32)).toBe(3);
    expect(pageToReveal([at('folio', 3)], new Set(['folio']), 1, 32)).toBeNull();
    // Page 3 shares the 2-3 spread with page 2: no turn.
    expect(pageToReveal([at('folio', 3)], new Set(), 2, 32)).toBeNull();
    expect(pageToReveal([at('a', 26), at('b', 12)], new Set(), 12, 32)).toBeNull();
    expect(pageToReveal([at('a', 26), at('b', 12)], new Set(), 1, 32)).toBe(26);
    // A cue in the Text view has no page to turn to.
    expect(pageToReveal([block], new Set(), 1, 32)).toBeNull();
  });

  it('treats the same isolated lines on the same pages as the ones already seen', () => {
    const line = (page: number, kind: 'widow' | 'orphan' = 'widow'): WidowOrphanIssue => ({ page, kind, snippet: String(page) });
    expect(sameBreaks(undefined, [])).toBe(false);
    expect(sameBreaks([line(26)], [{ ...line(26), snippet: 'other' }])).toBe(true);
    expect(sameBreaks([line(26)], [line(26, 'orphan')])).toBe(false);
    expect(sameBreaks([line(26)], [line(26), line(27)])).toBe(false);
  });

  it('puts the chapter whose short page was in view first and says when its old page stays blank', () => {
    const short = (node_id: number, page: number) =>
      ({ node_id, title: `Ch ${node_id}`, page, trailing_lines: 3, trailing_fill_ratio: 0.1 });
    const metrics = (node_id: number, end_page: number) =>
      ({ node_id, title: `Ch ${node_id}`, start_page: 1, end_page, page_span: 1, trailing_lines: 20, trailing_fill_ratio: 1 });
    const starter = {
      activeSpreadPage: 20,
      diagnostics: diagnostics({ short_trailing_pages: [short(4, 10), short(6, 21)] }),
    };
    const after = (recto: boolean) => ({
      diagnostics: diagnostics({ chapters: [metrics(4, 9), metrics(6, 20)], blank_verso_pages: [21] }),
      volumeSettings: { layout: { chapter_start: recto ? 'recto' : 'next_page' } } as unknown as TutorialSlice['volumeSettings'],
    });
    const fixed = { chapters: [4, 6] } as Parameters<typeof movedEndings>[2];
    expect(movedEndings(starter, after(true), fixed)).toEqual([
      { nodeId: 6, chapter: 'Ch 6', lines: 3, from: 21, to: 20, blank: true },
      { nodeId: 4, chapter: 'Ch 4', lines: 3, from: 10, to: 9, blank: false },
    ]);
    // Without right-hand openings a blank page is not this chapter's doing.
    expect(movedEndings(starter, after(false), fixed).map((m) => m.blank)).toEqual([false, false]);
  });
});
