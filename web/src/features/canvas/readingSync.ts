import type { BookDiagnostics, ChapterMetrics } from '@/client/types';
import { spreadStart } from './spreadMath';

export interface SpreadChapterHit {
  chapter: ChapterMetrics;
  /** The 1-based book page within `chapter` used to estimate reading progress. */
  page: number;
}

export interface TextDraftTarget {
  nodeId: number;
  blockIndex: number;
}

/**
 * Resolves the chapter visible on `spreadPage`. When `spreadPage` lands on a blank verso facing a
 * recto chapter start (e.g. page 2 beside a chapter starting on page 3), falls back to the facing
 * page of the same spread so switching to Text view opens what the reader is looking at.
 */
export function chapterForSpreadPage(
  diagnostics: BookDiagnostics | null | undefined,
  spreadPage: number,
): SpreadChapterHit | null {
  if (!diagnostics || diagnostics.chapters.length === 0 || diagnostics.total_pages <= 0) {
    return null;
  }
  const page = Math.max(1, Math.min(diagnostics.total_pages, Math.round(spreadPage)));
  const direct = diagnostics.chapters.find((c) => page >= c.start_page && page <= c.end_page);
  if (direct) return { chapter: direct, page };

  const start = spreadStart(page, diagnostics.total_pages);
  if (start >= 2) {
    const facing = page === start ? start + 1 : start;
    if (facing >= 1 && facing <= diagnostics.total_pages) {
      const sibling = diagnostics.chapters.find(
        (c) => facing >= c.start_page && facing <= c.end_page,
      );
      if (sibling) return { chapter: sibling, page: facing };
    }
  }
  return null;
}

/**
 * Maps a 1-based page inside `[startPage, endPage]` to the approximate 0-based block index at the
 * top of that page. Uses `ceil` so whenever `totalBlocks >= pageSpan`, mapping back via
 * `blockIndexToSpreadPage` recovers the exact same page.
 */
export function spreadPageToBlockIndex(
  page: number,
  startPage: number,
  endPage: number,
  totalBlocks: number,
): number {
  if (totalBlocks <= 1 || endPage <= startPage) return 0;
  const clamped = Math.max(startPage, Math.min(endPage, Math.round(page)));
  const span = endPage - startPage + 1;
  const idx = Math.ceil(((clamped - startPage) * totalBlocks) / span);
  return Math.max(0, Math.min(totalBlocks - 1, idx));
}

/**
 * Maps a 0-based block index inside `[0, totalBlocks - 1]` to its approximate 1-based page inside
 * `[startPage, endPage]`.
 */
export function blockIndexToSpreadPage(
  blockIndex: number,
  totalBlocks: number,
  startPage: number,
  endPage: number,
): number {
  if (totalBlocks <= 1 || endPage <= startPage) return Math.max(1, startPage);
  const clamped = Math.max(0, Math.min(totalBlocks - 1, Math.round(blockIndex)));
  const span = endPage - startPage + 1;
  const offset = Math.min(span - 1, Math.floor((clamped * span) / totalBlocks));
  return startPage + offset;
}

/** Parses a `${nodeId}:${blockIndex}` key from `StudioState.textDrafts`. */
export function parseDraftKey(key: string): TextDraftTarget | null {
  const sep = key.indexOf(':');
  if (sep <= 0 || sep === key.length - 1) return null;
  const nodeStr = key.slice(0, sep);
  const blockStr = key.slice(sep + 1);
  if (!/^\d+$/.test(nodeStr) || !/^\d+$/.test(blockStr)) return null;
  const nodeId = Number(nodeStr);
  const blockIndex = Number(blockStr);
  if (!Number.isSafeInteger(nodeId) || !Number.isSafeInteger(blockIndex)) return null;
  return { nodeId, blockIndex };
}

/**
 * Picks the best uncommitted draft to jump to when the user clicks the Status Bar draft pill.
 * Prefers a draft in `preferredNodeId` (when not excluded), otherwise chooses the earliest chapter
 * in literary order and its lowest block index.
 */
export function pickFirstDraftTarget(
  textDrafts: Readonly<Record<string, unknown>>,
  orderedLeafIds: readonly number[],
  opts?: { preferredNodeId?: number | null; excludeNodeId?: number | null },
): TextDraftTarget | null {
  const targets: TextDraftTarget[] = [];
  for (const key of Object.keys(textDrafts)) {
    const parsed = parseDraftKey(key);
    if (parsed) targets.push(parsed);
  }
  if (targets.length === 0) return null;

  const excluded = opts?.excludeNodeId ?? null;
  const eligible =
    excluded !== null && targets.some((t) => t.nodeId !== excluded)
      ? targets.filter((t) => t.nodeId !== excluded)
      : targets;

  const preferred = opts?.preferredNodeId ?? null;
  if (preferred !== null && preferred !== excluded) {
    const inPreferred = eligible.filter((t) => t.nodeId === preferred);
    if (inPreferred.length > 0) {
      inPreferred.sort((a, b) => a.blockIndex - b.blockIndex);
      return inPreferred[0];
    }
  }

  const orderIndex = new Map<number, number>();
  orderedLeafIds.forEach((id, idx) => orderIndex.set(id, idx));

  eligible.sort((a, b) => {
    const oa = orderIndex.get(a.nodeId) ?? Number.MAX_SAFE_INTEGER;
    const ob = orderIndex.get(b.nodeId) ?? Number.MAX_SAFE_INTEGER;
    if (oa !== ob) return oa - ob;
    if (a.nodeId !== b.nodeId) return a.nodeId - b.nodeId;
    return a.blockIndex - b.blockIndex;
  });
  return eligible[0];
}
