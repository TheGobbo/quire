import { describe, expect, it } from 'vitest';
import { makeEpubReport } from '@/state/store/testHarness';
import type { LeafNodeEntry } from '@/state/structureTree';
import {
  applySuggestedSplits,
  bookHoldingChapter,
  bookRange,
  buildInitialSplitDraft,
  buildLeafGroupMap,
  canSplitHereAtLeaf,
  checkBoundaryLegality,
  computeLegalPositions,
  currentBookSpecs,
  draftSubtitlePattern,
  draftToSpecs,
  edgeMoveAtLeaf,
  excludeBookFromDraft,
  mergeBookIntoPrev,
  shownSuggestion,
  splitAtLeaf,
  splitDraftsEqual,
  stepSplitBoundary,
  toggleLeafPrint,
  type SplitDraft,
} from './splitsModel';

function makeLeaves(count: number): LeafNodeEntry[] {
  return Array.from({ length: count }, (_, i) => ({
    node: {
      id: i + 1,
      kind: 'chapter' as const,
      title: `Chapter ${i + 1}`,
      word_count: 1000,
      block_count: 10,
      can_merge_with_previous: i > 0,
      children: [],
    },
    ancestors: [],
  }));
}

describe('splitsModel', () => {
  it.each([
    ['Book {n}', 'Book 2'],
    ['Buch {n}', 'Buch 2'],
    ['Livro {n}', 'Livro 2'],
    ['Livre {n}', 'Livre 2'],
    ['Libro {n}', 'Libro 2'],
    ['{volume} · {n}/{total}', 'Autumn · 2/3'],
  ])('keeps %s across edits and treats identical typed text as a literal', (pattern, printed) => {
    const report = makeEpubReport();
    const leaves = makeLeaves(6);
    const [book] = report.volumes;
    report.volumes = [
      { ...book, node_ids: [1, 2], subtitle: printed },
      { ...book, volume_id: 2, node_ids: [3, 4], subtitle: printed, subtitle_pattern: pattern },
      { ...book, volume_id: 3, node_ids: [5, 6], subtitle: null },
    ];
    const { draft } = buildInitialSplitDraft(report, leaves, 'Other {n}');
    const request = currentBookSpecs(report.volumes, 'Other {n}');
    expect(request.subtitlePattern).toBe(pattern);
    expect(request.specs.map((s) => s.subtitle)).toEqual([printed, undefined, '']);
    const subtitles = (next: SplitDraft) => {
      expect(draftSubtitlePattern(next, draft, report.volumes)).toBe(pattern);
      return draftToSpecs(next, leaves, report.title).map((s) => s.subtitle);
    };
    expect(subtitles(splitAtLeaf(draft, 1, report.title))).toEqual([printed, undefined, undefined, '']);
    expect(subtitles(mergeBookIntoPrev(draft, 2))).toEqual([printed, undefined]);
    expect(subtitles(excludeBookFromDraft(draft, 0, leaves))).toEqual([undefined, '']);
    expect(subtitles(applySuggestedSplits(draft, [1, 2], leaves, report.title, ''))).toEqual([printed, undefined]);
  });

  it('restores excluded openers in their own books until a new split moves them', () => {
    const report = makeEpubReport();
    const leaves = makeLeaves(12);
    const [book] = report.volumes;
    report.volumes = [[1, 2], [7, 8], [10, 11, 12]].map((node_ids, i) => ({
      ...book, volume_id: i + 1, node_ids,
    }));
    const draftForReport = () => buildInitialSplitDraft(report, leaves, 'Book {n}').draft;
    const printed = (draft: SplitDraft) =>
      draftToSpecs(draft, leaves, report.title).map((spec) => spec.node_ids);
    const includeAll = (draft: SplitDraft) => printed({ ...draft, excludedIds: new Set() });
    expect(draftForReport().splitIndices).toEqual([6, 9]);
    report.excluded_openers = { 2: 5, 3: 9 };
    const draft = draftForReport();
    expect(printed(draft)).toEqual(report.volumes.map((v) => v.node_ids));
    expect(includeAll(draft)).toEqual([[1, 2, 3, 4], [5, 6, 7, 8], [9, 10, 11, 12]]);
    expect(printed(toggleLeafPrint(draft, 4, leaves)!)).toEqual([[1, 2], [5, 7, 8], [10, 11, 12]]);
    const moved = applySuggestedSplits(draft, [1, 8, 11], leaves, report.title, '');
    expect(includeAll(moved)).toEqual([[1, 2, 3, 4, 5, 6, 7], [8, 9, 10], [11, 12]]);
  });

  it.each([
    ['a title page', [true, false]],
    ['other listed pages', [false, false]],
    ['only title pages', [true, true]],
  ])('keeps every listed node out of a book given by its range, with %s', (_, titlePages) => {
    const report = makeEpubReport();
    const leaves = makeLeaves(6);
    const [book] = report.volumes;
    report.volumes = [{ ...book, node_ids: [], first_node: 1, last_node: 6, node_count: 4 }];
    report.boilerplate_candidates = titlePages.map((skip, i) => ({
      node_id: i + 1, title: `Front ${i + 1}`, kind: 'front_matter' as const, word_count: 20,
      reason: 'listed', skip_in_bulk_exclusion: skip,
    }));
    const { draft } = buildInitialSplitDraft(report, leaves, 'Book {n}');
    expect(draftToSpecs(draft, leaves, report.title).map((spec) => spec.node_ids)).toEqual([[3, 4, 5, 6]]);
  });

  it('leaves a single book unnumbered unless the binder set a pattern for it', () => {
    const report = makeEpubReport();
    const leaves = makeLeaves(2);
    const [book] = report.volumes;
    const pattern = 'Livre {n}';
    const { draft } = buildInitialSplitDraft(report, leaves, pattern);
    expect(draftSubtitlePattern(draft, draft, report.volumes)).toBeUndefined();
    expect(draftSubtitlePattern(splitAtLeaf(draft, 1, report.title), draft, report.volumes)).toBe(pattern);
    report.volumes = [1, 2].map((id) => ({
      ...book, volume_id: id, node_ids: [id], subtitle_pattern: pattern,
    }));
    const { draft: two } = buildInitialSplitDraft(report, leaves, 'Book {n}');
    const one = mergeBookIntoPrev(two, 1);
    expect(draftSubtitlePattern(one, two, report.volumes)).toBeUndefined();
    const custom = { ...one, subtitlePattern: '{volume}' };
    expect(draftSubtitlePattern(custom, two, report.volumes)).toBe('{volume}');
    expect(draftSubtitlePattern(one, one, [report.volumes[0]])).toBe(pattern);
  });

  it('does not infer a pattern or silently change numbers in an older archive', () => {
    const [book] = makeEpubReport().volumes;
    const existing = ['Book 1', 'Book 2'].map((subtitle, i) => ({
      ...book, volume_id: i + 1, subtitle, node_ids: [i + 1],
    }));
    const request = currentBookSpecs(existing, 'Book {n}');
    expect(request.subtitlePattern).toBe('');
    expect(request.specs.map((s) => s.subtitle)).toEqual(['Book 1', 'Book 2']);
  });

  it('computes legal positions respecting printed chapters, excluded runs, and groups', () => {
    const leaves = makeLeaves(6);
    const groupMap = buildLeafGroupMap([
      { node_id: 1, weight_pages: 10, pages: 10, group_id: 100, group_title: 'Part I' },
      { node_id: 2, weight_pages: 10, pages: 10, group_id: 100, group_title: 'Part I' },
      { node_id: 3, weight_pages: 10, pages: 10, group_id: 100, group_title: 'Part I' },
      { node_id: 4, weight_pages: 10, pages: 10, group_id: 200, group_title: 'Part II' },
      { node_id: 5, weight_pages: 10, pages: 10, group_id: 200, group_title: 'Part II' },
      { node_id: 6, weight_pages: 10, pages: 10, group_id: 200, group_title: 'Part II' },
    ]);

    expect(computeLegalPositions(0, [3], leaves, new Set(), false, groupMap)).toEqual([1, 2, 3, 4, 5]);
    // With Keep groups intact on, only boundary 3 (between Part I and Part II) is legal.
    expect(computeLegalPositions(0, [3], leaves, new Set(), true, groupMap)).toEqual([3]);
    // Interior of an excluded run (leaves 2 and 3 excluded -> boundary 2) is skipped.
    expect(computeLegalPositions(0, [3], leaves, new Set([2, 3]), false, groupMap)).toEqual([
      1, 3, 4, 5,
    ]);
  });

  it('steps only towards legal destinations even when exclusions or groups strand a handle', () => {
    const positions = [1, 2, 3, 4, 5, 6];
    for (let mask = 0; mask < 1 << positions.length; mask++) {
      const legal = positions.filter((_, i) => mask & (1 << i));
      for (const current of positions) {
        for (const delta of [-10, -2, -1, 0, 1, 2, 10]) {
          const ahead = delta < 0
            ? legal.filter((b) => b < current).reverse()
            : legal.filter((b) => b > current);
          const expected = ahead.slice(0, Math.abs(delta)).at(-1) ?? current;
          expect(stepSplitBoundary(legal, current, delta)).toBe(expected);
        }
      }
    }
  });

  it('removes a book when its last printed chapter is toggled off and refuses the sole chapter', () => {
    const leaves = makeLeaves(3);
    const draft: SplitDraft = {
      splitIndices: [1],
      excludedIds: new Set(),
      books: [
        { title: 'Work', authorLine: 'Author' },
        { title: 'Work', subtitle: 'Custom', authorLine: 'Author' },
      ],
      subtitlePattern: 'Book {n}',
    };

    // Toggling off leaf 0 (Book 1's only chapter) removes Book 1 cleanly (Decision 35).
    const afterOff = toggleLeafPrint(draft, 0, leaves)!;
    expect(afterOff.books).toHaveLength(1);
    expect(afterOff.splitIndices).toEqual([]);
    expect(afterOff.excludedIds.has(1)).toBe(true);
    expect(afterOff.books[0].subtitle).toBe('Custom');

    // Toggling off until only 1 printed chapter remains, then trying to exclude the last returns null.
    const oneLeft = toggleLeafPrint(afterOff, 1, leaves)!;
    expect(oneLeft.excludedIds.size).toBe(2);
    expect(toggleLeafPrint(oneLeft, 2, leaves)).toBeNull();
  });

  it('splits, merges, excludes books, applies suggestions, and serializes specs', () => {
    const leaves = makeLeaves(4);
    const base: SplitDraft = {
      splitIndices: [],
      excludedIds: new Set(),
      books: [{ title: 'Work', authorLine: 'Author' }],
      subtitlePattern: 'Book {n}',
    };

    expect(canSplitHereAtLeaf(0, base, leaves, false, new Map())).toBe(false);
    expect(canSplitHereAtLeaf(2, base, leaves, false, new Map())).toBe(true);

    const split = splitAtLeaf(base, 2, 'Work');
    expect(split.splitIndices).toEqual([2]);
    expect(split.books).toHaveLength(2);
    expect(splitDraftsEqual(base, split)).toBe(false);

    const specs = draftToSpecs(split, leaves, 'Work');
    expect(specs).toHaveLength(2);
    expect(specs[0].node_ids).toEqual([1, 2]);
    expect(specs[1].node_ids).toEqual([3, 4]);
    expect(specs[0].subtitle).toBeUndefined();

    const merged = mergeBookIntoPrev(split, 1);
    expect(splitDraftsEqual(base, merged)).toBe(true);

    const suggested = applySuggestedSplits(base, [1, 3], leaves, 'Work', 'Author');
    expect(suggested.splitIndices).toEqual([2]);

    const excluded = excludeBookFromDraft(suggested, 1, leaves);
    expect(excluded.books).toHaveLength(1);
    expect([...excluded.excludedIds]).toEqual([3, 4]);
  });

  it('lists exactly the boundaries the legality check accepts, for any split, exclusion and grouping', () => {
    let seed = 7;
    const rand = () => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return seed / 2147483648;
    };
    for (let round = 0; round < 200; round += 1) {
      const count = 2 + Math.floor(rand() * 18);
      const leaves = makeLeaves(count);
      const excluded = new Set(leaves.filter(() => rand() < 0.3).map((l) => l.node.id));
      const splits = leaves.flatMap((_, i) => (i > 0 && rand() < 0.25 ? [i] : []));
      const groupMap = buildLeafGroupMap(
        leaves.map((l, i) => ({
          node_id: l.node.id,
          weight_pages: 1,
          pages: 1,
          group_id: rand() < 0.2 ? null : Math.floor(i / 3),
          group_title: `Part ${Math.floor(i / 3)}`,
        })),
      );
      for (const keepGroups of [false, true]) {
        for (let h = 0; h < splits.length; h += 1) {
          const expected: number[] = [];
          for (let b = 0; b <= count; b += 1) {
            if (checkBoundaryLegality(b, h, splits, leaves, excluded, keepGroups, groupMap) === 'ok') {
              expected.push(b);
            }
          }
          expect(computeLegalPositions(h, splits, leaves, excluded, keepGroups, groupMap)).toEqual(
            expected,
          );
        }
      }
    }
  });

  it('finds the legal positions of a handle in time linear in the chapters it divides', () => {
    const leaves = makeLeaves(3000);
    let lookups = 0;
    const excluded = new Set([10, 11, 12]);
    const counting: ReadonlySet<number> = {
      ...excluded,
      size: excluded.size,
      has: (id: number) => {
        lookups += 1;
        return excluded.has(id);
      },
    } as ReadonlySet<number>;
    const legal = computeLegalPositions(0, [1500], leaves, counting, false, new Map());
    // Boundaries 1..2999, less the two inside the excluded run.
    expect(legal).toHaveLength(2999 - 2);
    expect(lookups).toBeLessThanOrEqual(3 * leaves.length);
  });
  it("offers a row's edge moves only where a neighbouring book takes the chapters and none is emptied", () => {
    const leaves = makeLeaves(9);
    const book = { title: 'Work', authorLine: '' };
    // Books: [0,1,2] [3,4,5] [6,7,8].
    const draft: SplitDraft = {
      splitIndices: [3, 6],
      excludedIds: new Set(),
      books: [book, book, book],
      subtitlePattern: '',
    };
    const move = (leafIdx: number, dir: 'up' | 'down', d: SplitDraft = draft, keepGroups = false, groups = new Map()) =>
      edgeMoveAtLeaf(leafIdx, dir, d, leaves, keepGroups, groups);

    // No book before the first or after the last.
    expect(move(0, 'up')).toBeNull();
    expect(move(1, 'up')).toBeNull();
    expect(move(8, 'down')).toBeNull();
    expect(move(7, 'down')).toBeNull();
    // A move that would take every chapter of its book is not offered.
    expect(move(0, 'down')).toBeNull();
    expect(move(3, 'down')).toBeNull();
    expect(move(5, 'up')).toBeNull();
    expect(move(2, 'up')).toBeNull();
    // Up: the chapter and those above it join the book before; down: it and those below join the next.
    expect(move(4, 'up')).toEqual({ handleIdx: 0, boundary: 5 });
    expect(move(3, 'up')).toEqual({ handleIdx: 0, boundary: 4 });
    expect(move(1, 'down')).toEqual({ handleIdx: 0, boundary: 1 });
    expect(move(5, 'down')).toEqual({ handleIdx: 1, boundary: 5 });

    // A book whose other chapters are excluded keeps its last printed one (ids are index + 1).
    const gapped: SplitDraft = { ...draft, excludedIds: new Set([5, 6]) };
    expect(move(3, 'up', gapped)).toBeNull();
    expect(move(4, 'up', gapped)).toBeNull();
    expect(move(3, 'up')).not.toBeNull();

    // Keep groups refuses a move that cuts a group.
    const groups = buildLeafGroupMap(
      leaves.map((l, i) => ({
        node_id: l.node.id,
        weight_pages: 1,
        pages: 1,
        group_id: i < 6 ? 100 + Math.floor(i / 2) : 200,
        group_title: `Part ${Math.floor(i / 2)}`,
      })),
    );
    expect(move(4, 'up', draft, true, groups)).toBeNull();
    expect(move(3, 'up', draft, true, groups)).toEqual({ handleIdx: 0, boundary: 4 });
  });
  it('keeps the open book on its chapters through every edit that adds or removes a book', () => {
    const leaves = makeLeaves(14);
    const idx = new Map(leaves.map((l, i) => [l.node.id, i] as const));
    const book = { title: 'Work', authorLine: '' };
    const drafts: SplitDraft[] = [
      [3, 6, 9, 12],
      [1, 2, 3],
      [5, 10],
      [2, 7, 8, 13],
    ].map((splitIndices) => ({
      splitIndices,
      excludedIds: new Set<number>(),
      books: splitIndices.concat(0).map(() => book),
      subtitlePattern: '',
    }));
    // Each edit kind, and where the open book `b` must be afterwards when edit target `k` is
    // another book or the open one.
    type Edit = { name: string; apply: (d: SplitDraft, k: number) => SplitDraft | null; expect: (b: number, k: number, d: SplitDraft) => number };
    const edits: Edit[] = [
      // Merging the open book into the one before leaves the merged book open.
      { name: 'merge', apply: (d, k) => (k > 0 ? mergeBookIntoPrev(d, k) : null), expect: (b, k) => (b >= k ? b - 1 : b) },
      { name: 'exclude book', apply: (d, k) => excludeBookFromDraft(d, k, leaves), expect: (b, k) => (b > k || (b === k && k > 0) ? b - 1 : b) },
      {
        name: 'split here',
        apply: (d, k) => {
          const [start, end] = bookRange(k, d.splitIndices, leaves.length);
          return end - start > 1 ? splitAtLeaf(d, end - 1, 'Work') : null;
        },
        expect: (b, k) => (b > k ? b + 1 : b),
      },
      {
        name: 'drop the last printed chapter',
        apply: (d, k) => {
          const [start, end] = bookRange(k, d.splitIndices, leaves.length);
          if (end - start !== 1) return null;
          return toggleLeafPrint(d, start, leaves);
        },
        expect: (b, k) => (b > k || (b === k && k > 0) ? b - 1 : b),
      },
    ];
    let checked = 0;
    for (const draft of drafts) {
      for (let b = 0; b < draft.books.length; b += 1) {
        // The list follows the open book by its first chapter.
        const anchor = leaves[bookRange(b, draft.splitIndices, leaves.length)[0]].node.id;
        for (const edit of edits) {
          for (let k = 0; k < draft.books.length; k += 1) {
            const next = edit.apply(draft, k);
            if (!next || next === draft) continue;
            expect(bookHoldingChapter(anchor, idx, next.splitIndices), `${edit.name} ${k} with ${b} open`).toBe(
              edit.expect(b, k, draft),
            );
            checked += 1;
          }
        }
      }
    }
    expect(checked).toBeGreaterThan(60);
    expect(bookHoldingChapter(null, idx, [3])).toBe(-1);
  });

  it('shows a suggestion for earlier settings only while the request for the current ones runs', () => {
    const old = { books: 5 };
    // Current: shown, not stale, whether or not a request runs.
    expect(shownSuggestion(old, true, false)).toEqual({ suggestion: old, stale: false });
    expect(shownSuggestion(old, true, true)).toEqual({ suggestion: old, stale: false });
    // Stale while the request for the current settings runs: shown, marked stale (busy).
    expect(shownSuggestion(old, false, true)).toEqual({ suggestion: old, stale: true });
    // That request failed: nothing current to show or apply, and nothing busy.
    expect(shownSuggestion(old, false, false)).toEqual({ suggestion: null, stale: false });
    expect(shownSuggestion(null, false, true)).toEqual({ suggestion: null, stale: false });
  });
});
