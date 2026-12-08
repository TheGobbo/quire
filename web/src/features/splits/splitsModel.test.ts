import { describe, expect, it } from 'vitest';
import type { LeafNodeEntry } from '@/state/structureTree';
import {
  applySuggestedSplits,
  buildLeafGroupMap,
  canSplitHereAtLeaf,
  computeLegalPositions,
  draftToSpecs,
  excludeBookFromDraft,
  mergeBookIntoPrev,
  splitAtLeaf,
  splitDraftsEqual,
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

  it('removes a book when its last printed chapter is toggled off and refuses the sole chapter', () => {
    const leaves = makeLeaves(3);
    const draft: SplitDraft = {
      splitIndices: [1],
      excludedIds: new Set(),
      books: [
        { title: 'Work', subtitle: '', customSubtitle: false, authorLine: 'Author' },
        { title: 'Work', subtitle: 'Custom', customSubtitle: true, authorLine: 'Author' },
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
      books: [{ title: 'Work', subtitle: '', customSubtitle: false, authorLine: 'Author' }],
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
});
