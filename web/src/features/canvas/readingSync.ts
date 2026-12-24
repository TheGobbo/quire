import type {
  BookDiagnostics,
  ChapterMetrics,
  ChapterView,
  DuplexMode,
  SignaturePlan,
  StructureReport,
} from '@/client/types';
import { chapterLocation } from '@/state/structureTree';
import {
  resolveLogicalPageForSource,
  signatureOfSheet,
  signatureRange,
} from './signatureRuns';
import {
  decodeOutputSide,
  encodeOutputSide,
  sheetIndexForPage,
  sheetLocationForPage,
  sheetSlotInSignature,
  spreadStart,
} from './spreadMath';

export interface SpreadChapterHit {
  chapter: ChapterMetrics;
  /** The 1-based book page within `chapter` used to estimate reading progress. */
  page: number;
}

export interface TextDraftTarget {
  nodeId: number;
  blockIndex: number;
}

export interface SelectionPageInput {
  diagnostics: BookDiagnostics | null | undefined;
  structure: StructureReport | null | undefined;
  nodeId: number | null;
  chapter?: Pick<ChapterView, 'node_id' | 'total_blocks'> | null;
  readingBlock?: number;
  /** 1-based page inside Quick Preview when matching the selected chapter. */
  previewSpreadPage?: number;
  chapterPreviewNodeId?: number | null;
  /** Specific illustration occurrence key (`nodeId:blockIndex`) when jumping to a figure. */
  occurrenceKey?: string;
}

/** Minimal store state shape accepted by the cross-view position helpers. */
export interface ReadingPositionSnapshot {
  diagnostics: BookDiagnostics | null;
  structure: StructureReport | null;
  activeVolumeId: number;
  selectedNodeId: number | null;
  activeChapter: Pick<ChapterView, 'node_id' | 'total_blocks'> | null;
  activeSpreadPage: number;
  previewSpreadPage: number;
  chapterPreview: { node_id: number } | null;
}

export interface SelectionPageTarget {
  /** 1-based compiled book page. */
  page: number;
  kind: 'figure' | 'divider' | 'chapter';
  chapter?: ChapterMetrics;
  divider?: NonNullable<BookDiagnostics['special_pages']>[number];
}

export interface TargetSheetResolution {
  /** 0-based output PDF side index (clamped when `outputPdfPages` is provided). */
  sheetIndex: number;
  /** 1-based physical sheet number and side holding the target page. */
  location: { sheetNum: number; side: 'front' | 'back' };
  /** True when the target's side was omitted by `fronts_only`/`backs_only` and we fell back to `shownSide`. */
  omittedSide: boolean;
  /** Physical side actually displayed at `sheetIndex`. */
  shownSide: 'front' | 'back';
}

/** A printed page can contain several chapters. Keep the selected one while it is on that page. */
export function chapterOnPage(
  chapters: readonly ChapterMetrics[],
  page: number,
  preferredNodeId?: number | null,
): ChapterMetrics | undefined {
  let first: ChapterMetrics | undefined;
  for (const chapter of chapters) {
    if (page < chapter.start_page || page > chapter.end_page) continue;
    if (preferredNodeId == null || chapter.node_id === preferredNodeId) return chapter;
    first ??= chapter;
  }
  return first;
}

/**
 * Resolves the chapter visible on `spreadPage`. When `spreadPage` lands on a blank verso facing a
 * recto chapter start (e.g. page 2 beside a chapter starting on page 3), falls back to the facing
 * page of the same spread so switching to Text view opens what the reader is looking at.
 */
export function chapterForSpreadPage(
  diagnostics: BookDiagnostics | null | undefined,
  spreadPage: number,
  preferredNodeId?: number | null,
): SpreadChapterHit | null {
  if (!diagnostics || diagnostics.chapters.length === 0 || diagnostics.total_pages <= 0) {
    return null;
  }
  const page = Math.max(1, Math.min(diagnostics.total_pages, Math.round(spreadPage)));
  const direct = chapterOnPage(diagnostics.chapters, page, preferredNodeId);
  if (direct) return { chapter: direct, page };

  const start = spreadStart(page, diagnostics.total_pages);
  if (start >= 2) {
    const facing = page === start ? start + 1 : start;
    if (facing >= 1 && facing <= diagnostics.total_pages) {
      const sibling = chapterOnPage(diagnostics.chapters, facing, preferredNodeId);
      if (sibling) return { chapter: sibling, page: facing };
    }
  }
  return null;
}

