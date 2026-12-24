import { useCallback, useEffect, useMemo, useState } from 'react';
import type { ChangeOccurrence, SampleWindow, TypographyDiffSample } from '@/client/types';
import {
  blockKeyOf, buildOccurrenceList, collectOccurrenceKeys, countChanges, fetchAllSamplePages, keyOf,
  occurrencesByBlock, occurrencesByNode, type ReviewGroupRow, type SamplePage, settleBlocks,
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

/** A title or block that was read again without the changes `unticked` names, which it still lists. */
interface SettledBlock {
  unticked: string;
  sample: TypographyDiffSample;
}

const namesOf = (occurrences: readonly ChangeOccurrence[]) => occurrences.map(keyOf).join(' ');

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
    window: SampleWindow,
    skip?: ChangeOccurrence[],
  ) => Promise<SamplePage<TypographyDiffSample> | null>;
}

/**
 * Reads the changes a review lists, and keeps them the ones Apply would write as the reader ticks: a
 * title or block is read again each time other changes in it are unticked. `settled` is false until
 * the list, the counts and the paper agree with the ticks.
 */
export function useReviewSamples({
  scanKey, groups, openNodes, previewId, skippedKeys, read,
}: ReviewSamplesOptions) {
  const [pages, setPages] = useState<Record<number, LoadedPage>>({});
  const [replies, setReplies] = useState<{ scanKey: string; blocks: ReadonlyMap<string, SettledBlock> }>();
  const unticked = useMemo(() => occurrencesByNode(skippedKeys), [skippedKeys]);

  const views = useMemo(() => groups.map((group) => {
    const { nodeId } = group;
    const left = unticked.get(nodeId) ?? [];
    const page = pages[nodeId]?.scanKey === scanKey ? pages[nodeId] : undefined;
    const partial = !page || page.samples.length < page.total;
    const byBlock = occurrencesByBlock(left);
    // An unticked change from before this scan can be anywhere in its chapter, or gone.
    const lost = partial && [...byBlock.keys()].some((key) =>
      !page?.samples.some((sample) => blockKeyOf(sample) === key));

    const toSettle: string[] = [];
    const samples = left.length ? page?.samples.map((sample) => {
      const here = byBlock.get(blockKeyOf(sample));
      if (!here) return sample;
      const reply = replies?.scanKey === scanKey ? replies.blocks.get(blockKeyOf(sample)) : undefined;
      const names = namesOf(here);
      if (reply?.unticked !== names) toSettle.push(names);
      // The last answer stays in place until the next one is here.
      return reply?.sample ?? sample;
    }) : page?.samples;
    const listed = !lost && left.length ? collectOccurrenceKeys(samples ?? []) : undefined;

    const chapter: ReviewChapter = {
      ...group,
      count: group.count + countChanges(samples ?? []) - countChanges(page?.samples ?? []),
      samples,
      remaining: page ? page.total - page.samples.length : 0,
      loading: page?.loading ?? false,
      skipped: listed ? left.filter((occ) => listed.has(keyOf(occ))).length : left.length,
    };
    return { chapter, page, partial, lost, toSettle: toSettle.join(' ') };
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
      if (!wantsAll) return read(wantedId, { offset: 0, limit: GROUP_PAGE_SIZE });
      const samples = await fetchAllSamplePages(
        (offset) => read(wantedId, { offset, limit: CHAPTER_PAGE_SIZE }), () => cancelled,
      );
      return samples && { samples, total: samples.length };
    };
    void load().then((page) => {
      if (cancelled || !page) return;
      setPages((prev) => ({ ...prev, [wantedId]: { ...page, scanKey, loading: false } }));
    });
    return () => { cancelled = true; };
  }, [wantedId, wantsAll, scanKey, read]);

  const unsettled = views.find(({ toSettle }) => toSettle);
  const toSettle = unsettled?.toSettle;
  const listed = unsettled?.page?.samples;
  useEffect(() => {
    if (!toSettle || !listed) return;
    let cancelled = false;
    const left = buildOccurrenceList(toSettle.split(' '));
    const nodeId = left[0]!.node_id;
    const byBlock = occurrencesByBlock(left);
    void settleBlocks(
      listed.filter((sample) => byBlock.has(blockKeyOf(sample))),
      left,
      (window, skip) => fetchAllSamplePages(
        (offset) => read(nodeId, { ...window, offset, limit: CHAPTER_PAGE_SIZE }, skip), () => cancelled,
      ),
    ).then((settled) => {
      if (cancelled || !settled) return;
      setReplies((prev) => {
        const blocks = new Map(prev?.scanKey === scanKey ? prev.blocks : undefined);
        for (const sample of settled) {
          const key = blockKeyOf(sample);
          blocks.set(key, { unticked: namesOf(byBlock.get(key)!), sample });
        }
        return { scanKey, blocks };
      });
    });
    return () => { cancelled = true; };
  }, [toSettle, listed, scanKey, read]);

  const loadMore = useCallback(async (nodeId: number) => {
    const page = pages[nodeId];
    if (page?.scanKey !== scanKey || page.loading) return;
    // A read of the whole chapter can take the place of this page in the meantime.
    const update = (next: Partial<LoadedPage>) => setPages((prev) =>
      prev[nodeId]?.samples === page.samples ? { ...prev, [nodeId]: { ...page, ...next } } : prev);
    update({ loading: true });
    const more = await read(nodeId, { offset: page.samples.length, limit: GROUP_PAGE_SIZE });
    update({ loading: false, ...(more && { ...more, samples: [...page.samples, ...more.samples] }) });
  }, [pages, read, scanKey]);

  return {
    chapters: useMemo(() => views.map(({ chapter }) => chapter), [views]),
    settled: !unsettled && !views.some(({ lost }) => lost),
    loadMore,
  };
}
