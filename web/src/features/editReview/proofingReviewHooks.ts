import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type { QWindowedListHandle } from '@/ui';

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