/**
 * Resolves a chapter actually printed on an imposed sheet: prefers an exact match on
 * `preferredPage` when printed on the sheet, then checks exact printed pages on the visible
 * `sidePages`, then falls back to exact printed pages on `sheetPages`. Never performs Design's
 * facing-page fallback (which could invent a chapter page excluded from a custom range).
 */
export function chapterForSheetPages(
  diagnostics: BookDiagnostics | null | undefined,
  sidePages: readonly number[],
  sheetPages: readonly number[],
  preferredNodeId?: number | null,
  preferredPage?: number | null,
): SpreadChapterHit | null {
  if (!diagnostics || diagnostics.chapters.length === 0 || diagnostics.total_pages <= 0) {
    return null;
  }
  if (preferredPage != null && sheetPages.includes(preferredPage)) {
    const direct = chapterOnPage(diagnostics.chapters, preferredPage, preferredNodeId);
    if (direct) return { chapter: direct, page: preferredPage };
  }
  const probe = (pages: readonly number[]): SpreadChapterHit | null => {
    let first: SpreadChapterHit | null = null;
    for (const page of pages) {
      const chapter = chapterOnPage(diagnostics.chapters, page, preferredNodeId);
      if (!chapter) continue;
      if (preferredNodeId != null && chapter.node_id === preferredNodeId) {
        return { chapter, page };
      }
      first ??= { chapter, page };
    }
    return first;
  };
  return probe(sidePages) ?? probe(sheetPages);
}

export interface ImposedSheetSource {
  plan?: SignaturePlan | null;
  imposition: {
    duplex_mode: DuplexMode;
    reverse_manual_backs: boolean;
  };
}

export interface ImposedSheetTarget {
  /** 1-based compiled book page for Design/Spread view (preserves front matter such as Page 1). */
  page: number;
  /** Exact printed chapter and page for Manuscript/Text view, or null on front/back matter-only sheets. */
  chapterHit: SpreadChapterHit | null;
}

/**
 * Resolves the canonical printed page and chapter for `activeSheetIndex` on `sheets`, shared by
 * Design and Manuscript so both views agree on the destination of an imposed sheet. Pass
 * `preferredNodeId = null` when a manual sheet turn in Print owns navigation.
 */
