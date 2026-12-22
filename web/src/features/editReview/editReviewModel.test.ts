import { describe, expect, it } from 'vitest';
import type { ReplaceReport, ReplaceTextOptions, TypographyDiffSample } from '@/client/types';
import { DEFAULT_FIND_OPTIONS } from '@/state/store/helpers';
import {
  buildChapterMarks,
  buildNodeMatchCounts,
  buildOccurrenceList,
  buildReviewGroups,
  chapterOccurrences,
  collectOccurrenceKeys,
  editScopeIds,
  extractSampleOccurrences,
  fetchAllSamplePages,
  isGlyphChange,
  occurrenceKey,
  parseOccurrenceKey,
  pruneSkippedKeysForBlock,
  pruneSkippedKeysForNode,
  pruneSkippedKeysForNodes,
  pruneSkippedKeysFromBlockIndex,
  affectedReviewTargets,
  readChapterMatches,
  sameFindOptions,
  sharedCaptionNodes,
  skippedNodeIds,
  visibleWhitespace,
} from './editReviewModel';

describe('editReviewModel', () => {
  it('uses only the requested scope and never treats a missing selection as the manuscript', () => {
    for (const book of [undefined, [], [8], [3, 8, 13]]) {
      for (const chapter of [null, 3, 8, 21]) {
        expect(editScopeIds('manuscript', book, chapter)).toBeUndefined();
        expect(editScopeIds('book', book, chapter)).toEqual(book?.length ? book : null);
        expect(editScopeIds('chapter', book, chapter)).toEqual(chapter === null ? null : [chapter]);
      }
    }
  });

  it('round-trips occurrence keys for blocks and titles', () => {
    const kBlock = occurrenceKey(12, 4, 2);
    expect(kBlock).toBe('12:4:2');
    expect(parseOccurrenceKey(kBlock)).toEqual({ node_id: 12, block_index: 4, ordinal: 2 });

    const kTitle = occurrenceKey(12, null, 0);
    expect(kTitle).toBe('12:title:0');
    expect(parseOccurrenceKey(kTitle)).toEqual({ node_id: 12, block_index: null, ordinal: 0 });
  });

  it('tells every search option apart from its default', () => {
    expect(sameFindOptions({ ...DEFAULT_FIND_OPTIONS }, DEFAULT_FIND_OPTIONS)).toBe(true);
    for (const option of Object.keys(DEFAULT_FIND_OPTIONS) as (keyof typeof DEFAULT_FIND_OPTIONS)[]) {
      const changed = { ...DEFAULT_FIND_OPTIONS, [option]: !DEFAULT_FIND_OPTIONS[option] };
      expect(sameFindOptions(changed, DEFAULT_FIND_OPTIONS), option).toBe(false);
    }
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

  it('distinguishes glyphs, words and visible whitespace in review chips', () => {
    expect(isGlyphChange('...', '…')).toBe(true);
    expect(isGlyphChange('Canterville', 'Otis')).toBe(false);
    expect(visibleWhitespace('')).toBe('∅');
    expect(visibleWhitespace('  ')).toBe('␣␣');
  });

  it('counts nested edits once in Review and includes descendants in the tree badges', () => {
    const byNode = [
      { node_id: 9, title: 'Volume', count: 6, is_container: true, own_count: 0 },
      { node_id: 10, title: 'Part I', count: 6, is_container: true, own_count: 1 },
      { node_id: 11, title: 'Chapter 1', count: 3, is_container: false },
      { node_id: 12, title: 'Chapter 2', count: 2, is_container: false },
    ];
    const smart = byNode.map(({ count, ...node }) => ({ ...node, blocks: 0, substitutions: count }));
    for (const entries of [byNode, smart]) {
      expect(buildNodeMatchCounts(entries)).toEqual({ 9: 6, 10: 6, 11: 3, 12: 2 });
      expect(buildReviewGroups(entries)).toEqual([
        { nodeId: 10, title: 'Part I', count: 1, isContainer: true },
        { nodeId: 11, title: 'Chapter 1', count: 3, isContainer: false },
        { nodeId: 12, title: 'Chapter 2', count: 2, isContainer: false },
      ]);
    }
  });

  it('expands segments into occurrences and chapter inline marks', () => {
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

  it('lists what a search finds as matches that stay as they are', () => {
    const [match, ...others] = extractSampleOccurrences({
      node_id: 5,
      block_index: null,
      location_kind: 'title',
      before: 'The cat sat',
      after: 'The cat sat',
      count: 1,
      segments: [
        { text: 'The ' },
        { text: 'cat', ordinal: 0, plain_start: 4, plain_end: 7, marks: [{ start: 4, end: 7 }] },
        { text: ' sat' },
      ],
    });
    expect(others).toEqual([]);
    expect(match).toMatchObject({
      key: '5:title:0', leftContext: 'The ', before: 'cat', after: 'cat', rightContext: ' sat',
    });
    expect(match.marks).toHaveLength(1);
    expect(match.marks[0]).toMatchObject({ start: 4, end: 7, expect: 'cat' });
    expect(match.marks[0].after).toBeUndefined();
  });

  /** A block whose sample lists the first `listed` of its `count` changes. */
  const block = (block_index: number, listed: number, count: number): TypographyDiffSample => ({
    node_id: 5,
    block_index,
    location_kind: 'paragraph',
    before: '',
    after: '',
    count,
    segments: Array.from({ length: listed }, (_, ordinal) => ({ text: 'a', after: 'b', ordinal })),
  });

  it('counts the changes a long block does not list before those of the next block', () => {
    const listed = chapterOccurrences([block(0, 2, 5), block(1, 1, 1), block(2, 2, 2)]);
    expect(listed.map(({ key, position }) => [key, position])).toEqual([
      ['5:0:0', 1], ['5:0:1', 2], ['5:1:0', 6], ['5:2:0', 7], ['5:2:1', 8],
    ]);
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

  it('takes in a page longer than the arguments one call can have', async () => {
    const samples = Array<number>(2_000_000).fill(0);
    expect(() => Math.max(...samples)).toThrow(RangeError);
    expect(await fetchAllSamplePages(async () => ({ samples, total: samples.length }))).toHaveLength(samples.length);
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

describe('affectedReviewTargets', () => {
  it('preserves other placements and invalidates only the edited title or block', () => {
    for (const node_id of [1, 2, 3]) {
      const scope = { node_ids: [node_id] };
      for (const block_index of [null, 0, 1]) {
        const affected = affectedReviewTargets(scope, [{ node_id, block_index, ordinal: 0 }]);
        for (const node of [1, 2, 3]) {
          for (const block of [null, 0, 1]) {
            const key = occurrenceKey(node, block, 1);
            expect(affected(key)).toBe(node === node_id && block === block_index ? node : null);
            expect(affectedReviewTargets(scope)(key)).toBe(node === node_id ? node : null);
          }
        }
      }
    }
  });
});

describe('readChapterMatches', () => {
  const query = { scopeNodeIds: undefined, find: 'the', caseSensitive: false, includeTitles: false };

  /** A core stand-in: `chapterTotal` matches in chapter 7, `bookTotal` in the whole scope. */
  const core = (chapterTotal: number, bookTotal = chapterTotal * 10) => {
    const calls: ReplaceTextOptions[] = [];
    const replaceText = async (opts: ReplaceTextOptions): Promise<ReplaceReport> => {
      calls.push(opts);
      const offset = opts.samples?.offset ?? 0;
      const limit = opts.samples?.limit ?? 0;
      const count = Math.max(0, Math.min(limit, chapterTotal - offset));
      const samples = Array.from({ length: count }, (_, i) => ({ node_id: 7, block_index: offset + i }));
      const scoped = opts.scopeNodeIds?.length === 1;
      return {
        dry_run: true,
        matches: scoped ? chapterTotal : bookTotal,
        samples,
        samples_total: chapterTotal,
      } as unknown as ReplaceReport;
    };
    return { calls, replaceText };
  };

  it('reads every match of the chapter and keeps the scope-wide counts of the first read', async () => {
    for (const total of [0, 1, 200, 201, 1000]) {
      const { calls, replaceText } = core(total);
      const report = await readChapterMatches(replaceText, query, 7, 200, () => false);
      expect(report?.samples.map((s) => s.block_index)).toEqual(Array.from({ length: total }, (_, i) => i));
      expect(report?.matches).toBe(total * 10);
      expect(calls.length).toBe(Math.max(1, Math.ceil(total / 200)));
    }
  });

  it('runs the whole scope once and scopes every later page to the chapter', async () => {
    for (const scopeNodeIds of [undefined, [1, 7, 9], [7]]) {
      const { calls, replaceText } = core(1000);
      await readChapterMatches(replaceText, { ...query, scopeNodeIds }, 7, 200, () => false);
      expect(calls[0].scopeNodeIds).toEqual(scopeNodeIds);
      for (const later of calls.slice(1)) expect(later.scopeNodeIds).toEqual([7]);
    }
  });

  it('keeps the original caption capacity on every page', async () => {
    const shared = sharedCaptionNodes([
      { caption_override: 'Plate', used_in_node_ids: [4, 7] },
      { caption_override: 'Detail', used_in_node_ids: [12] },
      { used_in_node_ids: [18, 27] },
    ]);
    expect([...shared]).toEqual([4, 7]);
    for (const scopeNodeIds of [undefined, [4, 7, 12]]) {
      const { calls, replaceText } = core(401);
      await readChapterMatches(replaceText, { ...query, scopeNodeIds }, 7, 200, () => false, shared.has(7));
      expect(calls).toHaveLength(3);
      for (const page of calls) expect(page.scopeNodeIds).toEqual(scopeNodeIds);
    }
  });

  it.each(['missing', 'empty', 'new version', 'changed total'])(
    'withholds the chapter when a later page is incomplete (%s)',
    async (failure) => {
      const { calls, replaceText } = core(401);
      const report = await readChapterMatches(async (opts) => {
        const page = { ...await replaceText(opts), state_version: 1 };
        if (calls.length === 1) return page;
        if (failure === 'missing') return null;
        if (failure === 'empty') return { ...page, samples: [] };
        if (failure === 'new version') return { ...page, state_version: 2 };
        return { ...page, samples_total: 400 };
      }, query, 7, 200, () => false);
      expect(calls).toHaveLength(2);
      expect(report).toBeNull();
    },
  );

  it('stops paging once superseded and keeps what the first read gave', async () => {
    const { calls, replaceText } = core(1000);
    let superseded = false;
    const report = await readChapterMatches(
      async (opts) => {
        const page = await replaceText(opts);
        superseded = calls.length >= 2;
        return page;
      },
      query,
      7,
      200,
      () => superseded,
    );
    expect(calls.length).toBe(2);
    expect(report?.samples).toHaveLength(200);
  });
});
