import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { SplitReviewRow } from '@/features/splitChapters/splitChaptersModel';
import type { ProofingTool } from '@/state/studioStore';
import { type QWindowedListHandle, useRangeSelection } from '@/ui';
import type { ReviewTreeRow } from './editReviewModel';

/** Rows that stand for changes the list does not show. A range never reaches across one. */
const isGap = (row: ReviewTreeRow | SplitReviewRow) =>
  row.kind === 'more' || row.kind === 'loading' || row.kind === 'unlisted' || (row.kind === 'group' && !row.open);

export function useReviewRange(rows: readonly (ReviewTreeRow | SplitReviewRow)[], scope: unknown) {
  const selectable = useMemo(() => {
    const keys: (string | null)[] = [];
    for (const row of rows) {
      if (row.kind === 'change') keys.push(row.item.key);
      else if (row.kind === 'candidate' && !row.candidate.unavailable) keys.push(row.key);
      else if (isGap(row)) keys.push(null);
    }
    return keys;
  }, [rows]);
  return useRangeSelection(selectable, scope);
}

export function useReviewRules(tool: ProofingTool, compact: boolean, hasFindings: boolean) {
  const [expanded, setRulesOpen] = useState<boolean>();
  const rulesOpen = expanded ?? (tool === 'find' || (!compact && !hasFindings));
  return { rulesOpen, setRulesOpen };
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
