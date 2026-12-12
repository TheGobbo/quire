import { describe, expect, it } from 'vitest';
import type { TypographyDiffSample } from '@/client/types';
import {
  buildChapterMarks,
  buildNodeMatchCounts,
  buildOccurrenceList,
  buildReviewGroups,
  collectOccurrenceKeys,
  extractSampleOccurrences,
  fetchAllSamplePages,
  findNoEffectCase,
  findNoEffectWholeWord,
  isGlyphChange,
  occurrenceKey,
  parseOccurrenceKey,
  pruneSkippedKeysForBlock,
  pruneSkippedKeysForNode,
  pruneSkippedKeysForNodes,
  pruneSkippedKeysFromBlockIndex,
  skippedNodeIds,
  visibleWhitespace,
} from './editReviewModel';

describe('editReviewModel', () => {
  it('round-trips occurrence keys for blocks and titles', () => {
    const kBlock = occurrenceKey(12, 4, 2);
    expect(kBlock).toBe('12:4:2');
    expect(parseOccurrenceKey(kBlock)).toEqual({ node_id: 12, block_index: 4, ordinal: 2 });

    const kTitle = occurrenceKey(12, null, 0);
    expect(kTitle).toBe('12:title:0');
    expect(parseOccurrenceKey(kTitle)).toEqual({ node_id: 12, block_index: null, ordinal: 0 });
  });

  it('filters skips per node and preserves skips in other chapters', () => {
    const keys = ['1:0:0', '1:2:1', '2:0:0'];
    expect(buildOccurrenceList(keys, 1)).toEqual([
      { node_id: 1, block_index: 0, ordinal: 0 },
      { node_id: 1, block_index: 2, ordinal: 1 },
    ]);
    const pruned = pruneSkippedKeysForNode(keys, 1, null);
    expect(pruned.prunedCount).toBe(2);
    expect(pruned.nextSkipped).toEqual(['2:0:0']);
  });

  it('detects no-effect Find toggles and glyph vs word changes', () => {
    expect(findNoEffectCase('123--')).toBe(true);
    expect(findNoEffectCase('Word')).toBe(false);
    expect(findNoEffectWholeWord('...')).toBe(true);
    expect(findNoEffectWholeWord('foo')).toBe(false);
    expect(isGlyphChange('...', '…')).toBe(true);
    expect(isGlyphChange('Canterville', 'Otis')).toBe(false);
    expect(visibleWhitespace('')).toBe('∅');
    expect(visibleWhitespace('  ')).toBe('␣␣');
  });

  it('maps ED-12 container sums for LeftPane and leaf-only groups for Review', () => {
    const byNode = [
      { node_id: 10, title: 'Part I', count: 5, is_container: true },
      { node_id: 11, title: 'Chapter 1', count: 3, is_container: false },
      { node_id: 12, title: 'Chapter 2', count: 2, is_container: false },
    ];
    expect(buildNodeMatchCounts(byNode)).toEqual({ 10: 5, 11: 3, 12: 2 });
    expect(buildReviewGroups(byNode)).toEqual([
      { nodeId: 11, title: 'Chapter 1', count: 3 },
      { nodeId: 12, title: 'Chapter 2', count: 2 },
    ]);
  });

  it('expands segments into occurrences and ED-2 chapter marks', () => {
    const sample: TypographyDiffSample = {
      node_id: 5,
      block_index: 2,
      location_kind: 'paragraph',
      before: 'Wait... really...',
      after: 'Wait… really…',
      count: 2,
      segments: [
        { text: 'Wait' },
        { text: '...', after: '…', rule: 'ellipsis', ordinal: 0, marks: [{ leaf: [0], start: 4, end: 7 }] },
        { text: ' really' },
        { text: '...', after: '…', rule: 'ellipsis', ordinal: 1, marks: [{ leaf: [0], start: 14, end: 17 }] },
      ],
    };
    const occs = extractSampleOccurrences(sample);
    expect(occs).toHaveLength(2);
    expect(occs[0].isFirstInSample).toBe(true);
    expect(occs[1].isFirstInSample).toBe(false);

    const marks = buildChapterMarks([sample], 5, occs[1].key, new Set([occs[0].key]));
    expect(marks[2]).toHaveLength(2);
    expect(marks[2][0].skipped).toBe(true);
    expect(marks[2][1].current).toBe(true);
  });

  it('prunes stale skip keys against rebuilt valid occurrence sets on rescan while preserving untouched chapters', () => {
    const freshSamples: TypographyDiffSample[] = [
      {
        node_id: 5,
        block_index: 2,
        location_kind: 'paragraph',
        before: 'Wait... now',
        after: 'Wait… now',
        count: 1,
        segments: [
          { text: 'Wait' },
          { text: '...', after: '…', rule: 'ellipsis', ordinal: 0 },
          { text: ' now' },
        ],
      },
    ];
    const validForNode5 = collectOccurrenceKeys(freshSamples);
    expect(validForNode5).toEqual(new Set(['5:2:0']));

    const skipped = ['5:2:0', '5:2:1', '6:0:0', '7:1:0'];
    expect(skippedNodeIds(skipped)).toEqual([5, 6, 7]);

    const res = pruneSkippedKeysForNodes(
      skipped,
      new Map<number, ReadonlySet<string> | null>([
        [5, validForNode5],
        [7, new Set()],
      ]),
    );
    expect(res.prunedCount).toBe(2);
    expect(res.prunedNodeIds).toEqual([5, 7]);
    expect(res.nextSkipped).toEqual(['5:2:0', '6:0:0']);
  });

  it('prunes skips on an edited block and at/after deleted block indices without touching earlier blocks or other chapters', () => {
    const skipped = ['1:0:0', '1:2:0', '1:2:1', '1:4:0', '1:title:0', '2:2:0'];

    const afterEdit = pruneSkippedKeysForBlock(skipped, 1, 2);
    expect(afterEdit.prunedCount).toBe(2);
    expect(afterEdit.nextSkipped).toEqual(['1:0:0', '1:4:0', '1:title:0', '2:2:0']);

    const afterDelete = pruneSkippedKeysFromBlockIndex(skipped, 1, 2);
    expect(afterDelete.prunedCount).toBe(3);
    expect(afterDelete.nextSkipped).toEqual(['1:0:0', '1:title:0', '2:2:0']);
  });
});

