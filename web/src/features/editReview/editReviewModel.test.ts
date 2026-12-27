import { describe, expect, it } from 'vitest';
import type {
  ChangeOccurrence, NodeSummary, ReplaceReport, ReplaceTextOptions, SampleWindow, TypographyDiffSample,
} from '@/client/types';
import { DEFAULT_FIND_OPTIONS } from '@/state/store/helpers';
import {
  buildChapterMarks,
  buildNodeLabels,
  buildNodeMatchCounts,
  buildOccurrenceList,
  buildReviewGroups,
  chapterOccurrences,
  collectOccurrenceKeys,
  countChanges,
  editScopeIds,
  extractSampleOccurrences,
  fetchAllSamplePages,
  isGlyphChange,
  listMatchAt,
  matchPosition,
  occurrenceKey,
  occurrencesByNode,
  parseOccurrenceKey,
  pruneSkippedKeysForBlock,
  pruneSkippedKeysForNode,
  pruneSkippedKeysForNodes,
  pruneSkippedKeysFromBlockIndex,
  affectedReviewTargets,
  readChapterMatches,
  sameFindOptions,
  settleBlocks,
  sharedCaptionNodes,
  visibleWhitespace,
} from './editReviewModel';

/** A block of node 5 whose sample lists `listed` of its `count` changes, from the one numbered `first`. */
const block = (block_index: number, listed: number, count: number, first = 0): TypographyDiffSample => ({
  node_id: 5,
  block_index,
  location_kind: 'paragraph',
  before: '',
  after: '',
  count,
  occurrence_offset: first,
  segments: Array.from({ length: listed }, (_, i) => ({ text: 'a', after: 'b', ordinal: first + i })),
});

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

  it('gives adjacent punctuation its original context without splitting Unicode characters', () => {
    const first = '𐐀' + 'a'.repeat(27);
    const last = 'z'.repeat(27) + '𐐀';
    const rows = extractSampleOccurrences({
      node_id: 5, block_index: 2, location_kind: 'paragraph', count: 2,
      before: first + '..."' + last, after: first + '…”' + last,
      segments: [
        { text: first }, { text: '...', after: '…', ordinal: 0 },
        { text: '"', after: '”', ordinal: 1 }, { text: last },
      ],
    });
    expect(rows[0].rightContext).toMatch(/^"zzz/);
    expect(rows[1].leftContext).toMatch(/aaa\.\.\.$/);
    for (const row of rows) {
      for (const part of [row.leftContext, row.rightContext]) {
        expect(decodeURIComponent(encodeURIComponent(part))).toBe(part);
      }
    }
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

  it('counts the changes a long block does not list before and after those it does', () => {
    const samples = [block(0, 2, 5), block(1, 1, 1), block(2, 2, 6, 3), block(3, 1, 1)];
    const listed = chapterOccurrences(samples);
    expect(listed.map(({ key, position }) => [key, position])).toEqual([
      ['5:0:0', 1], ['5:0:1', 2], ['5:1:0', 6], ['5:2:3', 10], ['5:2:4', 11], ['5:3:0', 13],
    ]);
    expect(countChanges(samples)).toBe(13);
    for (const { key, position } of listed) expect(matchPosition(samples, key), key).toBe(position);
  });

  it('places a match its block does not list, and none that is gone', () => {
    const samples = [{ ...block(0, 1, 1), block_index: null }, block(0, 2, 5), block(4, 1, 3, 2)];
    for (const [key, position] of [['5:title:0', 1], ['5:0:4', 6], ['5:4:0', 7]] as const) {
      expect(matchPosition(samples, key), key).toBe(position);
    }
    for (const key of [null, '5:title:1', '5:0:5', '5:4:3', '5:1:0', '6:0:0']) {
      expect(matchPosition(samples, key), String(key)).toBeUndefined();
    }
  });

  it('labels each node with its title and the containers it is in', () => {
    const node = (id: number, title: string, children: NodeSummary[] = [], display_title?: string): NodeSummary => ({
      id, title, display_title, children, kind: 'chapter', word_count: 0, block_count: 0, can_merge_with_previous: false,
    });
    const tree = [node(1, 'Part I', [node(2, 'Book 1', [node(3, '', [], 'Chapter 3')]), node(4, 'Coda')])];
    expect([...buildNodeLabels(tree)]).toEqual([
      [1, { title: 'Part I', path: null }],
      [2, { title: 'Book 1', path: 'Part I' }],
      [3, { title: 'Chapter 3', path: 'Part I › Book 1' }],
      [4, { title: 'Coda', path: 'Part I' }],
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
    expect([...occurrencesByNode(skipped).keys()]).toEqual([5, 6, 7]);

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

describe('settleBlocks', () => {
  const MATCHES = 6;

  /** The matches that change a block where one does nothing while the one `reach` before it does. */
  const changes = (unticked: readonly number[], reach: number) => {
    const out: number[] = [];
    for (let i = 0; i < MATCHES; i += 1) {
      if (!unticked.includes(i) && !out.includes(i - reach)) out.push(i);
    }
    return out;
  };
  const occurrences = (ordinals: readonly number[]) =>
    ordinals.map((ordinal): ChangeOccurrence => ({ node_id: 5, block_index: 0, ordinal }));

  /** A core stand-in for that block, whose reports list `room` changes at most. */
  const core = (reach: number, room: number) =>
    async ({ occurrence_offset: first = 0 }: SampleWindow, skip: ChangeOccurrence[] = []) => {
      const all = changes(skip.map((occ) => occ.ordinal), reach);
      const segments = all.slice(first, first + room).map((ordinal) => ({ text: 'a', after: 'b', ordinal }));
      return all.length ? [{ ...block(0, 0, all.length, first), segments }] : [];
    };

  it('lists every unticked change and counts what Apply writes, however little one report lists', async () => {
    for (const reach of [1, 2, MATCHES]) {
      for (const room of [1, 2, 3, MATCHES]) {
        const read = core(reach, room);
        for (let set = 0; set < 2 ** MATCHES; set += 1) {
          const unticked = Array.from({ length: MATCHES }, (_, i) => i).filter((i) => set & (1 << i));
          const [settled] = (await settleBlocks(await read({}), occurrences(unticked), read))!;
          const name = `${reach} ${room} ${unticked}`;
          const listed = extractSampleOccurrences(settled!).map((occ) => occ.ordinal);
          const found = unticked.filter((i) => listed.includes(i));
          const ticked = listed.filter((i) => !unticked.includes(i));
          const written = changes(unticked, reach);
          expect(settled!.count - found.length, name).toBe(written.length);
          // Nothing is left out before the last one listed.
          expect(ticked, name).toEqual(written.slice(0, ticked.length));
          expect(listed, name).toEqual([...listed].sort((a, b) => a - b));
          // An unticked match can be missing only when ticking it would do nothing.
          for (const i of unticked) {
            if (changes(unticked.filter((j) => j !== i), reach).includes(i)) expect(found, name).toContain(i);
          }
        }
      }
    }
  });

  it('gives nothing when one of its reads fails', async () => {
    const read = core(MATCHES, 2);
    const blocks = await read({});
    const settle = async (failing?: number) => {
      let reads = 0;
      const settled = await settleBlocks(blocks, occurrences([0, 5]), async (window, skip) =>
        reads++ === failing ? null : read(window, skip));
      return { settled, reads };
    };
    const { reads } = await settle();
    expect(reads).toBe(4);
    for (let failing = 0; failing < reads; failing += 1) {
      expect(await settle(failing)).toEqual({ settled: null, reads: failing + 1 });
    }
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

  it('runs the whole scope once and scopes every later page to the chapter without those below it', async () => {
    for (const scopeNodeIds of [undefined, [1, 7, 9], [7]]) {
      const { calls, replaceText } = core(1000);
      await readChapterMatches(replaceText, { ...query, scopeNodeIds }, 7, 200, () => false);
      expect(calls[0].scopeNodeIds).toEqual(scopeNodeIds);
      expect(calls[0].ownOnly).toBeUndefined();
      for (const later of calls.slice(1)) expect(later).toMatchObject({ scopeNodeIds: [7], ownOnly: true });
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
      for (const page of calls) {
        expect(page.scopeNodeIds).toEqual(scopeNodeIds);
        expect(page.ownOnly).toBeUndefined();
      }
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

describe('listMatchAt', () => {
  const query = { find: 'a', caseSensitive: false, includeTitles: false };
  const COUNTS = [3, 40, 2];
  const TOTAL = 45;

  /**
   * A core stand-in for a chapter with `COUNTS` matches in its blocks. A report has room for fewer
   * matches in some places than in others, and always for one.
   */
  const core = (state_version = 1) => {
    const reads: ReplaceTextOptions[] = [];
    const part = (index: number, first: number) =>
      block(index, Math.min(COUNTS[index]! - first, 1 + (first * 7) % 11), COUNTS[index]!, first);
    const report = (samples: TypographyDiffSample[]) =>
      ({ state_version, samples_total: COUNTS.length, samples }) as unknown as ReplaceReport;
    return {
      reads,
      /** The chapter with the part of its long block that starts at `first`. */
      from: (first: number) => report([part(0, 0), part(1, first), part(2, 0)]),
      replaceText: async (opts: ReplaceTextOptions) => {
        reads.push(opts);
        return report([part(opts.samples!.offset!, opts.samples!.occurrence_offset!)]);
      },
    };
  };

  it('finds the match at any position from any part of a long block, and lists it', async () => {
    for (let first = 0; first < COUNTS[1]!; first += 1) {
      for (let position = 1; position <= TOTAL; position += 1) {
        const { from, reads, replaceText } = core();
        const report = from(first);
        const listed = chapterOccurrences(report.samples).some((occ) => occ.position === position);
        const found = await listMatchAt(replaceText, query, 5, report, position);
        const name = `${position} from ${first}`;
        expect(found!.match.position, name).toBe(position);
        expect(matchPosition(found!.report.samples, found!.match.key), name).toBe(position);
        expect(chapterOccurrences(found!.report.samples).map((occ) => occ.key), name).toContain(found!.match.key);
        expect(found!.report.samples.map((sample) => sample.count), name).toEqual(COUNTS);
        // A part that is too short for the match is read once more, from the match on.
        if (listed) expect(reads, name).toHaveLength(0);
        else expect([1, 2], name).toContain(reads.length);
      }
    }
  });

  it('reads only that block, in the scope the chapter was read with', async () => {
    for (const keepScope of [false, true]) {
      const { from, reads, replaceText } = core();
      await listMatchAt(replaceText, query, 5, from(0), 43, keepScope);
      expect(reads[0]).toMatchObject({ dryRun: true, samples: { node_id: 5, offset: 1, limit: 1 } });
      expect([reads[0]!.scopeNodeIds, reads[0]!.ownOnly]).toEqual(keepScope ? [undefined, undefined] : [[5], true]);
    }
  });

  it('gives nothing for a position past the end or a book that has changed since', async () => {
    const { from, reads, replaceText } = core();
    expect(await listMatchAt(replaceText, query, 5, from(0), TOTAL + 1)).toBeNull();
    expect(reads).toHaveLength(0);
    expect(await listMatchAt(core(2).replaceText, query, 5, from(0), 43)).toBeNull();
    expect(await listMatchAt(async () => null, query, 5, from(0), 43)).toBeNull();
  });
});
