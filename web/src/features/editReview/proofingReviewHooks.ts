import { useCallback, useEffect, useRef, useState } from 'react';
import type { EditToolState } from '@/state/store/types';
import { useStudioSelector, useStudioStoreApi } from '@/state/studioStore';
import { modalDialogOpen, type QWindowedListHandle } from '@/ui';
import { restoreEditOpener } from './editFocus';
import { PROOFING_CHROME } from './ProofingReviewFrame';
import type { ProofingTool } from './proofingTools';

const REVIEW_DIALOGS = Object.values(PROOFING_CHROME)
  .map((chrome) => `[data-testid="${chrome.dialogTestId}"]`)
  .join(', ');

/**
 * Remembers the control that opened a review and returns a callback that puts focus back on it,
 * or on the tool's ribbon button when it is gone.
 */
export function useReviewOpener(tool: ProofingTool | null): (closing: ProofingTool) => void {
  const openerRef = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (tool) {
      const active = document.activeElement;
      if (active instanceof HTMLElement && active !== document.body && !active.closest(REVIEW_DIALOGS)) {
        openerRef.current = active;
      }
    }
  }, [tool]);
  return useCallback((closing: ProofingTool) => {
    restoreEditOpener(openerRef.current, PROOFING_CHROME[closing].ribbonTestId);
  }, []);
}

/**
 * Window Escape for the review panel. Modals, the left-pane drawer and an active block editor
 * handle their own Escape first.
 */
export function useReviewEscape(active: boolean, onEscape: () => void) {
  useEffect(() => {
    if (!active) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      onEscape();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [active, onEscape]);
}

/** Counts rescans asked for by the body itself or by the phone sheet header (`rescanRequest`). */
export function useRescanRequests(rescanRequest: number): [number, () => void] {
  const [manualRescan, setManualRescan] = useState(0);
  const lastExternalRescanRef = useRef(rescanRequest);
  useEffect(() => {
    if (rescanRequest !== lastExternalRescanRef.current) {
      lastExternalRescanRef.current = rescanRequest;
      setManualRescan((n) => n + 1);
    }
  }, [rescanRequest]);
  const requestRescan = useCallback(() => setManualRescan((n) => n + 1), []);
  return [manualRescan, requestRescan];
}

/**
 * Expanded group node IDs. A fresh review opens the active chapter's group; a body remounted after
 * phone peek reopens the groups the panel saved through `onOpenNodesChange`.
 */
export function useOpenGroups(
  initialOpenNodes: ReadonlySet<number> | null,
  activeNodeId: number | null,
  onOpenNodesChange: ((nodes: ReadonlySet<number>) => void) | undefined,
) {
  const [openNodes, setOpenNodes] = useState<ReadonlySet<number>>(
    () =>
      initialOpenNodes
        ? new Set(initialOpenNodes)
        : new Set(activeNodeId !== null ? [activeNodeId] : []),
  );

  useEffect(() => {
    onOpenNodesChange?.(openNodes);
  }, [openNodes, onOpenNodesChange]);

  const toggleGroup = useCallback((nodeId: number) => {
    setOpenNodes((prev) => {
      const next = new Set(prev);
      if (!next.delete(nodeId)) next.add(nodeId);
      return next;
    });
  }, []);

  return { openNodes, toggleGroup };
}

/**
 * Phone peek plumbing for a review list: publishes the rows the Return bar steps through, saves
 * the list scroll before a jump steps the sheet aside, and restores it once rows return.
 */
export function usePhonePeek({
  phoneMode,
  rulesView,
  rowCount,
  peekItems,
  onJumpPeek,
}: {
  phoneMode: boolean;
  rulesView: boolean;
  rowCount: number;
  peekItems: EditToolState['peekItems'];
  onJumpPeek: (() => void) | undefined;
}) {
  const storeApi = useStudioStoreApi();
  const patchEditTool = useStudioSelector((s) => s.patchEditTool);
  const listRef = useRef<QWindowedListHandle | null>(null);
  const restoredScrollRef = useRef(false);
  const lastPeekSigRef = useRef('');

  // Restore saved list scroll offset when returning from phone peek once rows are populated.
  useEffect(() => {
    if (!phoneMode || rulesView || restoredScrollRef.current || rowCount === 0) return;
    const savedTop = storeApi.getState().editTool.listScrollTop;
    restoredScrollRef.current = true;
    if (savedTop <= 0) return;
    const frame = window.requestAnimationFrame(() => {
      const el = listRef.current?.element;
      if (el) el.scrollTop = savedTop;
    });
    return () => window.cancelAnimationFrame(frame);
  }, [phoneMode, rulesView, rowCount, storeApi]);

  // Keep ordered visible occurrences synced in store so the phone Return bar can step Prev/Next.
  useEffect(() => {
    if (!phoneMode) return;
    const sig = `${peekItems.length}:${peekItems[0]?.key ?? ''}:${peekItems[peekItems.length - 1]?.key ?? ''}`;
    if (sig === lastPeekSigRef.current) return;
    lastPeekSigRef.current = sig;
    patchEditTool({ peekItems });
  }, [phoneMode, peekItems, patchEditTool]);

  /** Runs a jump; on phone, saves the list scroll first and steps the sheet aside after. */
  const peek = useCallback(
    (jump: () => void) => {
      if (phoneMode) patchEditTool({ listScrollTop: listRef.current?.element?.scrollTop ?? 0 });
      jump();
      if (phoneMode) onJumpPeek?.();
    },
    [phoneMode, onJumpPeek, patchEditTool],
  );

  return { listRef, peek };
}
