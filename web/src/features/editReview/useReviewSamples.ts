import { useCallback, useEffect, useMemo, useState } from 'react';
import type { ChangeOccurrence, TypographyDiffSample } from '@/client/types';
import {
  buildOccurrenceList, collectOccurrenceKeys, countChanges, fetchAllSamplePages, keyOf, occurrencesByNode,
  type ReviewGroupRow, type SamplePage, settleCodeBlocks, untickedInCode,
} from './editReviewModel';

const GROUP_PAGE_SIZE = 20;
/** The core's sample window cap: whole-chapter reads page at this size. */
const CHAPTER_PAGE_SIZE = 200;

/** The titles and blocks of a chapter that one scan has read so far, as if every change were ticked. */
interface LoadedPage {
  scanKey: string;
  samples: readonly TypographyDiffSample[];
  /** How many the chapter has. */
  total: number;
  loading: boolean;
}

/** The code blocks of a chapter as they are without the changes `unticked` names. */
interface SettledCode {
  scanKey: string;
  unticked: string;
  blocks: ReadonlyMap<number | null | undefined, TypographyDiffSample>;
}

/** One chapter of a review as Apply would write it now, with its unticked changes still listed. */
export interface ReviewChapter extends ReviewGroupRow {
  /** Missing until the first page is here. */
  samples?: readonly TypographyDiffSample[];
  /** How many titles and blocks with changes are not in `samples` yet. */
  remaining: number;
  loading: boolean;
  /** How many of the `count` changes are unticked. */
  skipped: number;
}

interface ReviewSamplesOptions {
  /** Names one scan. Nothing read for another one is shown. */
  scanKey: string;
  /** The chapters of that scan, counted as if every change were ticked. */
  groups: readonly ReviewGroupRow[];
  openNodes: ReadonlySet<number>;
  /** The chapter on the paper, which shows all of its changes. */
  previewId: number | null;
  skippedKeys: readonly string[];
  read: (
    nodeId: number,
    offset: number,
    limit: number,
    skip?: ChangeOccurrence[],
  ) => Promise<SamplePage<TypographyDiffSample> | null>;
}

/**
 * Reads the changes a review lists, and keeps them the ones Apply would write as the reader ticks.
 * That only takes counting, except in code blocks, which are read again without their unticked
 * changes. `settled` is false until the list, the counts and the paper agree with the ticks.
 */
export function useReviewSamples({
  scanKey, groups, openNodes, previewId, skippedKeys, read,
}: ReviewSamplesOptions) {
  const [pages, setPages] = useState<Record<number, LoadedPage>>({});
  const [replies, setReplies] = useState<Record<number, SettledCode>>({});
  const unticked = useMemo(() => occurrencesByNode(skippedKeys), [skippedKeys]);

  const views = useMemo(() => groups.map((group) => {
    const { nodeId } = group;
    const left = unticked.get(nodeId) ?? [];
    const page = pages[nodeId]?.scanKey === scanKey ? pages[nodeId] : undefined;
    const partial = !page || page.samples.length < page.total;
    // An unticked change from before this scan can be anywhere in its chapter, or gone.
    const lost = partial && left.some((occ) =>
      !page?.samples.some((sample) => (sample.block_index ?? null) === (occ.block_index ?? null)));

    const inCode = page ? untickedInCode(page.samples, left) : [];
    const code = inCode.map(keyOf).join(' ');
    const reply = replies[nodeId]?.scanKey === scanKey ? replies[nodeId] : undefined;
    // The last answer stays in place until the next one is here.
    const held = new Set(inCode.map((occ) => occ.block_index));
    const samples = page && reply && held.size
      ? page.samples.map((sample) => (held.has(sample.block_index) && reply.blocks.get(sample.block_index)) || sample)
      : page?.samples;
    const listed = !lost && left.length ? collectOccurrenceKeys(samples ?? []) : undefined;

    const chapter: ReviewChapter = {
      ...group,
      count: group.count + countChanges(samples ?? []) - countChanges(page?.samples ?? []),
      samples,
      remaining: page ? page.total - page.samples.length : 0,
      loading: page?.loading ?? false,
      skipped: listed ? left.filter((occ) => listed.has(keyOf(occ))).length : left.length,
    };
    return { chapter, page, partial, lost, code: reply?.unticked === code ? '' : code };
  }), [groups, unticked, pages, replies, scanKey]);

  // One read at a time, the chapter on the paper first. A chapter that is only open needs one page.
  const wanted = views.find(({ chapter, partial }) => partial && chapter.nodeId === previewId)
    ?? views.find(({ lost }) => lost)
    ?? views.find(({ chapter, page }) => !page && openNodes.has(chapter.nodeId));
  const wantedId = wanted?.chapter.nodeId;
  const wantsAll = wanted !== undefined && (wantedId === previewId || wanted.lost);
  useEffect(() => {
    if (wantedId === undefined) return;
    let cancelled = false;
    const load = async () => {
      if (!wantsAll) return read(wantedId, 0, GROUP_PAGE_SIZE);
      const samples = await fetchAllSamplePages(
        (offset) => read(wantedId, offset, CHAPTER_PAGE_SIZE), () => cancelled,
      );
      return samples && { samples, total: samples.length };
    };
    void load().then((page) => {
      if (cancelled || !page) return;
      setPages((prev) => ({ ...prev, [wantedId]: { ...page, scanKey, loading: false } }));
    });
    return () => { cancelled = true; };
  }, [wantedId, wantsAll, scanKey, read]);

  const unsettled = views.find(({ code }) => code);
  const code = unsettled?.code;
  const codePage = unsettled?.page?.samples;
  useEffect(() => {
    if (!code || !codePage) return;
    let cancelled = false;
    const left = buildOccurrenceList(code.split(' '));
    const nodeId = left[0]!.node_id;
    const held = new Set(left.map((occ) => occ.block_index));
    void settleCodeBlocks(
      codePage.filter((sample) => held.has(sample.block_index)),
      left,
      (skip) => fetchAllSamplePages((offset) => read(nodeId, offset, CHAPTER_PAGE_SIZE, skip), () => cancelled),
    ).then((settled) => {
      if (cancelled || !settled) return;
      const blocks = new Map(settled.map((sample) => [sample.block_index, sample]));
      setReplies((prev) => ({ ...prev, [nodeId]: { scanKey, unticked: code, blocks } }));
    });
    return () => { cancelled = true; };
  }, [code, codePage, scanKey, read]);

  const loadMore = useCallback(async (nodeId: number) => {
    const page = pages[nodeId];
    if (page?.scanKey !== scanKey || page.loading) return;
    // A read of the whole chapter can take the place of this page in the meantime.
    const update = (next: Partial<LoadedPage>) => setPages((prev) =>
      prev[nodeId]?.samples === page.samples ? { ...prev, [nodeId]: { ...page, ...next } } : prev);
    update({ loading: true });
    const more = await read(nodeId, page.samples.length, GROUP_PAGE_SIZE);
    update({ loading: false, ...(more && { ...more, samples: [...page.samples, ...more.samples] }) });
  }, [pages, read, scanKey]);

  return {
    chapters: useMemo(() => views.map(({ chapter }) => chapter), [views]),
    settled: !unsettled && !views.some(({ lost }) => lost),
    loadMore,
  };
}
