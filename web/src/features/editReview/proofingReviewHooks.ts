import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ChangeOccurrence, TypographyDiffSample } from '@/client/types';
import type { SplitReviewRow } from '@/features/splitChapters/splitChaptersModel';
import { type QWindowedListHandle, useRangeSelection } from '@/ui';
import {
  buildOccurrenceList, fetchAllSamplePages, mergeReread, type ReviewTreeRow, type SamplePage, untickedInCode,
} from './editReviewModel';

export function useReviewRange(rows: readonly (ReviewTreeRow | SplitReviewRow)[], scope: unknown) {
  const selectable = useMemo(() => {
    const keys: (string | null)[] = [];
    for (const row of rows) {
      if (row.kind === 'change') keys.push(row.item.key);
      else if (row.kind === 'candidate' && !row.candidate.unavailable) keys.push(row.key);
      else if (row.kind === 'more' || row.kind === 'loading' || (row.kind === 'group' && !row.open)) {
        keys.push(null);
      }
    }
    return keys;
  }, [rows]);
  return useRangeSelection(selectable, scope);
}

export function useReviewList(activeNodeId: number | null) {
  const [openNodes, setOpenNodes] = useState<ReadonlySet<number>>(
    () => new Set(activeNodeId !== null ? [activeNodeId] : []),
  );
  const [preview, setPreview] = useState(false);
  const [pulseToken, setPulseToken] = useState(0);
  const arrive = () => {
    setPreview(true);
    setPulseToken((token) => token + 1);
  };
  const listRef = useRef<QWindowedListHandle>(null);
  const toggleGroup = useCallback((nodeId: number) => {
    setOpenNodes((prev) => {
      const next = new Set(prev);
      if (!next.delete(nodeId)) next.add(nodeId);
      return next;
    });
  }, []);
  const revealGroup = useCallback((nodeId: number) => {
    setOpenNodes((prev) => prev.has(nodeId) ? prev : new Set(prev).add(nodeId));
  }, []);
  return { openNodes, toggleGroup, revealGroup, listRef, preview, setPreview, pulseToken, arrive };
}

/**
 * `samples` with every ticked change as the edit makes it. In a code block that depends on which of
 * the others are ticked too, so `read` reads one with unticked changes again without them.
 */
export function useTickedSamples(
  samples: readonly TypographyDiffSample[] | undefined,
  skippedSet: ReadonlySet<string>,
  read: (offset: number, skip: ChangeOccurrence[]) => Promise<SamplePage<TypographyDiffSample> | null>,
): readonly TypographyDiffSample[] | undefined {
  // One string, so ticks elsewhere do not start another read.
  const unticked = useMemo(() => untickedInCode(samples ?? [], skippedSet).join(' '), [samples, skippedSet]);
  const [reply, setReply] = useState<{ unticked: string; read: typeof read; samples: TypographyDiffSample[] }>();
  useEffect(() => {
    if (!unticked) return;
    let cancelled = false;
    const skip = buildOccurrenceList(unticked.split(' '));
    void fetchAllSamplePages((offset) => read(offset, skip), () => cancelled).then((samples) => {
      if (samples) setReply({ unticked, read, samples });
    });
    return () => { cancelled = true; };
  }, [unticked, read]);
  return useMemo(
    () => samples && unticked && reply?.unticked === unticked && reply.read === read
      ? mergeReread(samples, reply.samples, new Set(unticked.split(' ')))
      : samples,
    [samples, unticked, reply, read],
  );
}

// A phone's list has no measurable viewport until the reader returns from Preview.
export function useRevealHit(
  list: ReturnType<typeof useReviewList>,
  index: number,
) {
  const { listRef, preview } = list;
  useLayoutEffect(() => {
    if (index >= 0) listRef.current?.scrollToIndex(index, 'nearest');
  }, [index, listRef, preview]);
}