describe('fetchAllSamplePages', () => {
  const pager = (total: number, pageSize: number, failAt?: number) => {
    const calls: number[] = [];
    const items = Array.from({ length: total }, (_, i) => i);
    const fetchPage = async (offset: number) => {
      calls.push(offset);
      if (failAt !== undefined && offset >= failAt) return null;
      return { samples: items.slice(offset, offset + pageSize), total };
    };
    return { calls, fetchPage, items };
  };

  it('returns every sample of the node in order, whatever the page size', async () => {
    for (const total of [0, 1, 19, 20, 21, 199, 200, 201, 450]) {
      for (const pageSize of [1, 7, 20, 200]) {
        const { fetchPage, items, calls } = pager(total, pageSize);
        await expect(fetchAllSamplePages(fetchPage)).resolves.toEqual(items);
        expect(calls.length).toBe(Math.max(1, Math.ceil(total / pageSize)));
      }
    }
  });

  it('returns null when a page fails or the read is cancelled, never a partial node', async () => {
    await expect(fetchAllSamplePages(pager(50, 20, 20).fetchPage)).resolves.toBeNull();
    let cancelled = false;
    const { fetchPage } = pager(50, 20);
    const result = fetchAllSamplePages(async (offset) => {
      const page = await fetchPage(offset);
      cancelled = offset >= 20;
      return page;
    }, () => cancelled);
    await expect(result).resolves.toBeNull();
  });
});
