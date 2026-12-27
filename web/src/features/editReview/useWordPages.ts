import { useEffect, useMemo } from 'react';
import type { SegmentScanOptions, WordOccurrenceItem, WordReviewGroup } from '@/client/types';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';
import { useEditScopeIds } from './EditScope';
import { occurrenceKey } from './editReviewModel';

const GROUP_PAGE = 20;
const HIT_PAGE = 25;

export function wordGroupKey(group: WordReviewGroup) {
  return group.reason + ':' + group.key;
}

export function wordHitKey(item: WordOccurrenceItem) {
  const ordinal = item.change_ordinal ?? item.inspect_ordinal;
  return ordinal == null ? undefined : occurrenceKey(item.node_id, item.block_index, ordinal);
}

export function useWordGroups(dictionaryId: string | null, reading: boolean, pass: number, applying: boolean) {
  const store = useStudioStoreApi();
  const { client, projectGen, version, checks, filter, rescanToken, skips, selected, rank, index, patch } =
    useStudioShallow((s) => ({
      client: s.client, projectGen: s.projectGen, version: s.structure?.state_version,
      checks: s.editTool.wordChecks, filter: s.editTool.wordFilter, rescanToken: s.editTool.rescanToken,
      skips: s.editTool.wordSkips, selected: s.editTool.wordSelectedKey, rank: s.editTool.wordGroupIndex,
      index: s.editTool.wordOccurrenceIndex, patch: s.patchEditTool,
    }));
  const scope = useEditScopeIds();
  const scan = useMemo(() => scope === null ? null : ({
    ...checks, include_unknown_words: !!dictionaryId && checks.include_unknown_words, scope_node_ids: scope,
  }), [scope, checks, dictionaryId]);
  const query = useMemo(() => client && scan && !reading && version !== undefined
    ? { client, scan, dictionaryId, filter, version, pass, rescanToken, projectGen } : null,
  [client, scan, reading, dictionaryId, filter, version, pass, rescanToken, projectGen]);

  type Request = { query: NonNullable<typeof query>; previous: WordReviewGroup[] };
  const { data, pending, error, run, reset, cancel } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async ({ query, previous }: Request) => {
      const offset = previous.length;
      const { wordGroupIndex, wordSkips } = store.getState().editTool;
      const lastRank = wordSkips.reduce((rank, skip) => Math.max(rank, skip.rank), wordGroupIndex);
      const limit = Math.max(GROUP_PAGE, lastRank + 1 - offset);
      const page = await query.client.reviewWords({
        ...query.scan, filter: query.filter, offset, limit, defer_group_details: true,
      }, query.dictionaryId);
      if (page.state_version > query.version) {
        void store.getState().reconcileWordReviewVersion(page.state_version);
      }
      return { query, page, items: [...previous, ...page.groups] };
    },
  });
  useEffect(() => {
    reset();
    if (!query) return;
    // Allow dictionary discovery to start before requesting a potentially cold scan.
    const timer = window.setTimeout(() => run({ query, previous: [] }), 0);
    return () => {
      window.clearTimeout(timer);
      cancel();
    };
  }, [query, run, reset, cancel]);

  const result = data?.query === query ? data : null;
  const invalid = !!error || (!!result && result.page.state_version !== version);
  const report = invalid ? undefined : result?.page;
  const { rows, group } = useMemo(() => {
    const hidden = new Set(skips.map(({ key }) => key));
    let saved: WordReviewGroup | undefined;
    let successor: WordReviewGroup | undefined;
    const rows = !report || !result ? [] : result.items.filter((row, i) => {
      const key = wordGroupKey(row);
      if (hidden.has(key)) return false;
      if (key === selected) saved = row;
      if (i >= rank) successor ??= row;
      return true;
    });
    return { rows, group: saved ?? successor ?? (report?.has_more ? undefined : rows[0]) };
  }, [result, report, skips, selected, rank]);
  // The engine may cap the requested page before the saved row. Do not select a different
  // word while that row is still being fetched, or when every row so far is hidden.
  const needMore = report?.has_more && !group;
  const key = group && wordGroupKey(group);
  const groupIndex = group && result ? result.items.indexOf(group) : 0;
  const position = group && key === selected && index < group.count ? index : 0;
  useEffect(() => {
    if (needMore && result && !pending) run({ query: result.query, previous: result.items });
  }, [needMore, result, pending, run]);

  useEffect(() => {
    if (applying || !key || (key === selected && groupIndex === rank && position === index)) return;
    const live = store.getState();
    if (live.projectGen !== projectGen || live.structure?.state_version !== version ||
      live.editTool.wordSelectedKey !== selected || live.editTool.wordOccurrenceIndex !== index) return;
    patch({ wordSelectedKey: key, wordGroupIndex: groupIndex, wordOccurrenceIndex: position });
  }, [applying, key, selected, rank, groupIndex, index, position, patch, store, projectGen, version]);

  // A filter or a different scope can move a hidden word outside the loaded window.
  // Keep the plain tab label until the count is known, never count an unseen skip twice.
  const hiddenCount = result ? result.items.length - rows.length : 0;
  const reviewCount = report && (!report.has_more || hiddenCount === skips.length)
    ? report.total_groups - hiddenCount : undefined;
  return {
    scan, report, rows, group, position, pending, invalid,
    reviewCount,
    loadMore: () => {
      if (!pending && report?.has_more && result) run({ query: result.query, previous: result.items });
    },
    select: (row: WordReviewGroup) => {
      if (row === group || !result) return;
      patch({ wordSelectedKey: wordGroupKey(row), wordGroupIndex: result.items.indexOf(row), wordOccurrenceIndex: 0 });
    },
  };
}

export type WordScan = SegmentScanOptions & { scope_node_ids?: number[] };

/** Read the page containing the cursor directly, including a wrap to the end or a cached reopen. */
export function useWordOccurrences(
  scan: WordScan, dictionaryId: string | null, group: WordReviewGroup, version: number, index: number,
) {
  const store = useStudioStoreApi();
  const { client, projectGen } = useStudioShallow((s) => ({ client: s.client, projectGen: s.projectGen }));
  const query = useMemo(() => ({ client, scan, dictionaryId, group, version }), [client, scan, dictionaryId, group, version]);
  const offset = Math.floor(index / HIT_PAGE) * HIT_PAGE;
  const { data, error, run, cancel } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async (start: number) => {
      if (!client) return null;
      const page = await client.listWordOccurrences({
        ...scan, key: group.key, reason: group.reason, offset: start, limit: HIT_PAGE,
      }, dictionaryId);
      if (page.state_version > version) {
        void store.getState().reconcileWordReviewVersion(page.state_version);
      }
      return { query, page };
    },
  });
  useEffect(() => {
    run(offset);
    return cancel;
  }, [query, offset, run, cancel]);
  const page = data?.query === query ? data.page : undefined;
  const paging = !!page && page.offset !== offset;
  const invalid = !!error || !!page && (page.key !== group.key || page.reason !== group.reason ||
    page.state_version !== version || page.total !== group.count || (!paging && !page.items[index - offset]));
  return { page, paging, invalid };
}