export function resolveImposedSheetTarget(
  diagnostics: BookDiagnostics | null | undefined,
  sheets: ImposedSheetSource | null | undefined,
  activeSheetIndex: number,
  preferredNodeId?: number | null,
): ImposedSheetTarget | null {
  if (!diagnostics || diagnostics.total_pages <= 0 || !sheets?.plan) return null;
  const { sidePages, sheetPages } = sourcePagesOnSheet(
    sheets.plan,
    activeSheetIndex,
    sheets.imposition.duplex_mode,
    sheets.imposition.reverse_manual_backs,
  );
  if (sidePages.length === 0 && sheetPages.length === 0) return null;
  const clamp = (page: number) => Math.max(1, Math.min(diagnostics.total_pages, Math.round(page)));
  const chapterHit = chapterForSheetPages(diagnostics, sidePages, sheetPages, preferredNodeId);
  if (preferredNodeId != null && chapterHit) {
    return { page: clamp(chapterHit.page), chapterHit };
  }
  const firstPage = sidePages[0] ?? sheetPages[0];
  if (firstPage !== undefined) {
    return { page: clamp(firstPage), chapterHit };
  }
  return chapterHit ? { page: clamp(chapterHit.page), chapterHit } : null;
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
  opts?: {
    preferredNodeId?: number | null;
    excludeNodeId?: number | null;
    visibleRange?: { start: number; end: number } | null;
  },
): TextDraftTarget | null {
  const targets: TextDraftTarget[] = [];
  for (const key of Object.keys(textDrafts)) {
    const parsed = parseDraftKey(key);
    if (parsed) targets.push(parsed);
  }
  if (targets.length === 0) return null;

  const excluded = opts?.excludeNodeId ?? null;
  const range = opts?.visibleRange;
  const outside = targets.filter((t) => t.nodeId !== excluded ||
    (range && (t.blockIndex < range.start || t.blockIndex >= range.end)));
  const eligible = outside.length ? outside : targets;

  const preferred = opts?.preferredNodeId ?? null;
  if (preferred !== null && (preferred !== excluded || range)) {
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

/**
 * Resolves the 1-based compiled book page for the current selection (figure occurrence, container
 * divider at block 0, or chapter with reading-block / preview-page offset). Returns `null` when
 * uncompiled or when the selected item is excluded from the active compiled book.
 */
export function targetPageForSelection(input: SelectionPageInput): SelectionPageTarget | null {
  const { diagnostics, structure, nodeId, chapter: activeChapter, occurrenceKey } = input;
  if (!diagnostics || diagnostics.total_pages <= 0) return null;
  const clamp = (page: number) => Math.max(1, Math.min(diagnostics.total_pages, Math.round(page)));
  const loc = nodeId !== null ? chapterLocation(structure ?? null, nodeId) : null;
  const leafId = loc ? loc.leafId : (activeChapter?.node_id ?? null);
  const chapter = leafId !== null ? diagnostics.chapters.find((c) => c.node_id === leafId) : undefined;

  if (occurrenceKey) {
    const figPage = diagnostics.image_pages?.[occurrenceKey];
    if (figPage !== undefined) {
      return { page: clamp(figPage), kind: 'figure', chapter };
    }
  }

  const readingBlock = Math.max(0, input.readingBlock ?? 0);
  if (nodeId !== null && loc?.container && loc.volumeId !== null && readingBlock === 0) {
    const divider = diagnostics.special_pages?.find(
      (p) => p.kind === 'divider_page' && p.node_id === nodeId,
    );
    if (divider) {
      return { page: clamp(divider.page), kind: 'divider', divider, chapter };
    }
  }

  if (!chapter) return null;
  if (readingBlock > 0 && activeChapter && activeChapter.node_id === leafId && activeChapter.total_blocks > 0) {
    return {
      page: clamp(blockIndexToSpreadPage(readingBlock, activeChapter.total_blocks, chapter.start_page, chapter.end_page)),
      kind: 'chapter',
      chapter,
    };
  }
  if ((input.previewSpreadPage ?? 1) > 1 && input.chapterPreviewNodeId === leafId) {
    return {
      page: clamp(Math.min(chapter.end_page, chapter.start_page + Math.round(input.previewSpreadPage!) - 1)),
      kind: 'chapter',
      chapter,
    };
  }
  return { page: clamp(chapter.start_page), kind: 'chapter', chapter };
}

/**
 * True when the reader is still at the untouched opening of the active book (no explicit
 * navigation yet, first chapter, block 0, page 1 of Quick Preview), so a default compile lands
 * on Page 1 (Title Page).
 */
export function isAtBookOpening(input: {
  structure: StructureReport | null | undefined;
  volumeId: number;
  diagnostics: BookDiagnostics;
  nodeId: number | null;
  readingBlock: number;
  previewSpreadPage: number;
  openingUntouched?: boolean;
}): boolean {
  if (input.openingUntouched === false) return false;
  if (input.readingBlock > 0 || input.previewSpreadPage > 1) {
    return false;
  }
  if (input.nodeId === null) return true;
  const loc = chapterLocation(input.structure ?? null, input.nodeId);
  if (loc.container) return false;
  const activeVol = input.structure?.volumes.find((v) => v.volume_id === input.volumeId);
  const firstNode = activeVol?.first_node ?? input.diagnostics.chapters[0]?.node_id ?? null;
  return firstNode !== null && input.nodeId === firstNode;
}

/**
 * Computes the 1-based Spread page after compiling a book: preserves `activeSpreadPage` when
 * `preservePage` is set, keeps Page 1 (Title Page) at book opening, and otherwise lands on
 * `targetPageForSelection` (non-first chapter, container divider, reading block, or preview page).
 */
export function compileLandingPage(
  input: SelectionPageInput & {
    volumeId: number;
    activeSpreadPage: number;
    preservePage: boolean;
    openingUntouched?: boolean;
  },
): number {
  const total = Math.max(1, input.diagnostics?.total_pages ?? 1);
  const clamp = (page: number) => Math.max(1, Math.min(total, Math.round(page)));
  if (input.preservePage) return clamp(input.activeSpreadPage);
  if (!input.diagnostics) return 1;
  const readingBlock = Math.max(0, input.readingBlock ?? 0);
  const previewSpreadPage = input.previewSpreadPage ?? 1;
  if (
    isAtBookOpening({
      structure: input.structure,
      volumeId: input.volumeId,
      diagnostics: input.diagnostics,
      nodeId: input.nodeId,
      readingBlock,
      previewSpreadPage,
      openingUntouched: input.openingUntouched,
    })
  ) {
    return 1;
  }
  const target = targetPageForSelection(input);
  return target ? clamp(target.page) : 1;
}

/**
 * Convenience adapter from a store snapshot to `SelectionPageInput`. Pass
 * `includePreviewOffset: true` only when restoring a Quick Preview page across a compile; explicit
 * chapter picks (`selectNode`) leave it false so stale preview offsets never shift chapter starts.
 */
export function selectionPageInput(
  state: ReadingPositionSnapshot,
  overrides?: {
    diagnostics?: BookDiagnostics | null;
    nodeId?: number | null;
    readingBlock?: number;
    occurrenceKey?: string;
    includePreviewOffset?: boolean;
  },
): SelectionPageInput {
  const includePreview = overrides?.includePreviewOffset === true;
  return {
    diagnostics: overrides?.diagnostics !== undefined ? overrides.diagnostics : state.diagnostics,
    structure: state.structure,
    nodeId: overrides?.nodeId !== undefined ? overrides.nodeId : state.selectedNodeId,
    chapter: state.activeChapter,
    readingBlock: overrides?.readingBlock ?? 0,
    previewSpreadPage: includePreview ? state.previewSpreadPage : 1,
    chapterPreviewNodeId: includePreview ? (state.chapterPreview?.node_id ?? null) : null,
    occurrenceKey: overrides?.occurrenceKey,
  };
}

/**
 * Maps a 1-based compiled book page to the 0-based output PDF index in `plan`, accounting for
 * `source_page_indices` (exclusions / custom ranges) and `fronts_only` / `backs_only` fallback.
 */
export function sheetIndexForTargetPage(
  plan: SignaturePlan,
  targetPage: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
  outputPdfPages?: number,
): TargetSheetResolution | null {
  const logicalPage = resolveLogicalPageForSource(
    plan,
    targetPage,
    duplexMode,
    reverseManualBacks,
  );
  if (logicalPage === null) return null;
  const location = sheetLocationForPage(plan, logicalPage);
  if (!location) return null;
  const clamp = (idx: number) =>
    outputPdfPages && outputPdfPages > 0 ? Math.max(0, Math.min(idx, outputPdfPages - 1)) : idx;
  const exact = sheetIndexForPage(plan, logicalPage, duplexMode, reverseManualBacks);
  if (exact !== null) {
    return {
      sheetIndex: clamp(exact),
      location,
      omittedSide: false,
      shownSide: location.side,
    };
  }
  if (duplexMode === 'fronts_only' || duplexMode === 'backs_only') {
    const shownSide = duplexMode === 'fronts_only' ? 'front' : 'back';
    const fallbackIdx = encodeOutputSide(
      location.sheetNum,
      shownSide,
      plan.total_sheets,
      duplexMode,
      reverseManualBacks,
    );
    return {
      sheetIndex: clamp(fallbackIdx),
      location,
      omittedSide: true,
      shownSide,
    };
  }
  return null;
}

/**
 * Sorted unique 1-based source pages printed on the physical sheet side at `activeSheetIndex`,
 * alongside all sorted unique 1-based source pages on both sides of that physical sheet.
 */
export function sourcePagesOnSheet(
  plan: SignaturePlan,
  activeSheetIndex: number,
  duplexMode: DuplexMode = 'duplex',
  reverseManualBacks = true,
): { sidePages: number[]; sheetPages: number[] } {
  if (!plan.logical_pages || plan.total_sheets <= 0) {
    return { sidePages: [], sheetPages: [] };
  }
  const { sheetNum, side } = decodeOutputSide(
    activeSheetIndex,
    plan.total_sheets,
    duplexMode,
    reverseManualBacks,
  );
  if (sheetNum < 1 || sheetNum > plan.total_sheets) {
    return { sidePages: [], sheetPages: [] };
  }
  const range = signatureRange(plan, signatureOfSheet(plan, sheetNum));
  if (!range) return { sidePages: [], sheetPages: [] };

  const pps = plan.pages_per_sheet ?? 4;
  const contentStart = (plan.front_flyleaf_pages ?? 0) + (plan.leading_blank_pages ?? 0);
  const targetOffset = sheetNum - 1 - range.firstSheet;
  const sideSet = new Set<number>();
  const sheetSet = new Set<number>();
  for (let logical = range.firstLogical; logical < range.endLogical; logical += 1) {
    const rel = contentStart + logical - range.pageOffset;
    const slot = sheetSlotInSignature(range.sheets, pps, rel);
    if (slot.sheetOffset !== targetOffset) continue;
    const srcPage = (plan.source_page_indices?.[logical] ?? logical) + 1;
    sheetSet.add(srcPage);
    if (slot.side === side) sideSet.add(srcPage);
  }
  return {
    sidePages: [...sideSet].sort((a, b) => a - b),
    sheetPages: [...sheetSet].sort((a, b) => a - b),
  };
}
