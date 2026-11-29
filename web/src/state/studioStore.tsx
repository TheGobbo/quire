import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  clearBrowserDraft,
  loadBrowserDraft,
  loadBrowserDraftMeta,
  saveBrowserDraft,
  type StoredDraftMeta,
} from '@/client/draftStore';
import { createQuireClient, NativeAuthRequiredError } from '@/client/factory';
import { LocalHttpQuireClient } from '@/client/httpClient';
import type { ProblemEntry } from '@/client/diagnosticReport';
import { humanizeError, MEMORY_PROFILE_LIMITS, parseOversizeError } from '@/client/humanizeError';
import type {
  BookDiagnostics,
  BookshelfEntry,
  ChapterOverride,
  ChapterPreview,
  ChapterView,
  EditBlockResult,
  ImageDiagnostic,
  ImageSpecPatch,
  ImposedOutput,
  ImpositionPatch,
  LocalAssetListing,
  MemoryProfile,
  NodeKind,
  NudgeReport,
  PhysicalSplitSpec,
  QuireClient,
  ReplaceReport,
  ReplaceTextOptions,
  RuntimeInfo,
  SmartTypographyOptions,
  StructureReport,
  TypographyCleanReport,
  TypographyPatch,
  VolumeEstimate,
  VolumeSettingsView,
} from '@/client/types';
import {
  encodeOutputSide,
  nextSpreadStart,
  prevSpreadStart,
  sheetIndexForPage,
  sheetLocationForPage,
} from '@/features/canvas/spreadMath';
import { collectLeafIds, findNodeSummary, firstLeafIdOf, isBareBookNumber } from '@/state/structureTree';
import { useI18n } from '@/i18n';
import { useTheme } from '@/theme/ThemeProvider';
import type { ToastNotice } from '@/ui';

/** Bundled public-domain 1910 tutorial book (George Haven Putnam / Robert Gaston Herbert). */
export const TUTORIAL_BOOK_URL = '/samples/little-gingerbread-man.epub';
export const TUTORIAL_BOOK_COVER_URL = '/samples/little-gingerbread-man-cover.jpg';
/** Must match the STEP table in features/panels/GuidedTour.tsx. */
export const TUTORIAL_STEP_COUNT = 11;
/** Problems kept in the in-memory Diagnostics log. */
const MAX_PROBLEMS = 50;
/** localStorage key remembering whether the ribbon panel is collapsed to its tab row. */
const RIBBON_COLLAPSED_KEY = 'quire.ribbonCollapsed';
/** localStorage key remembering the user's Memory & Performance mode. */
const MEMORY_PROFILE_KEY = 'quire.memoryProfile';
/** localStorage key remembering an opt-in single-volume page limit override (`null` = default, `0` = unlimited). */
const COMPILE_LIMIT_KEY = 'quire.maxCompilePagesOverride';
/** localStorage key remembering whether non-printing fold/trim/margin guides are shown on canvas. */
const SHOW_PRINT_GUIDES_KEY = 'quire.showPrintGuides';

const PROBLEM_LOG_KEY = 'quire.problemLog';

function readShowPrintGuides(): boolean {
  try {
    const raw = window.localStorage.getItem(SHOW_PRINT_GUIDES_KEY);
    if (raw === '0' || raw === 'false') return false;
  } catch {
    // Ignore storage unavailability.
  }
  return true;
}

function writeShowPrintGuides(show: boolean) {
  try {
    window.localStorage.setItem(SHOW_PRINT_GUIDES_KEY, show ? '1' : '0');
  } catch {
    // Ignore storage unavailability.
  }
}

function readCompileLimitOverride(): number | null {
  try {
    const raw = window.localStorage.getItem(COMPILE_LIMIT_KEY);
    if (raw === null || raw === '' || raw === 'default') return null;
    const parsed = Number(raw);
    if (Number.isInteger(parsed) && parsed >= 0) return parsed;
  } catch {
    // Ignore storage unavailability.
  }
  return null;
}

function writeCompileLimitOverride(limit: number | null) {
  try {
    if (limit === null) {
      window.localStorage.removeItem(COMPILE_LIMIT_KEY);
    } else {
      window.localStorage.setItem(COMPILE_LIMIT_KEY, String(limit));
    }
  } catch {
    // Ignore storage unavailability.
  }
}

function readMemoryProfile(): MemoryProfile {
  try {
    const raw = window.localStorage.getItem(MEMORY_PROFILE_KEY);
    if (raw === 'low_memory' || raw === 'balanced' || raw === 'fast') return raw;
  } catch {
    // Ignore storage unavailability.
  }
  return 'balanced';
}

function writeMemoryProfile(profile: MemoryProfile) {
  try {
    window.localStorage.setItem(MEMORY_PROFILE_KEY, profile);
  } catch {
    // Ignore storage unavailability.
  }
}

function readStoredProblems(): ProblemEntry[] {
  try {
    const raw = window.sessionStorage.getItem(PROBLEM_LOG_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.slice(0, MAX_PROBLEMS) as ProblemEntry[];
  } catch {
    return [];
  }
}

function writeStoredProblems(entries: ProblemEntry[]) {
  try {
    window.sessionStorage.setItem(PROBLEM_LOG_KEY, JSON.stringify(entries.slice(0, MAX_PROBLEMS)));
  } catch {
    // Ignore storage unavailability.
  }
}

function readRibbonCollapsed(): boolean {
  try {
    return window.localStorage.getItem(RIBBON_COLLAPSED_KEY) === '1';
  } catch {
    return false;
  }
}

function writeRibbonCollapsed(collapsed: boolean) {
  try {
    window.localStorage.setItem(RIBBON_COLLAPSED_KEY, collapsed ? '1' : '0');
  } catch {
    // Storage unavailable (private mode, blocked site data): keep the in-memory state only.
  }
}

export type RibbonTabId = 'file' | 'structure' | 'edit' | 'typeset' | 'impose';
export type CanvasViewMode = 'spread' | 'edit' | 'imposed';
export type InspectorTabId = 'trailing' | 'widows' | 'images' | 'overrides' | 'warnings';
export type LeftPaneTab = 'literary' | 'physical';
export type RightToolPanel = 'smart' | 'find' | null;
export type AppRoute = 'studio' | 'download';

export interface SpotlightTarget {
  selector: string;
  label?: string;
}

export interface ExportPreflightState {
  kind: 'reading' | 'imposed';
}

export type PageDesignTarget =
  | { kind: 'title_page' }
  | { kind: 'divider_page'; nodeId: number; title: string }
  | { kind: 'end_page' };

export type CompileState = 'idle' | 'compiling' | 'imposing' | 'ready' | 'error';

export interface StudioState {
  ready: boolean;
  initError: string | null;
  authRequired: { invalid: boolean } | null;
  serverStopped: boolean;
  runtime: RuntimeInfo | null;
  client: QuireClient | null;

  route: AppRoute;
  ribbonTab: RibbonTabId;
  /** Ribbon shows only its tab row (more room for the canvas); remembered per browser. */
  ribbonCollapsed: boolean;
  canvasView: CanvasViewMode;
  leftPaneTab: LeftPaneTab;
  leftPaneOpen: boolean;
  inspectorOpen: boolean;
  inspectorTab: InspectorTabId;
  settingsOpen: boolean;
  bookshelfOpen: boolean;
  assetsOpen: boolean;
  imagesModalOpen: boolean;
  bookOptionsOpen: boolean;
  imposeOptionsOpen: boolean;
  signaturesDialogOpen: boolean;
  pageDesignTarget: PageDesignTarget | null;
  rightToolPanel: RightToolPanel;
  commandPaletteOpen: boolean;
  spotlight: SpotlightTarget | null;
  exportPreflight: ExportPreflightState | null;
  selectedImageAssetId: string | null;
  smartTypographyCount: number;
  sawBookOptions: boolean;
  renamedNodeCount: number;
  /** Incremented every time an archive is exported for the active book; reset on load or close. */
  exportedArchiveCount: number;
  /** Whether non-printing fold/trim/margin guides are shown in canvas views (persisted). */
  showPrintGuides: boolean;
  /** Monotonic generation counter bumped on every project load, close, or worker reset. */
  projectGen: number;

  structure: StructureReport | null;
  isPdfProject: boolean;
  treeLimit: number;
  activeVolumeId: number;
  volumeSettings: VolumeSettingsView | null;
  selectedNodeId: number | null;
  activeChapter: ChapterView | null;
  images: ImageDiagnostic[];
  localAssets: LocalAssetListing | null;
  bookshelf: BookshelfEntry[];

  compileState: CompileState;
  lastError: string | null;
  lastToast: string | null;
  dryRunSummary: string | null;
  diagnostics: BookDiagnostics | null;
  compiledPdfBytes: Uint8Array | null;
  imposedOutput: ImposedOutput | null;
  chapterPreview: ChapterPreview | null;
  activeSpreadPage: number;
  activeSheetIndex: number;

  recoveredDraft: StoredDraftMeta | null;
  toasts: ToastNotice[];

  /** Plain-language label of the slow operation in flight (drives progress bar + canvas card). */
  busyLabel: string | null;
  /** Non-null while the Auto-Split dialog is open; carries an optional suggested page target. */
  autoSplitRequest: { targetPages?: number } | null;
  explicitSplitsOpen: boolean;
  /** First page of the spread shown in the Quick Chapter Preview. */
  previewSpreadPage: number;
  /** Index of the active Guided Tour step, or null when the tour is not running. */
  tourStep: number | null;
  /** Incremented every time a fresh tutorial starts so tour refs/checklists always reset. */
  tourRunId: number;
  /** Block scrolled into focus from Smart Typography / Find & Replace diff cards. */
  focusedBlock: { nodeId: number; blockIndex: number; token: number } | null;
  tutorialConfirmOpen: boolean;
  /** Non-null when opening another book or closing the current book would discard unsaved edits. */
  pendingReplace: { kind: 'replace' | 'close'; title: string; incomingName?: string } | null;
  /** Failed operations this session, newest first (in memory only; shown in Settings → Diagnostics). */
  problemLog: ProblemEntry[];
  /** Settings section to reveal when the dialog opens (e.g. from an error toast's "Details"). */
  settingsFocus: 'diagnostics' | null;
  /** `volumeId:words` of an oversize warning the user dismissed (reappears if the volume changes). */
  dismissedOversize: string | null;
  /** User-configurable memory vs speed profile synced to the engine & PDF canvas. */
  memoryProfile: MemoryProfile;
  /** Opt-in single-volume page limit override (`null` = profile default, `0` = unlimited, `> 0` = custom page cap). */
  maxCompilePagesOverride: number | null;
  /** Most recently created literary container (with monotonic token so LeftPane expands it once). */
  lastGroupedNode: { id: number; token: number } | null;
  /** True when the open project has uncommitted text drafts or edits since load or last save. */
  hasUnsavedChanges: boolean;
  /** Uncommitted block-editor drafts keyed by `${nodeId}:${blockIndex}` so view switches never lose work. */
  textDrafts: Record<string, string>;
}

export interface StudioActions {
  setMemoryProfile: (profile: MemoryProfile) => void;
  setMaxCompilePagesOverride: (maxPages: number | null) => Promise<void>;
  setShowPrintGuides: (show: boolean) => void;
  setTextDraft: (key: string, value: string | null) => void;
  /** Close Book: asks first (pendingReplace.kind 'close') when edits or drafts would be lost. */
  requestCloseProject: () => void;
  /** Closes the open book immediately, resetting every book-scoped view, dialog and timer. */
  closeProject: () => Promise<void>;
  setRoute: (route: AppRoute) => void;
  /** Brings a ribbon tab forward and always expands a collapsed ribbon. */
  setRibbonTab: (tab: RibbonTabId) => void;
  setRibbonCollapsed: (collapsed: boolean) => void;
  setCanvasView: (view: CanvasViewMode) => void;
  /**
   * Canvas view switcher (TopBar): Spread → spread view (and Impose tab falls back to Typeset);
   * Text → Edit tab + edit view; Sheets → Impose tab + imposed view. Never auto-imposes.
   */
  switchCanvasView: (view: CanvasViewMode) => void;
  setLeftPaneTab: (tab: LeftPaneTab) => void;
  setLeftPaneOpen: (open: boolean) => void;
  setInspectorOpen: (open: boolean) => void;
  setInspectorTab: (tab: InspectorTabId) => void;
  setSettingsOpen: (open: boolean) => void;
  setBookshelfOpen: (open: boolean) => void;
  setAssetsOpen: (open: boolean) => void;
  /** Opening the Illustrations gallery re-reads the image list first. */
  setImagesModalOpen: (open: boolean, focusAssetId?: string | null) => void;
  setBookOptionsOpen: (open: boolean) => void;
  setImposeOptionsOpen: (open: boolean) => void;
  setSignaturesDialogOpen: (open: boolean) => void;
  setPageDesignTarget: (target: PageDesignTarget | null) => void;
  setRightToolPanel: (panel: RightToolPanel) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  pulseSpotlight: (selector: string, label?: string) => void;
  clearSpotlight: () => void;
  requestExportPdf: (kind: 'reading' | 'imposed') => void;
  confirmExportPreflight: () => Promise<void>;
  cancelExportPreflight: () => void;
  setSelectedImageAssetId: (assetId: string | null) => void;
  setActiveSpreadPage: (page: number) => void;
  setActiveSheetIndex: (idx: number) => void;
  setPreviewSpreadPage: (page: number) => void;
  /** Leaf one spread forward/back in whichever spread view is active. */
  turnSpread: (direction: 'next' | 'prev') => void;
  openAutoSplit: (targetPages?: number) => void;
  closeAutoSplit: () => void;
  setExplicitSplitsOpen: (open: boolean) => void;
  requestTutorial: () => void;
  setTutorialConfirmOpen: (open: boolean) => void;
  startTutorial: () => Promise<void>;
  confirmPendingReplace: () => Promise<void>;
  cancelPendingReplace: () => void;
  setTourStep: (step: number | null) => void;
  setDismissedOversize: (key: string | null) => void;
  pushToast: (tone: ToastNotice['tone'], message: string, action?: ToastNotice['action']) => void;
  openDiagnostics: () => void;
  setSettingsFocus: (focus: 'diagnostics' | null) => void;
  clearProblemLog: () => void;
  dismissToast: (id: number) => void;

  /** Resolves `true` when the EPUB was imported. */
  importEpub: (file: File) => Promise<boolean>;
  /** Resolves `true` when the pre-typeset PDF was imported. */
  importPdf: (file: File) => Promise<boolean>;
  /** Sniffs magic bytes/extension for dropped `.epub`, `.pdf`, `.quire`, or extensionless files. */
  importDroppedFile: (file: File) => Promise<void>;
  loadArchive: (file: File) => Promise<void>;
  exportArchive: () => Promise<void>;
  restoreDraft: () => Promise<void>;
  discardDraft: () => Promise<void>;

  loadMoreTreeNodes: () => Promise<void>;
  /**
   * When `structure.tree_truncated`, re-reads the whole literary tree so every chapter's metadata
   * is in `structure.tree`. Resolves the complete report (or the current one when already whole).
   */
  loadAllTreeNodes: () => Promise<StructureReport | null>;
  selectVolume: (volumeId: number) => Promise<void>;
  /**
   * Selects a chapter. In Spread view it doubles as a table of contents: a compiled volume jumps
   * to the chapter's first page, otherwise the chapter is previewed.
   */
  selectNode: (nodeId: number, switchToEdit?: boolean) => Promise<void>;
  jumpToBlock: (nodeId: number, blockIndex: number) => Promise<void>;
  excludeBoilerplate: () => Promise<void>;
  toggleNodeExcluded: (nodeId: number) => Promise<void>;
  toggleKeepWithNext: (nodeId: number, blockIndex: number) => Promise<void>;
  loadPreviewWindow: (
    pageOffset: number,
    opts?: { maxPages?: number; targetSpreadPage?: number },
  ) => Promise<void>;
  loadMoreBlocks: () => Promise<void>;
  jumpToPageChapter: (pageNumber: number) => Promise<void>;

  updateTypography: (patch: TypographyPatch, autoPreview?: boolean) => Promise<void>;
  updateImposition: (patch: ImpositionPatch) => Promise<void>;
  compileActiveVolume: () => Promise<BookDiagnostics | null>;
  imposeActiveVolume: (download?: boolean) => Promise<ImposedOutput | null>;
  downloadSignaturePdf: (signatureIndex: number) => Promise<void>;
  downloadAllSignaturesZip: () => Promise<void>;
  downloadTestPrint: (opts: { page: number; imposedSheet: boolean; nodeId?: number }) => Promise<void>;
  downloadReadingPdf: () => Promise<void>;
  downloadCalibrationSheet: () => Promise<void>;

  editBlock: (nodeId: number, blockIndex: number, text: string) => Promise<EditBlockResult | null>;
  deleteBlock: (nodeId: number, blockIndex: number) => Promise<void>;
  deleteBlocks: (nodeId: number, indices: number[]) => Promise<void>;
  replaceText: (opts: ReplaceTextOptions) => Promise<ReplaceReport | null>;
  applySmartTypography: (opts: SmartTypographyOptions) => Promise<TypographyCleanReport | null>;

  undo: () => Promise<void>;
  redo: () => Promise<void>;

  autoSplitVolumes: (opts: {
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }) => Promise<void>;
  setPhysicalSplits: (specs: PhysicalSplitSpec[]) => Promise<void>;
  /**
   * Splits only the physical book that contains `nodeId` in two, starting the second at that
   * chapter (a container resolves to its first leaf). Other books, chapters beyond the tree
   * window and manual exclusions are kept. Resolves `false` when no split applies.
   */
  splitVolumeAtNode: (nodeId: number) => Promise<boolean>;
  organizeGroup: (
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ) => Promise<void>;
  ungroupLiterary: (containerId: number) => Promise<void>;
  updateNode: (nodeId: number, title?: string, kind?: NodeKind) => Promise<void>;

  configureImage: (assetId: string, patch: ImageSpecPatch) => Promise<void>;
  nudgeTrailingPages: (opts: {
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
  }) => Promise<NudgeReport | null>;

  refreshAssets: () => Promise<void>;
  registerUserFont: (file: File, overwrite?: boolean) => Promise<void>;
  registerCraftAsset: (
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    file: File,
    overwrite?: boolean,
  ) => Promise<void>;
  registerCraftAssetsBatch: (
    category: 'initials' | 'ornaments' | 'pages',
    items: Array<{ assetId: string; file: File }>,
    overwrite?: boolean,
  ) => Promise<string[]>;
  removeLocalAsset: (
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
  ) => Promise<void>;
  saveCustomThemeCss: (cssText: string) => Promise<boolean>;
  deleteCustomThemeCss: () => Promise<boolean>;

  refreshBookshelf: () => Promise<void>;
  saveToBookshelf: (projectId?: string, label?: string) => Promise<void>;
  openFromBookshelf: (projectId: string, checkpoint?: string) => Promise<void>;
  deleteFromBookshelf: (projectId: string) => Promise<void>;

  getTraces: (clear?: boolean) => Promise<unknown>;
  shutdownLocalServer: () => Promise<void>;
  submitAuthToken: (token: string) => Promise<void>;
  retryConnect: () => void;
}

const StudioContext = createContext<(StudioState & StudioActions) | null>(null);

function triggerDownload(bytes: Uint8Array, filename: string, mime: string) {
  const copy = new Uint8Array(bytes);
  const blob = new Blob([copy], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 5000);
}

function slugFile(title: string, suffix: string): string {
  const slug = title
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
  return `${slug || 'quire'}-${suffix}`;
}

function sheetSizeSlug(imp?: { sheet_width_mm: number; sheet_height_mm: number }): string {
  if (!imp) return 'a4';
  const w = imp.sheet_width_mm;
  const h = imp.sheet_height_mm;
  const near = (a: number, b: number) => Math.abs(a - b) < 0.6;
  if (near(w, 297) && near(h, 210)) return 'a4';
  if (near(w, 210) && near(h, 297)) return 'a4-portrait';
  if (near(w, 279.4) && near(h, 215.9)) return 'letter';
  if (near(w, 215.9) && near(h, 279.4)) return 'letter-portrait';
  if (near(w, 355.6) && near(h, 215.9)) return 'legal';
  if (near(w, 215.9) && near(h, 355.6)) return 'legal-portrait';
  if (near(w, 420) && near(h, 297)) return 'a3';
  if (near(w, 297) && near(h, 420)) return 'a3-portrait';
  if (near(w, 431.8) && near(h, 279.4)) return 'tabloid';
  if (near(w, 279.4) && near(h, 431.8)) return 'tabloid-portrait';
  return `${Math.round(w)}x${Math.round(h)}mm`;
}

/** Reads a chapter's first `count` blocks in reads of at most 200, the engine's cap per read. */
async function readChapterBlocks(
  client: QuireClient,
  nodeId: number,
  count: number,
): Promise<ChapterView> {
  let merged = await client.readChapter(nodeId, 0, Math.min(200, count));
  while (merged.blocks.length < count && merged.blocks.length < merged.total_blocks) {
    const chunk = await client.readChapter(
      nodeId,
      merged.blocks.length,
      Math.min(200, count - merged.blocks.length),
    );
    if (chunk.blocks.length === 0) break;
    merged = { ...chunk, blocks: [...merged.blocks, ...chunk.blocks] };
  }
  return merged;
}

function findFirstLeafNodeId(nodes: StructureReport['tree']): number | null {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) return n.id;
    const child = findFirstLeafNodeId(n.children);
    if (child !== null) return child;
  }
  return null;
}

function isDownloadPathname(pathname: string): boolean {
  return pathname === '/download' || pathname.startsWith('/download/');
}

function imposedFilenameSuffix(
  volumeId: number,
  imp?: {
    sheet_width_mm: number;
    sheet_height_mm: number;
    format?: string;
    duplex_mode?: string;
  },
): string {
  const parts = [`vol${volumeId}`, 'imposed'];
  if (imp?.format && imp.format !== 'folio') {
    parts.push(imp.format);
  }
  if (imp?.duplex_mode && imp.duplex_mode !== 'duplex') {
    const modeSlug =
      imp.duplex_mode === 'manual_duplex'
        ? 'manual'
        : imp.duplex_mode === 'fronts_only'
          ? 'fronts'
          : imp.duplex_mode === 'backs_only'
            ? 'backs'
            : imp.duplex_mode;
    parts.push(modeSlug);
  }
  parts.push(sheetSizeSlug(imp));
  return `${parts.join('-')}.pdf`;
}

/** A physical-book spec that keeps a volume's own title, subtitle and author line. */
function volumeSpec(
  v: VolumeEstimate,
  nodeIds: number[],
  subtitleOverride?: string,
): PhysicalSplitSpec {
  return {
    title: v.title,
    subtitle: subtitleOverride ?? v.subtitle ?? undefined,
    author_line: v.author_line ?? undefined,
    node_ids: nodeIds,
  };
}

function mergeTypographyPatch(base: TypographyPatch, incoming: TypographyPatch): TypographyPatch {
  const merged: TypographyPatch = { ...base, ...incoming };
  if (base.toc || incoming.toc) {
    merged.toc = { ...(base.toc ?? {}), ...(incoming.toc ?? {}) };
  }
  // The engine clears before applying overrides: a later clear wipes earlier queued overrides,
  // while overrides queued after a clear still apply on top of it.
  if (base.clear_chapter_overrides) merged.clear_chapter_overrides = true;
  if (incoming.clear_chapter_overrides) {
    merged.clear_chapter_overrides = true;
    if (incoming.chapter_overrides) {
      merged.chapter_overrides = { ...incoming.chapter_overrides };
    } else {
      delete merged.chapter_overrides;
    }
  } else if (base.chapter_overrides || incoming.chapter_overrides) {
    const nextOverrides: Record<string, Partial<ChapterOverride> | null> = {
      ...(base.chapter_overrides ?? {}),
    };
    for (const [nodeKey, incVal] of Object.entries(incoming.chapter_overrides ?? {})) {
      if (incVal === null) {
        nextOverrides[nodeKey] = null;
      } else {
        const prevVal = nextOverrides[nodeKey];
        // After a queued removal (null), the override restarts from defaults, as it would
        // have had the two patches reached the engine one by one.
        nextOverrides[nodeKey] =
          prevVal === null
            ? { leading_delta_pt: 0, tracking_em: 0, drop_cap_asset: null, ...incVal }
            : prevVal
              ? { ...prevVal, ...incVal }
              : { ...incVal };
      }
    }
    merged.chapter_overrides = nextOverrides;
  }
  if (base.keep_with_next_blocks || incoming.keep_with_next_blocks) {
    merged.keep_with_next_blocks = {
      ...(base.keep_with_next_blocks ?? {}),
      ...(incoming.keep_with_next_blocks ?? {}),
    };
  }
  if (base.divider_page_assets || incoming.divider_page_assets) {
    merged.divider_page_assets = {
      ...(base.divider_page_assets ?? {}),
      ...(incoming.divider_page_assets ?? {}),
    };
  }
  return merged;
}

function applyOptimisticTypography(
  cur: VolumeSettingsView,
  patch: TypographyPatch,
): VolumeSettingsView {
  const nextLayout = { ...cur.layout };
  const nextToc = { ...cur.toc };
  const nextImp = { ...cur.imposition };
  let nextTitle = cur.title;
  let nextSubtitle = cur.subtitle;
  let nextAuthor = cur.author_line;

  if (patch.title !== undefined && patch.title.trim()) nextTitle = patch.title.trim();
  if (patch.subtitle !== undefined) nextSubtitle = patch.subtitle?.trim() || null;
  if (patch.author_line !== undefined) nextAuthor = patch.author_line?.trim() || null;

  if (patch.trim_width_mm !== undefined) nextLayout.trim_width_mm = patch.trim_width_mm;
  if (patch.trim_height_mm !== undefined) nextLayout.trim_height_mm = patch.trim_height_mm;
  if (patch.margin_inner_mm !== undefined) nextLayout.margin_inner_mm = patch.margin_inner_mm;
  if (patch.margin_outer_mm !== undefined) nextLayout.margin_outer_mm = patch.margin_outer_mm;
  if (patch.margin_top_mm !== undefined) nextLayout.margin_top_mm = patch.margin_top_mm;
  if (patch.margin_bottom_mm !== undefined) nextLayout.margin_bottom_mm = patch.margin_bottom_mm;
  if (patch.font_family !== undefined) nextLayout.font_family = patch.font_family;
  if (patch.font_size_pt !== undefined) nextLayout.font_size_pt = patch.font_size_pt;
  if (patch.leading_pt !== undefined) nextLayout.leading_pt = patch.leading_pt;
  if (patch.indent_em !== undefined) nextLayout.indent_em = patch.indent_em;
  if (patch.text_direction !== undefined) nextLayout.text_direction = patch.text_direction;
  if (patch.page_direction !== undefined) {
    nextLayout.page_direction = patch.page_direction;
    nextImp.page_direction = patch.page_direction;
  }
  if (patch.chapter_start !== undefined) nextLayout.chapter_start = patch.chapter_start;
  if (patch.chapter_break_space_mm !== undefined) {
    nextLayout.chapter_break_space_mm = patch.chapter_break_space_mm;
  }
  if (patch.chapter_top_space_mm !== undefined) {
    nextLayout.chapter_top_space_mm = patch.chapter_top_space_mm;
  }
  if (patch.chapter_heading_style !== undefined) {
    nextLayout.chapter_heading_style = patch.chapter_heading_style;
  }
  if (patch.include_title_page !== undefined) {
    nextLayout.include_title_page = patch.include_title_page;
  }
  if (patch.justify !== undefined) nextLayout.justify = patch.justify;
  if (patch.hyphenate !== undefined) nextLayout.hyphenate = patch.hyphenate;
  if (patch.widow_orphan_control !== undefined) {
    nextLayout.widow_orphan_control = patch.widow_orphan_control;
  }
  if (patch.running_headers !== undefined) nextLayout.running_headers = patch.running_headers;
  if (patch.folio_position !== undefined) nextLayout.folio_position = patch.folio_position;
  if (patch.include_toc !== undefined) nextToc.enabled = patch.include_toc;
  if (patch.toc) {
    if (patch.toc.enabled !== undefined) nextToc.enabled = patch.toc.enabled;
    if (patch.toc.title !== undefined) nextToc.title = patch.toc.title;
    if (patch.toc.style !== undefined) nextToc.style = patch.toc.style;
    if (patch.toc.depth !== undefined) nextToc.depth = patch.toc.depth;
  }
  if (patch.scene_break_glyph !== undefined) nextLayout.scene_break_glyph = patch.scene_break_glyph;
  if (patch.scene_break_asset !== undefined) nextLayout.scene_break_asset = patch.scene_break_asset;
  if (patch.scene_break_height_mm !== undefined) {
    nextLayout.scene_break_height_mm = patch.scene_break_height_mm;
  }
  if (patch.title_page_asset !== undefined) nextLayout.title_page_asset = patch.title_page_asset;
  if (patch.divider_page_assets) {
    const nextDivs = { ...(nextLayout.divider_page_assets ?? {}) };
    for (const [k, v] of Object.entries(patch.divider_page_assets)) {
      if (v === null) delete nextDivs[k];
      else nextDivs[k] = v;
    }
    nextLayout.divider_page_assets = nextDivs;
  }
  if (patch.include_end_page !== undefined) nextLayout.include_end_page = patch.include_end_page;
  if (patch.end_page_title !== undefined) nextLayout.end_page_title = patch.end_page_title;
  if (patch.end_page_subtitle !== undefined) nextLayout.end_page_subtitle = patch.end_page_subtitle;
  if (patch.end_page_asset !== undefined) nextLayout.end_page_asset = patch.end_page_asset;
  if (patch.drop_cap !== undefined) nextLayout.drop_cap = patch.drop_cap;
  if (patch.clear_chapter_overrides) {
    nextLayout.chapter_overrides = {};
  }
  if (patch.chapter_overrides) {
    const nextOverrides: Record<string, ChapterOverride> = { ...nextLayout.chapter_overrides };
    for (const [k, v] of Object.entries(patch.chapter_overrides)) {
      if (v === null) {
        delete nextOverrides[k];
      } else {
        const curOv = nextOverrides[k] ?? { leading_delta_pt: 0, tracking_em: 0 };
        nextOverrides[k] = { ...curOv, ...v };
      }
    }
    nextLayout.chapter_overrides = nextOverrides;
  }
  if (patch.keep_with_next_blocks) {
    const nextKwn = { ...(nextLayout.keep_with_next_blocks ?? {}) };
    for (const [k, v] of Object.entries(patch.keep_with_next_blocks)) {
      if (!v || v.length === 0) delete nextKwn[k];
      else nextKwn[k] = v;
    }
    nextLayout.keep_with_next_blocks = nextKwn;
  }

  return {
    ...cur,
    title: nextTitle,
    subtitle: nextSubtitle,
    author_line: nextAuthor,
    toc: nextToc,
    layout: nextLayout,
    imposition: nextImp,
  };
}

function mergeImpositionPatch(base: ImpositionPatch, incoming: ImpositionPatch): ImpositionPatch {
  const merged: ImpositionPatch = { ...base, ...incoming };
  if (base.sewing_marks || incoming.sewing_marks) {
    merged.sewing_marks = { ...(base.sewing_marks ?? {}), ...(incoming.sewing_marks ?? {}) };
  }
  return merged;
}

function applyOptimisticImposition(
  cur: VolumeSettingsView,
  patch: ImpositionPatch,
): VolumeSettingsView {
  const nextImp = { ...cur.imposition };
  const nextLayout = { ...cur.layout };
  let nextCaliper = cur.paper_caliper_mm;

  if (patch.sheet_width_mm !== undefined) nextImp.sheet_width_mm = patch.sheet_width_mm;
  if (patch.sheet_height_mm !== undefined) nextImp.sheet_height_mm = patch.sheet_height_mm;
  if (patch.format !== undefined) nextImp.format = patch.format;
  if (patch.sheets_per_signature !== undefined) {
    nextImp.sheets_per_signature = patch.sheets_per_signature;
  }
  if (patch.balance_signatures !== undefined) nextImp.balance_signatures = patch.balance_signatures;
  if (patch.uniform_signatures !== undefined) nextImp.uniform_signatures = patch.uniform_signatures;
  if (patch.custom_signatures !== undefined) nextImp.custom_signatures = patch.custom_signatures;
  if (patch.flip_edge !== undefined) nextImp.flip_edge = patch.flip_edge;
  if (patch.duplex_mode !== undefined) nextImp.duplex_mode = patch.duplex_mode;
  if (patch.reverse_manual_backs !== undefined) {
    nextImp.reverse_manual_backs = patch.reverse_manual_backs;
  }
  if (patch.creep_mm !== undefined) nextImp.creep_mm = patch.creep_mm;
  if (patch.back_offset_x_mm !== undefined) nextImp.back_offset_x_mm = patch.back_offset_x_mm;
  if (patch.back_offset_y_mm !== undefined) nextImp.back_offset_y_mm = patch.back_offset_y_mm;
  if (patch.sheet_margin_mm !== undefined) nextImp.sheet_margin_mm = patch.sheet_margin_mm;
  if (patch.scaling_mode !== undefined) nextImp.scaling_mode = patch.scaling_mode;
  if (patch.page_positioning !== undefined) nextImp.page_positioning = patch.page_positioning;
  if (patch.source_rotation !== undefined) nextImp.source_rotation = patch.source_rotation;
  if (patch.fold_marks !== undefined) nextImp.fold_marks = patch.fold_marks;
  if (patch.trim_marks !== undefined) nextImp.trim_marks = patch.trim_marks;
  if (patch.collation_marks !== undefined) nextImp.collation_marks = patch.collation_marks;
  if (patch.spine_bounds_marks !== undefined) nextImp.spine_bounds_marks = patch.spine_bounds_marks;
  if (patch.mark_tone !== undefined) nextImp.mark_tone = patch.mark_tone;
  if (patch.mark_line_style !== undefined) nextImp.mark_line_style = patch.mark_line_style;
  if (patch.sewing_marks) {
    nextImp.sewing_marks = {
      mode: nextImp.sewing_marks?.mode ?? 'none',
      stations: nextImp.sewing_marks?.stations ?? 5,
      margin_mm: nextImp.sewing_marks?.margin_mm ?? 15,
      tape_width_mm: nextImp.sewing_marks?.tape_width_mm ?? 0,
      style: nextImp.sewing_marks?.style ?? 'crosshair',
      ...patch.sewing_marks,
    };
  }
  if (patch.page_direction !== undefined) {
    nextImp.page_direction = patch.page_direction;
    nextLayout.page_direction = patch.page_direction;
  }
  if (patch.blank_placement !== undefined) nextImp.blank_placement = patch.blank_placement;
  if (patch.front_flyleaves !== undefined) nextImp.front_flyleaves = patch.front_flyleaves;
  if (patch.back_flyleaves !== undefined) nextImp.back_flyleaves = patch.back_flyleaves;
  if (patch.page_range !== undefined) nextImp.page_range = patch.page_range;
  if (patch.paper_caliper_mm !== undefined) nextCaliper = patch.paper_caliper_mm;

  return {
    ...cur,
    layout: nextLayout,
    imposition: nextImp,
    paper_caliper_mm: nextCaliper,
  };
}

/** Mirrors the engine's MAX_UNDO_DEPTH so locally tracked undo depth never overshoots it. */
const ENGINE_MAX_UNDO_DEPTH = 30;

interface PendingTypography {
  patch: TypographyPatch;
  autoPreview: boolean;
  /** Settings shown before this queue entry's first optimistic apply (rollback fallback). */
  snapshot: VolumeSettingsView | null;
}

interface PendingImposition {
  patch: ImpositionPatch;
  snapshot: VolumeSettingsView | null;
}

/** Typography keys whose change can move page estimates or the tree, so the report is re-read. */
const STRUCTURE_AFFECTING_TYPO_KEYS = new Set<keyof TypographyPatch>([
  'trim_width_mm',
  'trim_height_mm',
  'margin_inner_mm',
  'margin_outer_mm',
  'margin_top_mm',
  'margin_bottom_mm',
  'font_family',
  'font_size_pt',
  'leading_pt',
  'indent_em',
  'text_direction',
  'page_direction',
  'chapter_start',
  'chapter_break_space_mm',
  'chapter_top_space_mm',
  'include_title_page',
  'include_end_page',
  'include_toc',
  'toc',
  'title',
  'subtitle',
  'author_line',
  'clear_chapter_overrides',
  'chapter_overrides',
  'keep_with_next_blocks',
]);

function typographyNeedsStructureInspect(patch: TypographyPatch): boolean {
  return (Object.keys(patch) as Array<keyof TypographyPatch>).some(
    (k) => patch[k] !== undefined && STRUCTURE_AFFECTING_TYPO_KEYS.has(k),
  );
}

/**
 * True when the engine-side typography state differs, i.e. set_typography pushed an undo step.
 * Both sides come from the engine's own serialization, so a JSON comparison is exact.
 */
function typographyStateDiffers(a: VolumeSettingsView, b: VolumeSettingsView): boolean {
  const pick = (v: VolumeSettingsView) =>
    JSON.stringify([
      v.title,
      v.subtitle ?? null,
      v.author_line ?? null,
      v.layout,
      v.toc,
      v.imposition.page_direction,
    ]);
  return pick(a) !== pick(b);
}

function impositionStateDiffers(a: VolumeSettingsView, b: VolumeSettingsView): boolean {
  const pick = (v: VolumeSettingsView) =>
    JSON.stringify([v.imposition, v.layout.page_direction, v.paper_caliper_mm]);
  return pick(a) !== pick(b);
}

/** Caliper only changes the spine estimate, never the imposed PDF. */
function isCaliperOnlyPatch(patch: ImpositionPatch): boolean {
  const keys = (Object.keys(patch) as Array<keyof ImpositionPatch>).filter(
    (k) => patch[k] !== undefined,
  );
  return keys.length > 0 && keys.every((k) => k === 'paper_caliper_mm');
}

export function StudioProvider({ children }: { children: React.ReactNode }) {
  const { attachNativeThemeCss, reloadNativeThemeCss } = useTheme();
  const { t, tp } = useI18n();
  const clientRef = useRef<QuireClient | null>(null);
  const toastSeq = useRef(1);
  const draftTimerRef = useRef<number | null>(null);
  const imposeTimerRef = useRef<number | null>(null);
  const imposeSeqRef = useRef(0);
  const previewReqSeqRef = useRef(0);
  const previewDebounceTimerRef = useRef<number | null>(null);
  const previewInFlightRef = useRef(false);
  const previewFollowUpRef = useRef<{ volId: number; nodeId: number | null } | null>(null);
  /** Queued (not yet sent) typography patches, keyed by the volume they were made against. */
  const typoPendingByVolRef = useRef<Map<number, PendingTypography>>(new Map());
  const typoInFlightRef = useRef(false);
  const typoWaitersRef = useRef<Array<() => void>>([]);
  /** Queued (not yet sent) imposition patches, keyed by the volume they were made against. */
  const impPendingByVolRef = useRef<Map<number, PendingImposition>>(new Map());
  const impInFlightRef = useRef(false);
  const impWaitersRef = useRef<Array<() => void>>([]);
  /** Tail of the undo/redo queue: each Ctrl+Z / Ctrl+Y runs after the previous one settles. */
  const historyChainRef = useRef<Promise<void>>(Promise.resolve());
  const selectVolumeSeqRef = useRef(0);
  const selectNodeSeqRef = useRef(0);
  const treeLimitRef = useRef(200);
  const importSeqRef = useRef(0);
  const importQueueRef = useRef<Promise<unknown>>(Promise.resolve());
  const pendingReplaceRef = useRef<(() => Promise<void>) | null>(null);
  const lastProblemRef = useRef<{ raw: string; at: number } | null>(null);
  const canvasViewRef = useRef<CanvasViewMode>('spread');
  const ribbonTabRef = useRef<RibbonTabId>('file');
  const imposedOutputRef = useRef<ImposedOutput | null>(null);
  const isPdfRef = useRef(false);
  const bookOptionsOpenRef = useRef(false);
  /** Latest setBookOptionsOpen, so setRibbonTab (declared earlier) can close the dialog it unmounts. */
  const setBookOptionsOpenLatestRef = useRef<(open: boolean) => void>(() => {});
  /** Node ids with a toggle_node_excluded in flight: a double click must not toggle twice. */
  const togglingExcludeRef = useRef(new Set<number>());
  const imposeOptionsOpenRef = useRef(false);
  const signaturesDialogOpenRef = useRef(false);
  const pageDesignTargetRef = useRef<PageDesignTarget | null>(null);
  const imagesModalOpenRef = useRef(false);
  const pendingPreviewRefreshRef = useRef(false);
  const pendingReimposeRef = useRef(false);
  const hasUnsavedChangesRef = useRef(false);
  const activeVolumeIdRef = useRef(1);
  const selectedNodeIdRef = useRef<number | null>(null);
  // Read by text-wide edits, so their callbacks stay stable while the Text view scrolls and jumps.
  const activeChapterRef = useRef<ChapterView | null>(null);
  const volumeSettingsRef = useRef<VolumeSettingsView | null>(null);

  const [ready, setReady] = useState(false);
  const [initError, setInitError] = useState<string | null>(null);
  const [authRequired, setAuthRequired] = useState<{ invalid: boolean } | null>(null);
  const [serverStopped, setServerStopped] = useState(false);
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [clientState, setClientState] = useState<QuireClient | null>(null);

  const [route, setRouteState] = useState<AppRoute>(() =>
    typeof window !== 'undefined' && isDownloadPathname(window.location.pathname)
      ? 'download'
      : 'studio',
  );
  const [ribbonTab, setRibbonTabState] = useState<RibbonTabId>('file');
  const [ribbonCollapsed, setRibbonCollapsedState] = useState(readRibbonCollapsed);
  const [canvasView, setCanvasViewState] = useState<CanvasViewMode>('spread');
  const [leftPaneTab, setLeftPaneTab] = useState<LeftPaneTab>('literary');
  const [leftPaneOpen, setLeftPaneOpen] = useState(() =>
    typeof window !== 'undefined' ? window.innerWidth > 720 : true,
  );
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorTab, setInspectorTab] = useState<InspectorTabId>('trailing');
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [bookshelfOpen, setBookshelfOpen] = useState(false);
  const [assetsOpen, setAssetsOpen] = useState(false);
  const [imagesModalOpen, setImagesModalOpenState] = useState(false);
  const [bookOptionsOpen, setBookOptionsOpenState] = useState(false);
  const [imposeOptionsOpen, setImposeOptionsOpenState] = useState(false);
  const [signaturesDialogOpen, setSignaturesDialogOpenState] = useState(false);
  const [pageDesignTarget, setPageDesignTargetState] = useState<PageDesignTarget | null>(null);
  const [rightToolPanel, setRightToolPanel] = useState<RightToolPanel>(null);
  const [commandPaletteOpen, setCommandPaletteOpen] = useState(false);
  const [spotlight, setSpotlight] = useState<SpotlightTarget | null>(null);
  const spotlightTimerRef = useRef<number | null>(null);
  const projectGenRef = useRef(0);
  const [projectGen, setProjectGen] = useState(0);
  const [exportPreflight, setExportPreflight] = useState<ExportPreflightState | null>(null);
  const [selectedImageAssetId, setSelectedImageAssetId] = useState<string | null>(null);
  const [smartTypographyCount, setSmartTypographyCount] = useState(0);
  const [sawBookOptions, setSawBookOptions] = useState(false);
  const [renamedNodeCount, setRenamedNodeCount] = useState(0);
  const [exportedArchiveCount, setExportedArchiveCount] = useState(0);
  const [showPrintGuides, setShowPrintGuidesState] = useState(readShowPrintGuides);
  const [hasUnsavedChanges, setHasUnsavedChangesState] = useState(false);
  const [textDrafts, setTextDraftsState] = useState<Record<string, string>>({});
  const textDraftsRef = useRef<Record<string, string>>({});
  const editRevisionRef = useRef(0);
  const savedRevisionRef = useRef(0);
  const savedUndoDepthRef = useRef<number | null>(0);

  const syncDirtyFlag = useCallback((committedDirty?: boolean) => {
    const hasDrafts = Object.keys(textDraftsRef.current).length > 0;
    const isCommittedDirty =
      committedDirty !== undefined
        ? committedDirty
        : editRevisionRef.current !== savedRevisionRef.current;
    const next = isCommittedDirty || hasDrafts;
    hasUnsavedChangesRef.current = next;
    setHasUnsavedChangesState(next);
  }, []);

  const markUnsaved = useCallback(() => {
    editRevisionRef.current += 1;
    // Any new forward edit invalidates any saved point that sat on a different undo branch.
    savedUndoDepthRef.current = null;
    syncDirtyFlag(true);
  }, [syncDirtyFlag]);

  const markSaved = useCallback(
    (revAtSave: number, undoDepthAtSave: number) => {
      if (revAtSave !== editRevisionRef.current) return;
      savedRevisionRef.current = revAtSave;
      savedUndoDepthRef.current = undoDepthAtSave;
      syncDirtyFlag(false);
    },
    [syncDirtyFlag],
  );

  const syncHistoryDirty = useCallback(
    (currentUndoDepth: number) => {
      if (savedUndoDepthRef.current !== null && currentUndoDepth === savedUndoDepthRef.current) {
        savedRevisionRef.current = editRevisionRef.current;
        syncDirtyFlag(false);
      } else {
        editRevisionRef.current += 1;
        syncDirtyFlag(true);
      }
    },
    [syncDirtyFlag],
  );

  const setTextDraft = useCallback((key: string, value: string | null) => {
    const next = { ...textDraftsRef.current };
    if (value === null) {
      delete next[key];
    } else {
      next[key] = value;
    }
    textDraftsRef.current = next;
    setTextDraftsState(next);
    const dirty =
      editRevisionRef.current !== savedRevisionRef.current || Object.keys(next).length > 0;
    hasUnsavedChangesRef.current = dirty;
    setHasUnsavedChangesState(dirty);
  }, []);

  const clearTextDrafts = useCallback(() => {
    textDraftsRef.current = {};
    setTextDraftsState({});
    const dirty = editRevisionRef.current !== savedRevisionRef.current;
    hasUnsavedChangesRef.current = dirty;
    setHasUnsavedChangesState(dirty);
  }, []);

  const clearSpotlight = useCallback(() => {
    if (spotlightTimerRef.current !== null) {
      window.clearTimeout(spotlightTimerRef.current);
      spotlightTimerRef.current = null;
    }
    setSpotlight(null);
  }, []);

  const pulseSpotlight = useCallback((selector: string, label?: string) => {
    if (spotlightTimerRef.current !== null) {
      window.clearTimeout(spotlightTimerRef.current);
    }
    setSpotlight({ selector, label });
    spotlightTimerRef.current = window.setTimeout(() => {
      spotlightTimerRef.current = null;
      setSpotlight(null);
    }, 4500);
  }, []);

  const [structure, setStructure] = useState<StructureReport | null>(null);
  const structureRef = useRef<StructureReport | null>(null);
  useEffect(() => {
    structureRef.current = structure;
  }, [structure]);
  const isPdfProject = structure?.source_kind === 'pdf';
  const [treeLimit, setTreeLimit] = useState(200);
  const [activeVolumeId, setActiveVolumeId] = useState(1);
  const [volumeSettings, setVolumeSettings] = useState<VolumeSettingsView | null>(null);
  const [selectedNodeId, setSelectedNodeId] = useState<number | null>(null);
  const [activeChapter, setActiveChapter] = useState<ChapterView | null>(null);
  const [images, setImages] = useState<ImageDiagnostic[]>([]);
  const [localAssets, setLocalAssets] = useState<LocalAssetListing | null>(null);
  const [bookshelf, setBookshelf] = useState<BookshelfEntry[]>([]);

  const [compileState, setCompileState] = useState<CompileState>('idle');
  const [lastError, setLastError] = useState<string | null>(null);
  const [lastToast, setLastToast] = useState<string | null>(null);
  const [dryRunSummary, setDryRunSummary] = useState<string | null>(null);
  const [diagnostics, setDiagnostics] = useState<BookDiagnostics | null>(null);
  const diagnosticsRef = useRef<BookDiagnostics | null>(null);
  const [compiledPdfBytes, setCompiledPdfBytes] = useState<Uint8Array | null>(null);
  const [imposedOutput, setImposedOutput] = useState<ImposedOutput | null>(null);
  const [chapterPreview, setChapterPreview] = useState<ChapterPreview | null>(null);
  const [activeSpreadPage, setActiveSpreadPage] = useState(1);
  const [activeSheetIndex, setActiveSheetIndex] = useState(0);

  const [recoveredDraft, setRecoveredDraft] = useState<StoredDraftMeta | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);

  const [busyLabel, setBusyLabel] = useState<string | null>(null);
  const busyStack = useRef<string[]>([]);
  const [autoSplitRequest, setAutoSplitRequest] = useState<{ targetPages?: number } | null>(null);
  const [explicitSplitsOpen, setExplicitSplitsOpen] = useState(false);
  const [previewSpreadPage, setPreviewSpreadPage] = useState(1);
  const [tourStep, setTourStep] = useState<number | null>(null);
  const [tourRunId, setTourRunId] = useState(0);
  const [focusedBlock, setFocusedBlock] = useState<{
    nodeId: number;
    blockIndex: number;
    token: number;
  } | null>(null);
  const [tutorialConfirmOpen, setTutorialConfirmOpen] = useState(false);
  const [pendingReplace, setPendingReplace] = useState<{
    kind: 'replace' | 'close';
    title: string;
    incomingName?: string;
  } | null>(null);
  const [dismissedOversize, setDismissedOversize] = useState<string | null>(null);
  const [memoryProfile, setMemoryProfileState] = useState<MemoryProfile>(readMemoryProfile);
  const memoryProfileRef = useRef<MemoryProfile>(readMemoryProfile());
  const [maxCompilePagesOverride, setMaxCompilePagesOverrideState] = useState<number | null>(
    readCompileLimitOverride,
  );
  const maxCompilePagesOverrideRef = useRef<number | null>(readCompileLimitOverride());
  const [lastGroupedNode, setLastGroupedNode] = useState<{ id: number; token: number } | null>(null);
  const draftInFlightRef = useRef(false);
  const fatalUnsubRef = useRef<(() => void) | null>(null);
  const tutorialQueryHandledRef = useRef(false);

  const setMemoryProfile = useCallback((profile: MemoryProfile) => {
    memoryProfileRef.current = profile;
    setMemoryProfileState(profile);
    writeMemoryProfile(profile);
    void clientRef.current?.setMemoryProfile?.(profile).catch(() => {
      // Ignore if client isn't connected yet; connectClient syncs on init.
    });
  }, []);

  /** Runs `fn` while showing `label` in the progress bar and canvas busy card (nest-safe). */
  const withBusy = useCallback(async <T,>(label: string, fn: () => Promise<T>): Promise<T> => {
    busyStack.current.push(label);
    setBusyLabel(label);
    try {
      return await fn();
    } finally {
      const idx = busyStack.current.lastIndexOf(label);
      if (idx >= 0) busyStack.current.splice(idx, 1);
      setBusyLabel(busyStack.current[busyStack.current.length - 1] ?? null);
    }
  }, []);

  const pushToast = useCallback(
    (tone: ToastNotice['tone'], message: string, action?: ToastNotice['action']) => {
      const id = toastSeq.current++;
      setLastToast(message);
      // Stack up to 3 distinct concurrent notices, collapsing identical active toasts.
      setToasts((prev) => {
        const deduped = prev.filter((item) => !(item.tone === tone && item.message === message));
        return [...deduped.slice(-2), { id, tone, message, action }];
      });
      window.setTimeout(
        () => setToasts((prev) => prev.filter((t) => t.id !== id)),
        tone === 'danger' || tone === 'warn' ? 7000 : 4500,
      );
    },
    [],
  );

  const setMaxCompilePagesOverride = useCallback(
    async (maxPages: number | null) => {
      const client = clientRef.current;
      if (client && !client.info.capabilities.canOverrideCompileLimit) {
        pushToast('warn', t('settings.compileLimitLanRestricted'));
        return;
      }
      if (client?.setMaxCompilePagesOverride) {
        try {
          await client.setMaxCompilePagesOverride(maxPages);
        } catch (err) {
          const msg = err instanceof Error ? err.message : String(err);
          pushToast('danger', msg);
          return;
        }
      }
      maxCompilePagesOverrideRef.current = maxPages;
      setMaxCompilePagesOverrideState(maxPages);
      writeCompileLimitOverride(maxPages);
      setDismissedOversize(null);
      setLastError((prev) => (prev && parseOversizeError(prev) ? null : prev));
    },
    [pushToast, t],
  );

  const [problemLog, setProblemLog] = useState<ProblemEntry[]>(readStoredProblems);
  const problemSeq = useRef(
    readStoredProblems().reduce((max, p) => Math.max(max, p.id), 0) + 1,
  );
  const [settingsFocus, setSettingsFocus] = useState<'diagnostics' | null>(null);

  const openDiagnostics = useCallback(() => {
    setSettingsFocus('diagnostics');
    setSettingsOpen(true);
  }, []);

  const clearProblemLog = useCallback(() => {
    setProblemLog([]);
    writeStoredProblems([]);
  }, []);

  /**
   * Records a failed operation: keeps the raw text for telemetry and Diagnostics, mirrors it to the
   * devtools console, and shows plain bindery language with a "Details" shortcut to the report.
   */
  const reportProblem = useCallback(
    (raw: string, context: string | null, shown?: string) => {
      const now = Date.now();
      if (
        lastProblemRef.current &&
        lastProblemRef.current.raw === raw &&
        now - lastProblemRef.current.at < 2000
      ) {
        return;
      }
      lastProblemRef.current = { raw, at: now };
      setLastError(raw);
      const human = humanizeError(raw, t);
      const message = shown ?? human.message;
      console.warn(`[quire] ${context ?? 'operation'} failed: ${raw}`);
      setProblemLog((prev) => {
        const next = [
          { id: problemSeq.current++, at: now, context, message, raw },
          ...prev,
        ].slice(0, MAX_PROBLEMS);
        writeStoredProblems(next);
        return next;
      });
      pushToast(human.kind === 'oversize' ? 'warn' : 'danger', message, {
        label: t('diagnostics.toastDetails'),
        onClick: openDiagnostics,
      });
    },
    [t, pushToast, openDiagnostics],
  );

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const setRibbonCollapsed = useCallback((collapsed: boolean) => {
    setRibbonCollapsedState(collapsed);
    writeRibbonCollapsed(collapsed);
  }, []);

  const setShowPrintGuides = useCallback((show: boolean) => {
    setShowPrintGuidesState(show);
    writeShowPrintGuides(show);
  }, []);

  const waitForPendingPatches = useCallback(async () => {
    while (
      typoInFlightRef.current ||
      typoPendingByVolRef.current.size > 0 ||
      impInFlightRef.current ||
      impPendingByVolRef.current.size > 0
    ) {
      if (typoInFlightRef.current) {
        await new Promise<void>((resolve) => typoWaitersRef.current.push(resolve));
      }
      if (impInFlightRef.current) {
        await new Promise<void>((resolve) => impWaitersRef.current.push(resolve));
      }
      if (!typoInFlightRef.current && !impInFlightRef.current) break;
    }
  }, []);

  const setRibbonTab = useCallback(
    (tab: RibbonTabId) => {
      if (!structureRef.current && tab !== 'file') {
        return;
      }
      if (isPdfRef.current && (tab === 'structure' || tab === 'edit' || tab === 'typeset')) {
        return;
      }
      ribbonTabRef.current = tab;
      setRibbonTabState(tab);
      setRibbonCollapsed(false);
      // Close Edit's docked right sidebar when leaving Edit so it never lingers on other tabs.
      if (tab !== 'edit') {
        setRightToolPanel(null);
      }
      // Book Options lives in TypesetTab, which unmounts on any other tab: close it in the store
      // too, so it never reports open (deferring preview refreshes) or pops back unasked.
      if (tab !== 'typeset' && bookOptionsOpenRef.current) {
        setBookOptionsOpenLatestRef.current(false);
      }
      if (tab === 'typeset' && !isPdfRef.current) {
        canvasViewRef.current = 'spread';
        setCanvasViewState('spread');
      } else if (tab === 'edit' && !isPdfRef.current) {
        canvasViewRef.current = 'edit';
        setCanvasViewState('edit');
      } else if (tab === 'impose') {
        canvasViewRef.current = 'imposed';
        setCanvasViewState('imposed');
      } else if (tab === 'structure' && canvasViewRef.current === 'imposed') {
        canvasViewRef.current = 'spread';
        setCanvasViewState('spread');
      }
    },
    [setRibbonCollapsed],
  );

  const setCanvasView = useCallback((view: CanvasViewMode) => {
    if (isPdfRef.current && view === 'edit') {
      return;
    }
    canvasViewRef.current = view;
    setCanvasViewState(view);
  }, []);

  /** Canvas view switcher: the reverse of setRibbonTab's coupling, so tab and view never disagree. */
  const switchCanvasView = useCallback(
    (view: CanvasViewMode) => {
      if (view === 'edit') {
        setRibbonTab('edit');
      } else if (view === 'imposed') {
        setRibbonTab('impose');
      } else {
        setCanvasView('spread');
        if (ribbonTabRef.current === 'impose' && !isPdfRef.current) {
          setRibbonTab('typeset');
        }
      }
    },
    [setRibbonTab, setCanvasView],
  );

  const setRoute = useCallback((next: AppRoute) => {
    setRouteState(next);
    if (typeof window !== 'undefined' && window.history?.pushState) {
      const studioPath = clientRef.current?.info.mode === 'local_native' ? '/' : '/studio';
      const targetPath = next === 'download' ? '/download' : studioPath;
      if (window.location.pathname !== targetPath) {
        window.history.pushState({}, '', targetPath);
      }
    }
  }, []);

  useEffect(() => {
    if (typeof document === 'undefined') return;
    document.title =
      route === 'download'
        ? 'Download Quire — Local Native Bookbinding App'
        : 'Quire Studio — Craft Bookbinding & Imposition';
  }, [route]);

  useEffect(() => {
    const onPop = () => {
      setRouteState(isDownloadPathname(window.location.pathname) ? 'download' : 'studio');
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  const scheduleDraftSnapshot = useCallback((title: string, assetBytes?: number) => {
    const client = clientRef.current;
    if (!client || !client.info.capabilities.draftRecovery) return;
    // On Local Native, skip large image-heavy browser IndexedDB snapshots (>= 4 MB) to avoid
    // downloading multi-megabyte archives over HTTP on every edit (use Local Bookshelf instead).
    if (client.info.mode === 'local_native' && (assetBytes ?? 0) >= 4 * 1024 * 1024) {
      return;
    }
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
    }
    const delayMs = memoryProfileRef.current === 'low_memory' ? 5000 : 1400;
    draftTimerRef.current = window.setTimeout(async () => {
      draftTimerRef.current = null;
      if (draftInFlightRef.current) return;
      draftInFlightRef.current = true;
      const gen = projectGenRef.current;
      try {
        const bytes = await client.exportProjectArchive();
        // A book closed or replaced meanwhile must not leave its draft behind.
        if (gen !== projectGenRef.current) return;
        await saveBrowserDraft(title, bytes);
      } catch {
        // Best-effort draft save (fatal WASM OOMs still surface via onFatalReset).
      } finally {
        draftInFlightRef.current = false;
      }
    }, delayMs);
  }, []);

  const resetWorkspaceState = useCallback(
    (nextCompileState: CompileState) => {
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
        draftTimerRef.current = null;
      }
      if (previewDebounceTimerRef.current !== null) {
        window.clearTimeout(previewDebounceTimerRef.current);
        previewDebounceTimerRef.current = null;
      }
      if (imposeTimerRef.current !== null) {
        window.clearTimeout(imposeTimerRef.current);
        imposeTimerRef.current = null;
      }
      clearSpotlight();
      typoPendingByVolRef.current.clear();
      impPendingByVolRef.current.clear();
      previewFollowUpRef.current = null;
      pendingPreviewRefreshRef.current = false;
      pendingReimposeRef.current = false;

      projectGenRef.current += 1;
      setProjectGen(projectGenRef.current);
      imposeSeqRef.current += 1;
      previewReqSeqRef.current += 1;
      selectVolumeSeqRef.current += 1;
      selectNodeSeqRef.current += 1;
      importSeqRef.current += 1;

      setSignaturesDialogOpenState(false);
      signaturesDialogOpenRef.current = false;
      setPageDesignTargetState(null);
      pageDesignTargetRef.current = null;
      setInspectorOpen(false);
      setImposeOptionsOpenState(false);
      imposeOptionsOpenRef.current = false;
      setBookOptionsOpenState(false);
      bookOptionsOpenRef.current = false;
      setImagesModalOpenState(false);
      imagesModalOpenRef.current = false;
      setAssetsOpen(false);
      setBookshelfOpen(false);
      setCommandPaletteOpen(false);
      setAutoSplitRequest(null);
      setExplicitSplitsOpen(false);
      setExportPreflight(null);
      setRightToolPanel(null);
      setSelectedImageAssetId(null);
      setTutorialConfirmOpen(false);
      setTourStep(null);
      setDismissedOversize(null);
      setDryRunSummary(null);
      setExportedArchiveCount(0);
      setSmartTypographyCount(0);
      setSawBookOptions(false);
      setRenamedNodeCount(0);
      setLastGroupedNode(null);
      setFocusedBlock(null);

      structureRef.current = null;
      setStructure(null);
      isPdfRef.current = false;
      treeLimitRef.current = 200;
      setTreeLimit(200);
      activeVolumeIdRef.current = 1;
      setActiveVolumeId(1);
      volumeSettingsRef.current = null;
      setVolumeSettings(null);
      selectedNodeIdRef.current = null;
      setSelectedNodeId(null);
      setActiveChapter(null);
      setImages([]);
      diagnosticsRef.current = null;
      setDiagnostics(null);
      setCompiledPdfBytes(null);
      imposedOutputRef.current = null;
      setImposedOutput(null);
      setChapterPreview(null);
      setCompileState(nextCompileState);
      setLastError(null);
      setActiveSpreadPage(1);
      setPreviewSpreadPage(1);
      setActiveSheetIndex(0);

      textDraftsRef.current = {};
      setTextDraftsState({});
      savedRevisionRef.current = editRevisionRef.current;
      savedUndoDepthRef.current = 0;
      hasUnsavedChangesRef.current = false;
      setHasUnsavedChangesState(false);

      ribbonTabRef.current = 'file';
      setRibbonTabState('file');
      canvasViewRef.current = 'spread';
      setCanvasViewState('spread');
    },
    [clearSpotlight],
  );

  const closeProject = useCallback(async () => {
    resetWorkspaceState('idle');
  }, [resetWorkspaceState]);

  const requestCloseProject = useCallback(() => {
    const cur = structureRef.current;
    if (!cur) return;
    if (hasUnsavedChangesRef.current || Object.keys(textDraftsRef.current).length > 0) {
      pendingReplaceRef.current = async () => {
        await closeProject();
        // Discard & Close: the browser draft holds exactly the edits the user chose to drop.
        await clearBrowserDraft();
        setRecoveredDraft(null);
      };
      setPendingReplace({ kind: 'close', title: cur.title || t('app.untitled') });
      return;
    }
    void closeProject();
  }, [closeProject, t]);

  const syncAfterProjectLoad = useCallback(
    async (report: StructureReport, preferredVolId = 1): Promise<boolean> => {
      const client = clientRef.current;
      if (!client) return false;
      const isPdf = report.source_kind === 'pdf';
      isPdfRef.current = isPdf;
      projectGenRef.current += 1;
      const gen = projectGenRef.current;
      setProjectGen(gen);
      imposeSeqRef.current += 1;
      previewReqSeqRef.current += 1;
      selectVolumeSeqRef.current += 1;
      selectNodeSeqRef.current += 1;
      if (draftTimerRef.current !== null) {
        window.clearTimeout(draftTimerRef.current);
        draftTimerRef.current = null;
      }
      if (previewDebounceTimerRef.current !== null) {
        window.clearTimeout(previewDebounceTimerRef.current);
        previewDebounceTimerRef.current = null;
      }
      if (imposeTimerRef.current !== null) {
        window.clearTimeout(imposeTimerRef.current);
        imposeTimerRef.current = null;
      }
      clearSpotlight();
      typoPendingByVolRef.current.clear();
      impPendingByVolRef.current.clear();
      previewFollowUpRef.current = null;

      structureRef.current = report;
      setStructure(report);
      const volId =
        report.volumes.find((v) => v.volume_id === preferredVolId)?.volume_id ??
        report.volumes[0]?.volume_id ??
        1;
      activeVolumeIdRef.current = volId;
      setActiveVolumeId(volId);
      diagnosticsRef.current = null;
      setDiagnostics(null);
      setCompiledPdfBytes(null);
      setImposedOutput(null);
      imposedOutputRef.current = null;
      setChapterPreview(null);
      setSmartTypographyCount(0);
      setSawBookOptions(false);
      setRenamedNodeCount(0);
      setExportedArchiveCount(0);
      setTourStep(null);
      setTutorialConfirmOpen(false);
      setSignaturesDialogOpenState(false);
      signaturesDialogOpenRef.current = false;
      setPageDesignTargetState(null);
      pageDesignTargetRef.current = null;
      setInspectorOpen(false);
      setBookOptionsOpenState(false);
      bookOptionsOpenRef.current = false;
      setImposeOptionsOpenState(false);
      imposeOptionsOpenRef.current = false;
      setImagesModalOpenState(false);
      imagesModalOpenRef.current = false;
      setDismissedOversize(null);
      setDryRunSummary(null);
      setAssetsOpen(false);
      setFocusedBlock(null);
      pendingPreviewRefreshRef.current = false;
      pendingReimposeRef.current = false;
      textDraftsRef.current = {};
      setTextDraftsState({});
      savedRevisionRef.current = editRevisionRef.current;
      savedUndoDepthRef.current = report.undo_depth;
      hasUnsavedChangesRef.current = false;
      setHasUnsavedChangesState(false);
      setAutoSplitRequest(null);
      setExplicitSplitsOpen(false);
      setExportPreflight(null);
      setCommandPaletteOpen(false);
      setBookshelfOpen(false);
      setRightToolPanel(null);
      setSelectedImageAssetId(null);
      setCompileState(isPdf ? 'imposing' : 'idle');
      setLastError(null);
      setActiveSpreadPage(1);
      setActiveSheetIndex(0);

      if (isPdf) {
        selectedNodeIdRef.current = null;
        setSelectedNodeId(null);
        setActiveChapter(null);
        setLastGroupedNode(null);
        setImages([]);
        ribbonTabRef.current = 'impose';
        setRibbonTabState('impose');
        canvasViewRef.current = 'imposed';
        setCanvasViewState('imposed');
        setInspectorTab('warnings');
        try {
          const [settings, assets, compiled] = await Promise.all([
            client.getVolumeSettings(volId),
            client.listLocalAssets(),
            client.compileBook(volId),
          ]);
          if (projectGenRef.current !== gen) return false;
          volumeSettingsRef.current = settings;
          setVolumeSettings(settings);
          setLocalAssets(assets);
          diagnosticsRef.current = compiled.diagnostics;
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
          const imposed = await client.imposePdf(volId);
          if (projectGenRef.current !== gen) return false;
          if (memoryProfileRef.current === 'low_memory') {
            setCompiledPdfBytes(null);
          }
          imposedOutputRef.current = imposed;
          setImposedOutput(imposed);
          setCompileState('ready');
        } catch (err) {
          if (projectGenRef.current !== gen) return false;
          setCompileState('error');
          reportProblem(err instanceof Error ? err.message : String(err), null);
          return false;
        }
        scheduleDraftSnapshot(report.title, report.asset_bytes);
        return projectGenRef.current === gen;
      }

      canvasViewRef.current = 'spread';
      setCanvasViewState('spread');
      ribbonTabRef.current = 'typeset';
      setRibbonTabState('typeset');

      const firstNode = report.volumes[0]?.first_node ?? findFirstLeafNodeId(report.tree);
      selectedNodeIdRef.current = firstNode;
      setSelectedNodeId(firstNode);
      setLastGroupedNode(null);

      try {
        const [settings, imgs, assets] = await Promise.all([
          client.getVolumeSettings(volId),
          client.inspectImages(volId),
          client.listLocalAssets(),
        ]);
        if (projectGenRef.current !== gen) return false;
        volumeSettingsRef.current = settings;
        setVolumeSettings(settings);
        setImages(imgs);
        setLocalAssets(assets);
        if (firstNode !== null) {
          const ch = await client.readChapter(firstNode, 0, 80);
          if (projectGenRef.current !== gen) return false;
          setActiveChapter(ch);
        } else {
          setActiveChapter(null);
        }
        // Fast initial single-chapter SVG preview so canvas shows real typography immediately.
        try {
          const previewPages = MEMORY_PROFILE_LIMITS[memoryProfileRef.current].previewPages;
          const prev = await client.previewChapterSvg(volId, firstNode ?? undefined, previewPages);
          if (projectGenRef.current !== gen) return false;
          setChapterPreview(prev);
          setPreviewSpreadPage(1);
        } catch {
          if (projectGenRef.current !== gen) return false;
          // Non-fatal if preview cannot render yet (e.g. empty chapter or missing font).
        }
      } catch (err) {
        if (projectGenRef.current !== gen) return false;
        reportProblem(err instanceof Error ? err.message : String(err), null);
        return false;
      }
      scheduleDraftSnapshot(report.title, report.asset_bytes);
      return projectGenRef.current === gen;
    },
    [clearSpotlight, reportProblem, scheduleDraftSnapshot],
  );

  const handleFatalWorkerReset = useCallback(
    (rawError: string) => {
      resetWorkspaceState('error');
      reportProblem(rawError, 'WASM engine');
      const isOom =
        !/WASM panic:/i.test(rawError) &&
        /WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed/i.test(
          rawError,
        );
      void loadBrowserDraftMeta(isOom).then((draft) => {
        if (draft) setRecoveredDraft(draft);
      });
    },
    [resetWorkspaceState, reportProblem],
  );

  const connectClient = useCallback(
    async (explicitToken?: string, isCancelled?: () => boolean) => {
      try {
        const client = await createQuireClient(explicitToken);
        if (isCancelled?.()) {
          await client.dispose();
          return;
        }
        setInitError(null);
        fatalUnsubRef.current?.();
        fatalUnsubRef.current = client.onFatalReset?.(handleFatalWorkerReset) ?? null;
        clientRef.current = client;
        setClientState(client);
        setRuntime(client.info);
        setAuthRequired(null);
        const authToken =
          client instanceof LocalHttpQuireClient ? client.getAuthToken() : undefined;
        attachNativeThemeCss(client.info.capabilities.customThemeCss, authToken);
        await client.setMemoryProfile?.(memoryProfileRef.current).catch(() => {
          // Best-effort sync of persisted memory preference.
        });
        if (maxCompilePagesOverrideRef.current !== null) {
          // The effective limit is whatever the engine accepted: a remembered override the
          // server cannot honour (e.g. --lan from a remote peer) must not show as active.
          let accepted = false;
          if (client.info.capabilities.canOverrideCompileLimit && client.setMaxCompilePagesOverride) {
            try {
              await client.setMaxCompilePagesOverride(maxCompilePagesOverrideRef.current);
              accepted = true;
            } catch (err) {
              console.warn(
                `[quire] compile-limit override refused: ${err instanceof Error ? err.message : String(err)}`,
              );
            }
          }
          if (!accepted && !isCancelled?.()) {
            maxCompilePagesOverrideRef.current = null;
            setMaxCompilePagesOverrideState(null);
          }
        }

        try {
          const assets = await client.listLocalAssets();
          if (!isCancelled?.()) setLocalAssets(assets);
        } catch {
          // Ignore if no fonts loaded yet.
        }
        if (client.listBookshelf) {
          try {
            const shelf = await client.listBookshelf();
            if (!isCancelled?.()) setBookshelf(shelf);
          } catch {
            // Ignore empty shelf.
          }
        }
        if (client.info.capabilities.draftRecovery) {
          const draft = await loadBrowserDraftMeta();
          if (!isCancelled?.() && draft) setRecoveredDraft(draft);
        }
        if (!isCancelled?.()) setReady(true);
      } catch (err) {
        if (isCancelled?.()) return;
        if (err instanceof NativeAuthRequiredError) {
          setInitError(null);
          setAuthRequired({ invalid: err.invalidToken });
          setReady(false);
          return;
        }
        setInitError(err instanceof Error ? err.message : String(err));
      }
    },
    [attachNativeThemeCss, handleFatalWorkerReset],
  );

  const submitAuthToken = useCallback(
    async (token: string) => {
      setInitError(null);
      await connectClient(token);
    },
    [connectClient],
  );

  const retryConnect = useCallback(() => {
    setInitError(null);
    setReady(false);
    void connectClient();
  }, [connectClient]);

  useEffect(() => {
    let cancelled = false;
    void Promise.resolve().then(() => {
      if (!cancelled) void connectClient(undefined, () => cancelled);
    });

    const onPageHide = (e: PageTransitionEvent) => {
      // Never dispose the worker/HTTP session when the browser preserves the page in BFCache.
      if (!e.persisted) {
        void clientRef.current?.dispose();
      }
    };
    window.addEventListener('pagehide', onPageHide);
    return () => {
      cancelled = true;
      window.removeEventListener('pagehide', onPageHide);
      if (draftTimerRef.current !== null) window.clearTimeout(draftTimerRef.current);
      if (imposeTimerRef.current !== null) window.clearTimeout(imposeTimerRef.current);
      if (previewDebounceTimerRef.current !== null) {
        window.clearTimeout(previewDebounceTimerRef.current);
      }
      if (spotlightTimerRef.current !== null) window.clearTimeout(spotlightTimerRef.current);
      void clientRef.current?.dispose();
    };
  }, [connectClient]);

  useEffect(() => {
    if (!hasUnsavedChanges) return;
    const onBeforeUnload = (e: BeforeUnloadEvent) => {
      e.preventDefault();
      e.returnValue = '';
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => window.removeEventListener('beforeunload', onBeforeUnload);
  }, [hasUnsavedChanges]);

  useEffect(() => {
    canvasViewRef.current = canvasView;
  }, [canvasView]);

  useEffect(() => {
    ribbonTabRef.current = ribbonTab;
  }, [ribbonTab]);

  useEffect(() => {
    imposedOutputRef.current = imposedOutput;
  }, [imposedOutput]);

  useEffect(() => {
    activeVolumeIdRef.current = activeVolumeId;
  }, [activeVolumeId]);

  useEffect(() => {
    selectedNodeIdRef.current = selectedNodeId;
  }, [selectedNodeId]);

  useEffect(() => {
    activeChapterRef.current = activeChapter;
  }, [activeChapter]);

  useEffect(() => {
    volumeSettingsRef.current = volumeSettings;
  }, [volumeSettings]);

  useEffect(() => {
    diagnosticsRef.current = diagnostics;
  }, [diagnostics]);

  const runAction = useCallback(
    async <T,>(fn: (client: QuireClient) => Promise<T>, busy?: string): Promise<T | null> => {
      const client = clientRef.current;
      if (!client) return null;
      const exec = async (): Promise<T | null> => {
      try {
        setLastError(null);
        return await fn(client);
      } catch (err) {
        reportProblem(err instanceof Error ? err.message : String(err), busy ?? null);
        return null;
      }
      };
      return busy ? withBusy(busy, exec) : exec();
    },
    [reportProblem, withBusy],
  );

  const refreshStructureAndSettings = useCallback(
    async (
      volId = activeVolumeIdRef.current,
      limit = treeLimitRef.current,
      opts?: { fromHistory?: boolean },
    ): Promise<{
      report: StructureReport;
      volumeId: number;
      selectedNodeId: number | null;
    } | null> => {
      const client = clientRef.current;
      if (!client) return null;
      const gen = projectGenRef.current;
      const report = await client.inspectStructure(0, limit);
      if (projectGenRef.current !== gen) return null;
      structureRef.current = report;
      setStructure(report);
      const nextVolId =
        report.volumes.find((v) => v.volume_id === volId)?.volume_id ??
        report.volumes[0]?.volume_id ??
        1;
      activeVolumeIdRef.current = nextVolId;
      setActiveVolumeId(nextVolId);

      let nextNodeId = selectedNodeIdRef.current;
      if (report.source_kind === 'pdf') {
        nextNodeId = null;
      } else {
        const assignedAll = new Set<number>();
        for (const v of report.volumes) {
          for (const nid of v.node_ids ?? []) assignedAll.add(nid);
        }
        const existsInTree = nextNodeId !== null && findNodeSummary(report.tree, nextNodeId) !== null;
        const existsInVolumes = nextNodeId !== null && assignedAll.has(nextNodeId);
        if (nextNodeId === null || (!existsInTree && !existsInVolumes)) {
          const activeVol = report.volumes.find((v) => v.volume_id === nextVolId);
          nextNodeId = activeVol?.first_node ?? findFirstLeafNodeId(report.tree);
        }
      }
      if (nextNodeId !== selectedNodeIdRef.current) {
        selectedNodeIdRef.current = nextNodeId;
        setSelectedNodeId(nextNodeId);
      }

      const [settings, imgs] = await Promise.all([
        client.getVolumeSettings(nextVolId),
        client.inspectImages(nextVolId),
      ]);
      if (projectGenRef.current !== gen) return null;
      volumeSettingsRef.current = settings;
      setVolumeSettings(settings);
      setImages(imgs);
      if (opts?.fromHistory) {
        syncHistoryDirty(report.undo_depth);
      } else {
        markUnsaved();
      }
      scheduleDraftSnapshot(report.title, report.asset_bytes);
      return { report, volumeId: nextVolId, selectedNodeId: nextNodeId };
    },
    [markUnsaved, syncHistoryDirty, scheduleDraftSnapshot],
  );

  const enqueueImport = useCallback(
    (fn: (isLatest: () => boolean) => Promise<boolean>): Promise<boolean> => {
      const mySeq = ++importSeqRef.current;
      const run = async (): Promise<boolean> => {
        if (importSeqRef.current !== mySeq) return false;
        return fn(() => importSeqRef.current === mySeq);
      };
      const next = importQueueRef.current.then(run, run);
      importQueueRef.current = next;
      return next;
    },
    [],
  );

  const confirmPendingReplace = useCallback(async () => {
    const fn = pendingReplaceRef.current;
    pendingReplaceRef.current = null;
    setPendingReplace(null);
    if (fn) await fn();
  }, []);

  const cancelPendingReplace = useCallback(() => {
    pendingReplaceRef.current = null;
    setPendingReplace(null);
  }, []);

  const guardReplaceOrRun = useCallback(
    (incomingName: string, action: () => Promise<boolean>, bypassConfirm = false): Promise<boolean> => {
      const cur = structureRef.current;
      if (!bypassConfirm && cur && hasUnsavedChangesRef.current) {
        pendingReplaceRef.current = async () => {
          await action();
        };
        setPendingReplace({
          kind: 'replace',
          title: cur.title || t('app.untitled'),
          incomingName,
        });
        return Promise.resolve(false);
      }
      return action();
    },
    [t],
  );

  const announceImportedReport = useCallback(
    (report: StructureReport) => {
      if (report.source_kind === 'pdf') {
        const pp = report.pdf_source?.page_count ?? 0;
        pushToast('ok', `Imported "${report.title}" (${pp} ${pp === 1 ? 'page' : 'pages'})`);
      } else {
        const count =
          report.volumes.reduce((sum, v) => sum + v.chapter_count, 0) || report.chapter_count;
        pushToast('ok', `Imported "${report.title}" (${count} ${count === 1 ? 'chapter' : 'chapters'})`);
      }
    },
    [pushToast],
  );

  const importEpubDirect = useCallback(
    (file: File) =>
      enqueueImport(async (isLatest) => {
        const ok = await runAction(async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.importEpub(file.name, bytes);
          if (!isLatest()) return false;
          setRecoveredDraft(null);
          treeLimitRef.current = 200;
          setTreeLimit(200);
          setTourStep(null);
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          announceImportedReport(report);
          return true;
        }, t('busy.importEpub', { name: file.name }));
        return ok === true;
      }),
    [enqueueImport, runAction, syncAfterProjectLoad, announceImportedReport, t],
  );

  const importEpub = useCallback(
    (file: File) => guardReplaceOrRun(file.name, () => importEpubDirect(file)),
    [guardReplaceOrRun, importEpubDirect],
  );

  const importPdfDirect = useCallback(
    (file: File) =>
      enqueueImport(async (isLatest) => {
        const ok = await runAction(async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.importPdf(file.name, bytes);
          if (!isLatest()) return false;
          setRecoveredDraft(null);
          treeLimitRef.current = 200;
          setTreeLimit(200);
          setTourStep(null);
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          announceImportedReport(report);
          return true;
        }, t('busy.importPdf', { name: file.name }));
        return ok === true;
      }),
    [enqueueImport, runAction, syncAfterProjectLoad, announceImportedReport, t],
  );

  const importPdf = useCallback(
    (file: File) => guardReplaceOrRun(file.name, () => importPdfDirect(file)),
    [guardReplaceOrRun, importPdfDirect],
  );

  const loadArchiveDirect = useCallback(
    (file: File) =>
      enqueueImport(async (isLatest) => {
        const ok = await runAction(async (client) => {
          const bytes = new Uint8Array(await file.arrayBuffer());
          if (!isLatest()) return false;
          const report = await client.loadProjectArchive(file.name, bytes);
          if (!isLatest()) return false;
          setRecoveredDraft(null);
          treeLimitRef.current = 200;
          setTreeLimit(200);
          setTourStep(null);
          const synced = await syncAfterProjectLoad(report, 1);
          if (!synced || !isLatest()) return false;
          pushToast('ok', `Loaded "${report.title}"`);
          return true;
        }, t('busy.openArchive', { name: file.name }));
        return ok === true;
      }),
    [enqueueImport, runAction, syncAfterProjectLoad, pushToast, t],
  );

  const loadArchive = useCallback(
    async (file: File) => {
      await guardReplaceOrRun(file.name, () => loadArchiveDirect(file));
    },
    [guardReplaceOrRun, loadArchiveDirect],
  );

  const importDroppedFile = useCallback(
    async (file: File) => {
      const lower = file.name.toLowerCase();
      if (lower.endsWith('.quire')) {
        await loadArchive(file);
        return;
      }
      // Sniff first 1 KB so extensionless PDFs route consistently across WASM and Native,
      // while ZIP archives (including EPUBs containing stored PDF attachments) never route to PDF.
      const head = new Uint8Array(await file.slice(0, 1024).arrayBuffer());
      const isZip =
        head.length >= 4 &&
        head[0] === 0x50 &&
        head[1] === 0x4b &&
        (head[2] === 0x03 || head[2] === 0x05 || head[2] === 0x07);
      let hasPdfMagic = false;
      if (!isZip) {
        for (let i = 0; i + 5 <= head.length; i++) {
          if (
            head[i] === 0x25 &&
            head[i + 1] === 0x50 &&
            head[i + 2] === 0x44 &&
            head[i + 3] === 0x46 &&
            head[i + 4] === 0x2d
          ) {
            hasPdfMagic = true;
            break;
          }
        }
      }
      if (!isZip && (lower.endsWith('.pdf') || hasPdfMagic)) {
        await importPdf(file);
      } else {
        await importEpub(file);
      }
    },
    [loadArchive, importPdf, importEpub],
  );

  const exportArchive = useCallback(async () => {
    // Save what the user sees: queued settings patches reach the engine before the archive is cut.
    await waitForPendingPatches();
    const revAtStart = editRevisionRef.current;
    const depthAtStart = structureRef.current?.undo_depth ?? 0;
    await runAction(async (client) => {
      const bytes = await client.exportProjectArchive();
      const fname = slugFile(structureRef.current?.title ?? 'project', 'project.quire');
      triggerDownload(bytes, fname, 'application/octet-stream');
      setExportedArchiveCount((c) => c + 1);
      markSaved(revAtStart, depthAtStart);
      pushToast('ok', `Exported ${fname}`);
    }, t('busy.exportArchive'));
  }, [waitForPendingPatches, runAction, markSaved, pushToast, t]);

  const restoreDraft = useCallback(async () => {
    if (!recoveredDraft) return;
    await enqueueImport(async (isLatest) => {
      const ok = await runAction(async (client) => {
        const fullDraft = await loadBrowserDraft();
        if (!isLatest()) return false;
        if (!fullDraft) {
          setRecoveredDraft(null);
          return false;
        }
        const report = await client.loadProjectArchive('draft.quire', fullDraft.bytes);
        if (!isLatest()) return false;
        setRecoveredDraft(null);
        treeLimitRef.current = 200;
        setTreeLimit(200);
        if (await syncAfterProjectLoad(report, 1)) {
          if (!isLatest()) return false;
          markUnsaved();
          pushToast('ok', `Restored browser draft "${report.title}"`);
          return true;
        }
        return false;
      }, t('busy.restoreDraft'));
      return ok === true;
    });
  }, [recoveredDraft, enqueueImport, runAction, syncAfterProjectLoad, markUnsaved, pushToast, t]);

  const discardDraft = useCallback(async () => {
    await clearBrowserDraft();
    setRecoveredDraft(null);
  }, []);

  const loadMoreTreeNodes = useCallback(async () => {
    const gen = projectGenRef.current;
    const nextLimit = treeLimitRef.current + 300;
    treeLimitRef.current = nextLimit;
    setTreeLimit(nextLimit);
    await runAction(async (client) => {
      const report = await client.inspectStructure(0, nextLimit);
      if (projectGenRef.current !== gen) return;
      structureRef.current = report;
      setStructure(report);
    });
  }, [runAction]);

  const loadAllTreeNodes = useCallback(async (): Promise<StructureReport | null> => {
    const cur = structureRef.current;
    if (!cur) return null;
    if (!cur.tree_truncated) return cur;
    const gen = projectGenRef.current;
    // total_nodes counts every literary node, so this limit always covers the whole tree.
    const targetLimit = Math.max(treeLimitRef.current, cur.total_nodes + 1);
    return runAction(async (client) => {
      const report = await client.inspectStructure(0, targetLimit);
      if (projectGenRef.current !== gen) return null;
      treeLimitRef.current = targetLimit;
      setTreeLimit(targetLimit);
      structureRef.current = report;
      setStructure(report);
      return report;
    });
  }, [runAction]);

  const selectVolume = useCallback(
    async (volumeId: number) => {
      const targetVol = structureRef.current?.volumes.find((v) => v.volume_id === volumeId);
      const firstNode = targetVol?.first_node ?? null;
      const volSeq = ++selectVolumeSeqRef.current;
      const gen = projectGenRef.current;
      // Clicking the already-active volume resets cleanly to its start without discarding compiled output.
      if (volumeId === activeVolumeIdRef.current && (compiledPdfBytes || imposedOutput)) {
        setActiveSpreadPage(1);
        setPreviewSpreadPage(1);
        setActiveSheetIndex(0);
        if (firstNode !== null) {
          selectedNodeIdRef.current = firstNode;
          setSelectedNodeId(firstNode);
          await runAction(async (client) => {
            const ch = await client.readChapter(firstNode, 0, 80);
            if (volSeq === selectVolumeSeqRef.current && gen === projectGenRef.current) {
              setActiveChapter(ch);
            }
          });
        }
        return;
      }

      // Only a book that already shows sheets follows the switch onto sheets; otherwise the impose
      // card stays until the user imposes (PDF projects are always imposed).
      const hadSheets = imposedOutputRef.current !== null || isPdfRef.current;
      const imposing = { seq: null as number | null };
      const done = await runAction(async (client) => {
        activeVolumeIdRef.current = volumeId;
        setActiveVolumeId(volumeId);
        diagnosticsRef.current = null;
        setDiagnostics(null);
        setCompiledPdfBytes(null);
        setImposedOutput(null);
        imposedOutputRef.current = null;
        if (imposeTimerRef.current !== null) {
          window.clearTimeout(imposeTimerRef.current);
          imposeTimerRef.current = null;
        }
        imposeSeqRef.current += 1;
        setCompileState('idle');
        setActiveSpreadPage(1);
        setActiveSheetIndex(0);
        if (firstNode !== null) {
          selectedNodeIdRef.current = firstNode;
          setSelectedNodeId(firstNode);
        }
        const [settings, imgs] = await Promise.all([
          client.getVolumeSettings(volumeId),
          client.inspectImages(volumeId),
        ]);
        if (
          volSeq !== selectVolumeSeqRef.current ||
          gen !== projectGenRef.current ||
          activeVolumeIdRef.current !== volumeId
        ) {
          return;
        }
        volumeSettingsRef.current = settings;
        setVolumeSettings(settings);
        setImages(imgs);
        if (firstNode !== null) {
          try {
            const ch = await client.readChapter(firstNode, 0, 80);
            if (volSeq !== selectVolumeSeqRef.current || gen !== projectGenRef.current) return;
            setActiveChapter(ch);
          } catch {
            if (volSeq === selectVolumeSeqRef.current && gen === projectGenRef.current) {
              setActiveChapter(null);
            }
          }
        }
        if (canvasViewRef.current === 'imposed' && hadSheets) {
          const impSeq = ++imposeSeqRef.current;
          imposing.seq = impSeq;
          setCompileState('imposing');
          const compiled = await client.compileBook(volumeId);
          if (
            volSeq !== selectVolumeSeqRef.current ||
            gen !== projectGenRef.current ||
            impSeq !== imposeSeqRef.current ||
            activeVolumeIdRef.current !== volumeId
          ) {
            return;
          }
          diagnosticsRef.current = compiled.diagnostics;
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
          const imposed = await client.imposePdf(volumeId);
          if (
            volSeq !== selectVolumeSeqRef.current ||
            gen !== projectGenRef.current ||
            impSeq !== imposeSeqRef.current ||
            activeVolumeIdRef.current !== volumeId
          ) {
            return;
          }
          imposedOutputRef.current = imposed;
          setImposedOutput(imposed);
          setCompileState('ready');
          return;
        }
        try {
          const reqSeq = ++previewReqSeqRef.current;
          const previewPages = MEMORY_PROFILE_LIMITS[memoryProfileRef.current].previewPages;
          const prev = await client.previewChapterSvg(volumeId, firstNode ?? undefined, previewPages, 0, true);
          if (
            reqSeq === previewReqSeqRef.current &&
            volSeq === selectVolumeSeqRef.current &&
            gen === projectGenRef.current &&
            activeVolumeIdRef.current === volumeId
          ) {
            setChapterPreview(prev);
            setPreviewSpreadPage((prev.page_offset ?? 0) + 1);
          }
        } catch {
          if (volSeq === selectVolumeSeqRef.current && gen === projectGenRef.current) {
            setChapterPreview(null);
          }
        }
        return true;
      }, t('busy.openVolume', { id: volumeId }));
      // A failed compile/impose must not leave the Sheets card spinning on 'imposing'.
      if (
        done === null &&
        imposing.seq !== null &&
        volSeq === selectVolumeSeqRef.current &&
        gen === projectGenRef.current &&
        imposing.seq === imposeSeqRef.current &&
        activeVolumeIdRef.current === volumeId
      ) {
        setCompileState('error');
      }
    },
    [compiledPdfBytes, imposedOutput, runAction, t],
  );

  const selectNode = useCallback(
    async (nodeId: number, switchToEdit = false) => {
      selectedNodeIdRef.current = nodeId;
      setSelectedNodeId(nodeId);
      if (switchToEdit) switchCanvasView('edit');
      const targetView: CanvasViewMode = switchToEdit ? 'edit' : canvasViewRef.current;
      const compiled = Boolean(compiledPdfBytes && diagnostics);
      const curStruct = structureRef.current;
      const nodeSeq = ++selectNodeSeqRef.current;
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;

      // Resolve leaf node for container items (used for Text View & volume membership), while
      // letting Spread View preview/jump straight to the container's printed half-title divider!
      const summary = curStruct ? findNodeSummary(curStruct.tree, nodeId) : null;
      const isContainer = Boolean(summary && summary.children.length > 0);
      // A container split across books resolves to its first chapter in the active book, so a
      // "(cont.)" row opens this book's part of it (node_ids is complete even past the tree window).
      const containerLeaves = isContainer ? collectLeafIds(summary!.children) : [];
      const activeIds = new Set(curStruct?.volumes.find((v) => v.volume_id === volId)?.node_ids ?? []);
      const leafId = isContainer
        ? (containerLeaves.find((id) => activeIds.has(id)) ?? containerLeaves[0] ?? nodeId)
        : nodeId;
      const dividerMarker = isContainer
        ? diagnostics?.special_pages?.find(
            (p) => p.kind === 'divider_page' && p.node_id === nodeId,
          )
        : undefined;
      const chapterMetric = diagnostics?.chapters.find((c) => c.node_id === leafId);
      const targetPage = dividerMarker?.page ?? chapterMetric?.start_page;

      if (targetView === 'spread' && compiled && targetPage !== undefined) {
        setActiveSpreadPage(targetPage);
      } else if (targetView === 'imposed') {
        if (targetPage !== undefined && imposedOutput?.plan) {
          const duplexMode = volumeSettings?.imposition.duplex_mode ?? 'duplex';
          const reverseBacks = volumeSettings?.imposition.reverse_manual_backs ?? true;
          const loc = sheetLocationForPage(imposedOutput.plan, targetPage);
          const sheetIdx = sheetIndexForPage(
            imposedOutput.plan,
            targetPage,
            duplexMode,
            reverseBacks,
          );
          const labelTitle = dividerMarker?.title ?? chapterMetric?.title ?? summary?.title ?? '';
          if (sheetIdx !== null && loc) {
            setActiveSheetIndex(sheetIdx);
            const side = loc.side === 'back' ? t('canvas.sheetBack') : t('canvas.sheetFront');
            pushToast('neutral', `${labelTitle} · p. ${targetPage} (Sheet ${loc.sheetNum}, ${side})`);
          } else if (loc && (duplexMode === 'fronts_only' || duplexMode === 'backs_only')) {
            const printedSide = duplexMode === 'fronts_only' ? 'front' : 'back';
            const fallbackIdx = encodeOutputSide(
              loc.sheetNum,
              printedSide,
              imposedOutput.plan.total_sheets,
              duplexMode,
              reverseBacks,
            );
            setActiveSheetIndex(fallbackIdx);
            const omittedLabel = loc.side === 'back' ? t('canvas.sheetBack') : t('canvas.sheetFront');
            const shownLabel = printedSide === 'back' ? t('canvas.sheetBack') : t('canvas.sheetFront');
            const modeLabel =
              duplexMode === 'fronts_only' ? t('impose.duplexFronts') : t('impose.duplexBacks');
            pushToast(
              'neutral',
              `${labelTitle} · p. ${targetPage} is on ${omittedLabel} (omitted in ${modeLabel}) — showing Sheet ${loc.sheetNum} ${shownLabel}`,
            );
          } else if (volumeSettings?.imposition.page_range) {
            pushToast(
              'neutral',
              `${labelTitle} · p. ${targetPage} is outside the active page range (${volumeSettings.imposition.page_range})`,
            );
          }
        } else {
          // Not compiled/imposed yet: switch to Spread (and its Typeset tab) so the chapter/divider is visibly shown.
          switchCanvasView('spread');
        }
      }

      const assignedIds = new Set<number>();
      for (const v of curStruct?.volumes ?? []) {
        for (const nid of v.node_ids ?? []) assignedIds.add(nid);
      }
      const isExcludedLeaf = assignedIds.size > 0 && !assignedIds.has(leafId);

      const previewTargetId = isContainer ? nodeId : leafId;
      const previewIt =
        (targetView === 'spread' || (targetView === 'imposed' && targetPage === undefined)) &&
        (!compiled || isExcludedLeaf);
      await withBusy(previewIt ? t('busy.preview') : t('busy.openChapter'), async () => {
        await runAction(async (client) => {
          const ch = await client.readChapter(leafId, 0, 80);
          if (nodeSeq === selectNodeSeqRef.current && gen === projectGenRef.current) {
            setActiveChapter(ch);
          }
        });
        const client = clientRef.current;
        if (!previewIt || !client) return;
        if (nodeSeq !== selectNodeSeqRef.current || gen !== projectGenRef.current) return;
        const reqSeq = ++previewReqSeqRef.current;
        try {
          const previewPages = MEMORY_PROFILE_LIMITS[memoryProfileRef.current].previewPages;
          const prev = await client.previewChapterSvg(
            volId,
            previewTargetId,
            isContainer ? 1 : previewPages,
            0,
            true,
          );
          if (
            reqSeq === previewReqSeqRef.current &&
            nodeSeq === selectNodeSeqRef.current &&
            gen === projectGenRef.current &&
            activeVolumeIdRef.current === volId
          ) {
            setChapterPreview(prev);
            setPreviewSpreadPage((prev.page_offset ?? 0) + 1);
          }
        } catch {
          // Keep current spread if preview fails (e.g. empty chapter or missing font).
        }
      });
    },
    [
      compiledPdfBytes,
      diagnostics,
      imposedOutput,
      volumeSettings,
      runAction,
      withBusy,
      pushToast,
      switchCanvasView,
      t,
    ],
  );

  const jumpToBlock = useCallback(
    async (nodeId: number, blockIndex: number) => {
      selectedNodeIdRef.current = nodeId;
      setSelectedNodeId(nodeId);
      switchCanvasView('edit');
      await runAction(async (client) => {
        setActiveChapter(await readChapterBlocks(client, nodeId, Math.max(80, blockIndex + 20)));
      });
      setFocusedBlock({ nodeId, blockIndex, token: Date.now() });
    },
    [runAction, switchCanvasView],
  );

  const loadMoreBlocks = useCallback(async () => {
    if (!activeChapter) return;
    await runAction(async (client) => {
      const next = await client.readChapter(
        activeChapter.node_id,
        activeChapter.blocks.length,
        80,
      );
      setActiveChapter((prev) =>
        prev && prev.node_id === next.node_id
          ? { ...next, blocks: [...prev.blocks, ...next.blocks] }
          : next,
      );
    });
  }, [activeChapter, runAction]);

  const refreshQuickPreview = useCallback(async (volId: number, nodeId: number | null) => {
    const client = clientRef.current;
    if (!client || isPdfRef.current) return;
    if (previewDebounceTimerRef.current !== null) {
      window.clearTimeout(previewDebounceTimerRef.current);
      previewDebounceTimerRef.current = null;
    }
    if (previewInFlightRef.current) {
      previewFollowUpRef.current = { volId, nodeId };
      return;
    }
    previewInFlightRef.current = true;
    let nextReq: { volId: number; nodeId: number | null } | null = { volId, nodeId };
    try {
      while (nextReq) {
        const current = nextReq;
        nextReq = null;
        const reqSeq = ++previewReqSeqRef.current;
        const gen = projectGenRef.current;
        try {
          const previewPages = MEMORY_PROFILE_LIMITS[memoryProfileRef.current].previewPages;
          const prev = await client.previewChapterSvg(
            current.volId,
            current.nodeId ?? undefined,
            previewPages,
            0,
            true,
          );
          if (reqSeq === previewReqSeqRef.current && gen === projectGenRef.current) {
            setChapterPreview(prev);
            const start = (prev.page_offset ?? 0) + 1;
            const end = start + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
            setPreviewSpreadPage((cur) => Math.max(start, Math.min(cur, end)));
          }
        } catch {
          // Keep settings applied even if selected node cannot preview yet.
        }
        if (previewFollowUpRef.current) {
          nextReq = previewFollowUpRef.current;
          previewFollowUpRef.current = null;
        }
      }
    } finally {
      previewInFlightRef.current = false;
    }
  }, []);

  const setPageDesignTarget = useCallback(
    (target: PageDesignTarget | null) => {
      const wasOpen = pageDesignTargetRef.current !== null;
      pageDesignTargetRef.current = target;
      setPageDesignTargetState(target);
      if (wasOpen && target === null && pendingPreviewRefreshRef.current) {
        pendingPreviewRefreshRef.current = false;
        void refreshQuickPreview(activeVolumeIdRef.current, selectedNodeIdRef.current);
      }
    },
    [refreshQuickPreview],
  );

  const jumpToPageChapter = useCallback(
    async (pageNumber: number) => {
      const special = diagnostics?.special_pages?.find((sp) => sp.page === pageNumber);
      if (special) {
        if (special.kind === 'title_page') {
          setPageDesignTarget({ kind: 'title_page' });
          return;
        }
        if (special.kind === 'divider_page' && special.node_id !== undefined) {
          setPageDesignTarget({
            kind: 'divider_page',
            nodeId: special.node_id,
            title: special.title,
          });
          return;
        }
        if (special.kind === 'end_page') {
          setPageDesignTarget({ kind: 'end_page' });
          return;
        }
      }
      const match = diagnostics?.chapters.find(
        (c) => pageNumber >= c.start_page && pageNumber <= c.end_page,
      );
      if (match) {
        await selectNode(match.node_id, true);
      }
    },
    [diagnostics, selectNode, setPageDesignTarget],
  );

  const scheduleQuickPreview = useCallback(
    (volId: number, nodeId: number | null, delayMs = 140) => {
      if (previewDebounceTimerRef.current !== null) {
        window.clearTimeout(previewDebounceTimerRef.current);
      }
      previewDebounceTimerRef.current = window.setTimeout(() => {
        previewDebounceTimerRef.current = null;
        void refreshQuickPreview(volId, nodeId);
      }, delayMs);
    },
    [refreshQuickPreview],
  );

  const loadPreviewWindow = useCallback(
    async (pageOffset: number, opts?: { maxPages?: number; targetSpreadPage?: number }) => {
      const client = clientRef.current;
      if (!client || isPdfRef.current) return;
      if (previewDebounceTimerRef.current !== null) {
        window.clearTimeout(previewDebounceTimerRef.current);
        previewDebounceTimerRef.current = null;
      }
      previewFollowUpRef.current = null;
      const reqSeq = ++previewReqSeqRef.current;
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;
      const nodeId = chapterPreview?.node_id ?? selectedNodeIdRef.current ?? undefined;
      const previewPages =
        opts?.maxPages ?? MEMORY_PROFILE_LIMITS[memoryProfileRef.current].previewPages;
      await withBusy(t('busy.preview'), async () => {
        await runAction(async (c) => {
          const prev = await c.previewChapterSvg(
            volId,
            nodeId,
            previewPages,
            Math.max(0, pageOffset),
            true,
          );
          if (
            reqSeq !== previewReqSeqRef.current ||
            gen !== projectGenRef.current ||
            activeVolumeIdRef.current !== volId
          ) {
            return;
          }
          setChapterPreview(prev);
          const start = (prev.page_offset ?? 0) + 1;
          const end = start + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
          const target = opts?.targetSpreadPage ?? start;
          setPreviewSpreadPage(Math.max(start, Math.min(target, end)));
        });
      });
    },
    [chapterPreview?.node_id, withBusy, runAction, t],
  );

  const invalidateCompiled = useCallback(
    async (
      refreshPreview = true,
      volId = activeVolumeIdRef.current,
      nodeId = selectedNodeIdRef.current,
    ) => {
      setCompileState('idle');
      diagnosticsRef.current = null;
      setDiagnostics(null);
      setCompiledPdfBytes(null);
      imposedOutputRef.current = null;
      setImposedOutput(null);
      if (!refreshPreview) return;
      await refreshQuickPreview(volId, nodeId);
    },
    [refreshQuickPreview],
  );

  const scheduleAutoImpose = useCallback(
    (volId: number, caliperMm: number, delayMs = 160) => {
      if (imposeTimerRef.current !== null) {
        window.clearTimeout(imposeTimerRef.current);
      }
      const seq = ++imposeSeqRef.current;
      imposeTimerRef.current = window.setTimeout(() => {
        imposeTimerRef.current = null;
        void (async () => {
          const c = clientRef.current;
          if (!c || seq !== imposeSeqRef.current) return;
          setCompileState('imposing');
          try {
            const imposed = await c.imposePdf(volId);
            if (seq !== imposeSeqRef.current || activeVolumeIdRef.current !== volId) return;
            if (memoryProfileRef.current === 'low_memory') {
              setCompiledPdfBytes(null);
            }
            imposedOutputRef.current = imposed;
            setImposedOutput(imposed);
            setActiveSheetIndex((idx) =>
              imposed.outputPdfPages
                ? Math.max(0, Math.min(imposed.outputPdfPages - 1, idx))
                : idx,
            );
            setDiagnostics((prev) => {
              if (!prev || !imposed.plan) return prev;
              const exactSpineMm =
                Math.round(((imposed.plan.padded_pages / 2) * caliperMm) * 10) / 10;
              return {
                ...prev,
                signature_plan: imposed.plan,
                estimated_spine_mm: exactSpineMm,
              };
            });
            setCompileState('ready');
          } catch (err) {
            if (seq !== imposeSeqRef.current) return;
            setCompileState('error');
            reportProblem(err instanceof Error ? err.message : String(err), null);
          }
        })();
      }, delayMs);
    },
    [reportProblem],
  );

  const setBookOptionsOpen = useCallback(
    (open: boolean) => {
      bookOptionsOpenRef.current = open;
      setBookOptionsOpenState(open);
      if (open) {
        setSawBookOptions(true);
      } else if (pendingPreviewRefreshRef.current) {
        pendingPreviewRefreshRef.current = false;
        void refreshQuickPreview(activeVolumeIdRef.current, selectedNodeIdRef.current);
      }
    },
    [refreshQuickPreview],
  );

  useEffect(() => {
    setBookOptionsOpenLatestRef.current = setBookOptionsOpen;
  }, [setBookOptionsOpen]);

  const setImposeOptionsOpen = useCallback(
    (open: boolean) => {
      imposeOptionsOpenRef.current = open;
      setImposeOptionsOpenState(open);
      if (!open && !signaturesDialogOpenRef.current) {
        if (pendingPreviewRefreshRef.current) {
          pendingPreviewRefreshRef.current = false;
          void refreshQuickPreview(activeVolumeIdRef.current, selectedNodeIdRef.current);
        }
        if (pendingReimposeRef.current) {
          pendingReimposeRef.current = false;
          if (imposedOutputRef.current !== null) {
            const caliper = volumeSettingsRef.current?.paper_caliper_mm ?? 0.105;
            scheduleAutoImpose(activeVolumeIdRef.current, caliper, 0);
          }
        }
      }
    },
    [refreshQuickPreview, scheduleAutoImpose],
  );

  const setSignaturesDialogOpen = useCallback(
    (open: boolean) => {
      signaturesDialogOpenRef.current = open;
      setSignaturesDialogOpenState(open);
      if (!open && !imposeOptionsOpenRef.current) {
        if (pendingReimposeRef.current) {
          pendingReimposeRef.current = false;
          if (imposedOutputRef.current !== null) {
            const caliper = volumeSettingsRef.current?.paper_caliper_mm ?? 0.105;
            scheduleAutoImpose(activeVolumeIdRef.current, caliper, 0);
          }
        }
      }
    },
    [scheduleAutoImpose],
  );

  /** Re-applies still-queued optimistic patches for `volId` on top of engine-confirmed settings. */
  const withQueuedOptimistic = useCallback(
    (volId: number, base: VolumeSettingsView): VolumeSettingsView => {
      let shown = base;
      const typo = typoPendingByVolRef.current.get(volId);
      if (typo) shown = applyOptimisticTypography(shown, typo.patch);
      const imp = impPendingByVolRef.current.get(volId);
      if (imp) shown = applyOptimisticImposition(shown, imp.patch);
      return shown;
    },
    [],
  );

  /** After a failed settings RPC, re-read the engine's truth (or restore the snapshot). */
  const rollbackVolumeSettings = useCallback(
    async (volId: number, snapshot: VolumeSettingsView | null, gen: number) => {
      const client = clientRef.current;
      let truth: VolumeSettingsView | null = null;
      if (client) {
        try {
          truth = await client.getVolumeSettings(volId);
        } catch {
          truth = null;
        }
      }
      if (projectGenRef.current !== gen || activeVolumeIdRef.current !== volId) return;
      const base = truth ?? snapshot;
      if (!base) return;
      const shown = withQueuedOptimistic(volId, base);
      volumeSettingsRef.current = shown;
      setVolumeSettings(shown);
    },
    [withQueuedOptimistic],
  );

  const updateTypography = useCallback(
    async (patch: TypographyPatch, autoPreview = true) => {
      // The patch belongs to the volume on screen now, even if the user switches before it flushes.
      const targetVolId = activeVolumeIdRef.current;
      const shownBefore = volumeSettingsRef.current;
      const queued = typoPendingByVolRef.current.get(targetVolId);
      typoPendingByVolRef.current.set(targetVolId, {
        patch: queued ? mergeTypographyPatch(queued.patch, patch) : patch,
        autoPreview: (queued?.autoPreview ?? false) || autoPreview,
        snapshot: queued
          ? queued.snapshot
          : shownBefore?.volume_id === targetVolId
            ? shownBefore
            : null,
      });

      // 1. Immediate optimistic UI update so rapid toggles & steppers never lag or snap back.
      if (shownBefore && shownBefore.volume_id === targetVolId) {
        const optimistic = applyOptimisticTypography(shownBefore, patch);
        volumeSettingsRef.current = optimistic;
        setVolumeSettings(optimistic);
      }

      // 2. Single-flight engine queue: whoever is already flushing picks this patch up.
      if (typoInFlightRef.current) {
        return new Promise<void>((resolve) => {
          typoWaitersRef.current.push(resolve);
        });
      }

      typoInFlightRef.current = true;
      const startGen = projectGenRef.current;
      const confirmed = new Map<number, VolumeSettingsView>();
      try {
        while (typoPendingByVolRef.current.size > 0) {
          if (projectGenRef.current !== startGen) {
            typoPendingByVolRef.current.clear();
            break;
          }
          const [volId, entry] = typoPendingByVolRef.current.entries().next().value as [
            number,
            PendingTypography,
          ];
          typoPendingByVolRef.current.delete(volId);

          const ok = await runAction(async (client) => {
            const updated = await client.setTypography(volId, entry.patch);
            if (projectGenRef.current !== startGen) return true;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            if (activeVolumeIdRef.current === volId) {
              const shown = withQueuedOptimistic(volId, updated);
              volumeSettingsRef.current = shown;
              setVolumeSettings(shown);
            }
            // The engine pushes no undo step for a no-op patch, so neither do we.
            if (prior && !typographyStateDiffers(prior, updated)) return true;

            const needsInspect =
              !prior ||
              typographyNeedsStructureInspect(entry.patch) ||
              (structureRef.current?.undo_depth ?? 0) === 0;
            if (needsInspect) {
              const report = await client.inspectStructure(0, treeLimitRef.current);
              if (projectGenRef.current !== startGen) return true;
              structureRef.current = report;
              setStructure(report);
              scheduleDraftSnapshot(report.title, report.asset_bytes);
            } else if (structureRef.current) {
              const curStruct = structureRef.current;
              const next = {
                ...curStruct,
                undo_depth: Math.min(ENGINE_MAX_UNDO_DEPTH, curStruct.undo_depth + 1),
                redo_depth: 0,
              };
              structureRef.current = next;
              setStructure(next);
              scheduleDraftSnapshot(curStruct.title, curStruct.asset_bytes);
            }
            markUnsaved();

            // Compiled output and the preview on screen belong to the active volume only.
            if (activeVolumeIdRef.current !== volId) return true;
            setCompileState('idle');
            diagnosticsRef.current = null;
            setDiagnostics(null);
            setCompiledPdfBytes(null);
            imposedOutputRef.current = null;
            setImposedOutput(null);

            if (bookOptionsOpenRef.current || pageDesignTargetRef.current !== null) {
              // Keep the background canvas calm while editing inside Book Options / Page Design; flush once on close.
              pendingPreviewRefreshRef.current = true;
            } else if (entry.autoPreview && !typoPendingByVolRef.current.has(volId)) {
              scheduleQuickPreview(volId, selectedNodeIdRef.current, 140);
            }
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, entry.snapshot, startGen);
          }
        }
      } finally {
        typoInFlightRef.current = false;
        const waiters = typoWaitersRef.current.splice(0);
        for (const w of waiters) w();
      }
    },
    [
      runAction,
      markUnsaved,
      scheduleDraftSnapshot,
      scheduleQuickPreview,
      withQueuedOptimistic,
      rollbackVolumeSettings,
    ],
  );

  const updateImposition = useCallback(
    async (patch: ImpositionPatch) => {
      const targetVolId = activeVolumeIdRef.current;
      const shownBefore = volumeSettingsRef.current;
      const queued = impPendingByVolRef.current.get(targetVolId);
      impPendingByVolRef.current.set(targetVolId, {
        patch: queued ? mergeImpositionPatch(queued.patch, patch) : patch,
        snapshot: queued
          ? queued.snapshot
          : shownBefore?.volume_id === targetVolId
            ? shownBefore
            : null,
      });

      // 1. Immediate optimistic UI state so switches & steppers feel instant.
      if (shownBefore && shownBefore.volume_id === targetVolId) {
        const optimistic = applyOptimisticImposition(shownBefore, patch);
        volumeSettingsRef.current = optimistic;
        setVolumeSettings(optimistic);
      }

      // 2. Single-flight engine queue.
      if (impInFlightRef.current) {
        return new Promise<void>((resolve) => {
          impWaitersRef.current.push(resolve);
        });
      }

      impInFlightRef.current = true;
      const startGen = projectGenRef.current;
      const confirmed = new Map<number, VolumeSettingsView>();
      try {
        while (impPendingByVolRef.current.size > 0) {
          if (projectGenRef.current !== startGen) {
            impPendingByVolRef.current.clear();
            break;
          }
          const [volId, entry] = impPendingByVolRef.current.entries().next().value as [
            number,
            PendingImposition,
          ];
          impPendingByVolRef.current.delete(volId);
          const nextPatch = entry.patch;

          const ok = await runAction(async (client) => {
            const updated = await client.setImposition(volId, nextPatch);
            if (projectGenRef.current !== startGen) return true;
            const prior = confirmed.get(volId) ?? entry.snapshot;
            confirmed.set(volId, updated);

            if (activeVolumeIdRef.current === volId) {
              const shown = withQueuedOptimistic(volId, updated);
              volumeSettingsRef.current = shown;
              setVolumeSettings(shown);
            }
            if (prior && !impositionStateDiffers(prior, updated)) return true;

            const report = await client.inspectStructure(0, treeLimitRef.current);
            if (projectGenRef.current !== startGen) return true;
            structureRef.current = report;
            setStructure(report);
            markUnsaved();
            scheduleDraftSnapshot(report.title, report.asset_bytes);

            if (activeVolumeIdRef.current !== volId) return true;
            const modalDeferred =
              imposeOptionsOpenRef.current || signaturesDialogOpenRef.current;

            if (nextPatch.page_direction !== undefined && report.source_kind !== 'pdf') {
              if (modalDeferred) {
                pendingPreviewRefreshRef.current = true;
                await invalidateCompiled(false, volId, selectedNodeIdRef.current);
              } else {
                await invalidateCompiled(true, volId, selectedNodeIdRef.current);
              }
              return true;
            }

            // Keep diagnostics signature_plan synced so the Signatures Map, preview and Status Bar
            // update live without a background re-impose. The engine replans the compiled book
            // from its real page count; the word-count estimate is never a stand-in for it.
            // Its warnings come along so page-range / custom-signature warnings never go stale.
            const compiledPlan = updated.compiled_signature_plan;
            if (compiledPlan) {
              const compiledSpine = updated.compiled_spine_mm;
              const compiledWarnings = updated.compiled_warnings;
              const compiledStructuredWarnings = updated.compiled_structured_warnings;
              setDiagnostics((prev) =>
                prev
                  ? {
                      ...prev,
                      signature_plan: compiledPlan,
                      estimated_spine_mm: compiledSpine ?? prev.estimated_spine_mm,
                      warnings: compiledWarnings ?? prev.warnings,
                      structured_warnings: compiledStructuredWarnings ?? prev.structured_warnings,
                    }
                  : prev,
              );
            }

            // Paper caliper only moves the spine estimate; the imposed sheets stay valid.
            if (isCaliperOnlyPatch(nextPatch)) return true;

            // Re-impose only sheets that exist; before the first explicit impose the Sheets view
            // keeps showing its "Impose onto printer sheets" card.
            const shouldAutoImpose = imposedOutputRef.current !== null;
            if (!shouldAutoImpose) {
              imposedOutputRef.current = null;
              setImposedOutput(null);
              return true;
            }

            if (modalDeferred) {
              // Keep the background sheet calm while tweaking options in Impose Options or Signatures Map; re-impose once on close.
              pendingReimposeRef.current = true;
              return true;
            }

            if (!impPendingByVolRef.current.has(volId)) {
              scheduleAutoImpose(volId, updated.paper_caliper_mm, 160);
            }
            return true;
          });
          if (ok === null) {
            await rollbackVolumeSettings(volId, entry.snapshot, startGen);
          }
        }
      } finally {
        impInFlightRef.current = false;
        const waiters = impWaitersRef.current.splice(0);
        for (const w of waiters) w();
      }
    },
    [
      runAction,
      markUnsaved,
      scheduleDraftSnapshot,
      invalidateCompiled,
      scheduleAutoImpose,
      withQueuedOptimistic,
      rollbackVolumeSettings,
    ],
  );

  /** True while the volume and project captured at `start` are still the ones on screen. */
  const isStillActive = useCallback(
    (gen: number, volId: number) =>
      projectGenRef.current === gen && activeVolumeIdRef.current === volId,
    [],
  );

  const compileActiveVolume = useCallback(async () => {
    // Compile what the user sees: let queued Typeset / Impose patches reach the engine first.
    await waitForPendingPatches();
    const gen = projectGenRef.current;
    const volId = activeVolumeIdRef.current;
    setCompileState('compiling');
    const res = await runAction(async (client) => {
      const out = await client.compileBook(volId);
      if (!isStillActive(gen, volId)) return null;
      diagnosticsRef.current = out.diagnostics;
      setDiagnostics(out.diagnostics);
      setCompiledPdfBytes(out.pdfBytes);
      imposedOutputRef.current = null;
      setImposedOutput(null);
      setCompileState('ready');
      setActiveSpreadPage(1);
      pushToast(
        'ok',
        tp('toast.compiled', out.diagnostics.signature_plan.total_sheets, {
          id: volId,
          pages: out.diagnostics.total_pages,
        }),
      );
      return out.diagnostics;
    }, t('busy.compile', { id: volId }));
    if (!res && isStillActive(gen, volId)) setCompileState('error');
    return res;
  }, [waitForPendingPatches, isStillActive, runAction, pushToast, t, tp]);

  const imposeActiveVolume = useCallback(
    async (download = false) => {
      await waitForPendingPatches();
      // An explicit impose supersedes any debounced auto-impose (including one the flushed
      // patches just scheduled).
      if (imposeTimerRef.current !== null) {
        window.clearTimeout(imposeTimerRef.current);
        imposeTimerRef.current = null;
      }
      const impSeq = ++imposeSeqRef.current;
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;
      const current = () => isStillActive(gen, volId) && impSeq === imposeSeqRef.current;
      setCompileState('imposing');
      const res = await runAction(async (client) => {
        if (!diagnosticsRef.current) {
          const compiled = await client.compileBook(volId);
          if (!current()) return null;
          diagnosticsRef.current = compiled.diagnostics;
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
        }
        const imposed = await client.imposePdf(volId);
        if (!current()) return null;
        if (memoryProfileRef.current === 'low_memory') {
          // Drop the reading PDF from React/pdf.js while viewing imposed sheets to halve JS RAM.
          setCompiledPdfBytes(null);
        }
        imposedOutputRef.current = imposed;
        setImposedOutput(imposed);
        const settings = volumeSettingsRef.current;
        if (imposed.plan) {
          const caliper = settings?.paper_caliper_mm ?? 0.105;
          const exactSpineMm =
            Math.round(((imposed.plan.padded_pages / 2) * caliper) * 10) / 10;
          setDiagnostics((prev) =>
            prev
              ? {
                  ...prev,
                  signature_plan: imposed.plan!,
                  estimated_spine_mm: exactSpineMm,
                }
              : prev,
          );
        }
        setCompileState('ready');
        setActiveSheetIndex(0);
        // Switch to Sheets when requested directly (download or while still on the Impose tab / PDF),
        // without yanking the user back if they switched away to Typeset or Edit mid-impose.
        if (download && ribbonTabRef.current !== 'impose') {
          // A direct download shows the Sheets it produced: move the ribbon tab with the view.
          switchCanvasView('imposed');
        } else if (ribbonTabRef.current === 'impose' || canvasViewRef.current === 'imposed' || isPdfRef.current) {
          setCanvasView('imposed');
        }
        if (download) {
          const fname = slugFile(
            settings?.title ?? structureRef.current?.title ?? 'book',
            imposedFilenameSuffix(volId, settings?.imposition),
          );
          triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
          pushToast('ok', `Downloaded ${fname}`);
        }
        return imposed;
      }, t('busy.impose', { id: volId }));
      if (!res && current()) setCompileState('error');
      return res;
    },
    [waitForPendingPatches, isStillActive, runAction, pushToast, setCanvasView, switchCanvasView, t],
  );

  const downloadSignaturePdf = useCallback(
    async (signatureIndex: number) => {
      await waitForPendingPatches();
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;
      await runAction(async (client) => {
        if (!diagnosticsRef.current) {
          const compiled = await client.compileBook(volId);
          if (!isStillActive(gen, volId)) return;
          diagnosticsRef.current = compiled.diagnostics;
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
        }
        const imposed = await client.imposePdf(volId, signatureIndex);
        if (!isStillActive(gen, volId)) return;
        const fname = slugFile(
          volumeSettingsRef.current?.title ?? structureRef.current?.title ?? 'book',
          `vol${volId}-sig${signatureIndex}.pdf`,
        );
        triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
        pushToast('ok', `Downloaded Signature ${signatureIndex} (${fname})`);
      }, t('busy.imposeSig', { sig: signatureIndex }));
    },
    [waitForPendingPatches, isStillActive, runAction, pushToast, t],
  );

  const downloadAllSignaturesZip = useCallback(async () => {
    await waitForPendingPatches();
    const gen = projectGenRef.current;
    const volId = activeVolumeIdRef.current;
    await runAction(async (client) => {
      if (!diagnosticsRef.current) {
        const compiled = await client.compileBook(volId);
        if (!isStillActive(gen, volId)) return;
        diagnosticsRef.current = compiled.diagnostics;
        setDiagnostics(compiled.diagnostics);
        setCompiledPdfBytes(compiled.pdfBytes);
      }
      const zipBytes = await client.exportAllSignaturesZip(volId);
      if (!isStillActive(gen, volId)) return;
      const fname = slugFile(
        volumeSettingsRef.current?.title ?? structureRef.current?.title ?? 'book',
        `vol${volId}-signatures.zip`,
      );
      triggerDownload(zipBytes, fname, 'application/zip');
      pushToast('ok', `Downloaded all signatures (${fname})`);
    }, t('busy.imposeZip', { id: activeVolumeIdRef.current }));
  }, [waitForPendingPatches, isStillActive, runAction, pushToast, t]);

  const downloadTestPrint = useCallback(
    async (opts: { page: number; imposedSheet: boolean; nodeId?: number }) => {
      // Test-print what the user sees: queued Typeset / Impose patches reach the engine first.
      await waitForPendingPatches();
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;
      await runAction(async (client) => {
        const pdfBytes = await client.exportTestPrintPdf(volId, opts);
        if (!isStillActive(gen, volId)) return;
        const kindTag = opts.imposedSheet ? 'test-sheet' : 'test-page';
        const fname = slugFile(
          volumeSettingsRef.current?.title ?? structureRef.current?.title ?? 'book',
          `vol${volId}-${kindTag}-p${Math.max(1, opts.page)}.pdf`,
        );
        triggerDownload(pdfBytes, fname, 'application/pdf');
        pushToast('ok', `Downloaded test print (${fname})`);
      }, t('busy.testPrint'));
    },
    [waitForPendingPatches, isStillActive, runAction, pushToast, t],
  );

  const downloadReadingPdf = useCallback(async () => {
    if (isPdfRef.current) return;
    await waitForPendingPatches();
    const gen = projectGenRef.current;
    const volId = activeVolumeIdRef.current;
    // Compiled bytes in state are cleared on every settings change, so non-null bytes are current.
    let bytes = compiledPdfBytes;
    if (!bytes) {
      setCompileState('compiling');
      const compiled = await runAction(async (client) => {
        const out = await client.compileBook(volId);
        if (!isStillActive(gen, volId)) return null;
        diagnosticsRef.current = out.diagnostics;
        setDiagnostics(out.diagnostics);
        setCompiledPdfBytes(out.pdfBytes);
        imposedOutputRef.current = null;
        setImposedOutput(null);
        setCompileState('ready');
        return out;
      }, t('busy.compile', { id: volId }));
      if (!compiled) {
        if (isStillActive(gen, volId)) setCompileState('error');
        return;
      }
      bytes = compiled.pdfBytes;
    }
    if (!isStillActive(gen, volId)) return;
    const fname = slugFile(
      volumeSettingsRef.current?.title ?? structureRef.current?.title ?? 'book',
      `vol${volId}-reading.pdf`,
    );
    triggerDownload(bytes, fname, 'application/pdf');
    pushToast('ok', `Downloaded ${fname}`);
  }, [compiledPdfBytes, waitForPendingPatches, isStillActive, runAction, pushToast, t]);

  const downloadCalibrationSheet = useCallback(async () => {
    await runAction(async (client) => {
      const bytes = await client.calibrationSheetPdf(structure ? activeVolumeId : undefined);
      const sheetTag = sheetSizeSlug(volumeSettings?.imposition);
      const fname = `quire-calibration-${sheetTag}.pdf`;
      triggerDownload(bytes, fname, 'application/pdf');
      pushToast('ok', `Downloaded ${fname}`);
    });
  }, [activeVolumeId, structure, volumeSettings?.imposition, runAction, pushToast]);

  const editBlock = useCallback(
    async (nodeId: number, blockIndex: number, text: string) => {
      return runAction(async (client) => {
        const gen = projectGenRef.current;
        const res = await client.editBlock(nodeId, blockIndex, text);
        if (gen !== projectGenRef.current) return res;
        const ch = await readChapterBlocks(
          client,
          nodeId,
          Math.max(80, activeChapterRef.current?.blocks.length ?? 80),
        );
        if (gen !== projectGenRef.current) return res;
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        if (gen !== projectGenRef.current) return res;
        await invalidateCompiled(true, activeVolumeIdRef.current, nodeId);
        if (res.warnings && res.warnings.length > 0) {
          pushToast('warn', res.warnings[0]);
        }
        return res;
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const deleteBlock = useCallback(
    async (nodeId: number, blockIndex: number) => {
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        await client.deleteBlock(nodeId, blockIndex);
        if (gen !== projectGenRef.current) return;
        clearTextDrafts();
        const ch = await readChapterBlocks(
          client,
          nodeId,
          Math.max(80, activeChapterRef.current?.blocks.length ?? 80),
        );
        if (gen !== projectGenRef.current) return;
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        if (gen !== projectGenRef.current) return;
        await invalidateCompiled(true, activeVolumeIdRef.current, nodeId);
      });
    },
    [clearTextDrafts, refreshStructureAndSettings, invalidateCompiled, runAction],
  );

  const deleteBlocks = useCallback(
    async (nodeId: number, indices: number[]) => {
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        const n = await client.deleteBlocks(nodeId, indices);
        if (gen !== projectGenRef.current) return;
        clearTextDrafts();
        const ch = await readChapterBlocks(
          client,
          nodeId,
          Math.max(80, activeChapterRef.current?.blocks.length ?? 80),
        );
        if (gen !== projectGenRef.current) return;
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        if (gen !== projectGenRef.current) return;
        await invalidateCompiled(true, activeVolumeIdRef.current, nodeId);
        pushToast('ok', `Deleted ${n} block(s)`);
      });
    },
    [clearTextDrafts, refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  // After a text-wide edit, re-read every block the Text view has loaded (not only the first
  // page), so the paragraphs on screen show the new text.
  const refreshLoadedChapter = useCallback(async (client: QuireClient) => {
    const loaded = activeChapterRef.current;
    const nodeId = selectedNodeIdRef.current;
    if (loaded) {
      setActiveChapter(
        await readChapterBlocks(client, loaded.node_id, Math.max(80, loaded.blocks.length)),
      );
    } else if (nodeId !== null) {
      setActiveChapter(await client.readChapter(nodeId, 0, 80));
    }
  }, []);

  const replaceText = useCallback(
    async (opts: ReplaceTextOptions) => {
      return runAction(async (client) => {
        const report = await client.replaceText(opts);
        if (opts.dryRun) {
          setDryRunSummary(
            `replace_text dry-run: ${report.replacements} replacement(s) across ${report.affected_nodes.length} chapter(s)`,
          );
        } else if (report.replacements > 0) {
          setDryRunSummary(null);
          await refreshStructureAndSettings();
          await refreshLoadedChapter(client);
          await invalidateCompiled(true, activeVolumeId, selectedNodeIdRef.current);
          pushToast('ok', `Replaced ${report.replacements} occurrence(s)`);
        }
        return report;
      }, opts.dryRun ? undefined : t('busy.replace'));
    },
    [activeVolumeId, refreshStructureAndSettings, refreshLoadedChapter, invalidateCompiled, runAction, pushToast, t],
  );

  const applySmartTypography = useCallback(
    async (opts: SmartTypographyOptions) => {
      return runAction(async (client) => {
        const report = await client.applySmartTypography(opts);
        if (opts.dryRun) {
          setDryRunSummary(
            `smart_typography dry-run: ${report.blocks_modified} block(s), ${report.titles_modified} title(s)`,
          );
        } else if (report.blocks_modified > 0 || report.titles_modified > 0) {
          setDryRunSummary(null);
          // Any real pass counts for the tour, whether it covered the book or one chapter.
          setSmartTypographyCount((n) => n + 1);
          await refreshStructureAndSettings();
          await refreshLoadedChapter(client);
          await invalidateCompiled(true, activeVolumeId, selectedNodeIdRef.current);
          pushToast(
            'ok',
            `Smart typography updated ${report.blocks_modified} block(s) and ${report.titles_modified} title(s)`,
          );
        }
        return report;
      }, opts.dryRun ? undefined : t('busy.smartTypography'));
    },
    [activeVolumeId, refreshStructureAndSettings, refreshLoadedChapter, invalidateCompiled, runAction, pushToast, t],
  );

  const runHistoryStep = useCallback(
    (direction: 'undo' | 'redo'): Promise<void> => {
      // Serialize Ctrl+Z / Ctrl+Y: a press made while a step is in flight runs once that step
      // settles, so a quick Undo-then-Redo is never dropped. Presses from an earlier book are skipped.
      const queuedGen = projectGenRef.current;
      const step = async () => {
        if (!structureRef.current || queuedGen !== projectGenRef.current) return;
        // Let every queued settings patch reach the engine first, so each one owns its undo step
        // and this press reverts the latest edit. Then drop the timers those patches scheduled
        // against the pre-undo state.
        await waitForPendingPatches();
        if (queuedGen !== projectGenRef.current) return;
        if (imposeTimerRef.current !== null) {
          window.clearTimeout(imposeTimerRef.current);
          imposeTimerRef.current = null;
        }
        if (previewDebounceTimerRef.current !== null) {
          window.clearTimeout(previewDebounceTimerRef.current);
          previewDebounceTimerRef.current = null;
        }
        imposeSeqRef.current += 1;
        previewFollowUpRef.current = null;
        pendingReimposeRef.current = false;

        const gen = projectGenRef.current;
        const pdfImpose = { seq: null as number | null, volId: 0 };
        const done = await runAction(async (client) => {
          const actionName =
            direction === 'undo'
              ? (await client.undo()).reverted_action
              : (await client.redo()).reapplied_action;
          if (gen !== projectGenRef.current) return;
          clearTextDrafts();
          const refreshed = await refreshStructureAndSettings(
            activeVolumeIdRef.current,
            treeLimitRef.current,
            { fromHistory: true },
          );
          if (!refreshed || gen !== projectGenRef.current) return;
          const volId = refreshed.volumeId;
          const nodeId = refreshed.selectedNodeId;
          if (isPdfRef.current) {
            const impSeq = ++imposeSeqRef.current;
            const compiled = await client.compileBook(volId);
            if (gen !== projectGenRef.current || activeVolumeIdRef.current !== volId) return;
            diagnosticsRef.current = compiled.diagnostics;
            setDiagnostics(compiled.diagnostics);
            setCompiledPdfBytes(compiled.pdfBytes);
            if (canvasViewRef.current === 'imposed' || imposedOutputRef.current !== null) {
              setCompileState('imposing');
              pdfImpose.seq = impSeq;
              pdfImpose.volId = volId;
              const imposed = await client.imposePdf(volId);
              if (
                gen !== projectGenRef.current ||
                impSeq !== imposeSeqRef.current ||
                activeVolumeIdRef.current !== volId
              ) {
                return;
              }
              if (memoryProfileRef.current === 'low_memory') {
                setCompiledPdfBytes(null);
              }
              imposedOutputRef.current = imposed;
              setImposedOutput(imposed);
              setActiveSheetIndex((idx) =>
                imposed.outputPdfPages ? Math.max(0, Math.min(imposed.outputPdfPages - 1, idx)) : idx,
              );
              setCompileState('ready');
            } else {
              imposedOutputRef.current = null;
              setImposedOutput(null);
            }
          } else {
            const leafId =
              nodeId === null ? null : (firstLeafIdOf(refreshed.report.tree, nodeId) ?? nodeId);
            if (leafId !== null) {
              try {
                const ch = await client.readChapter(leafId, 0, 80);
                if (gen === projectGenRef.current) setActiveChapter(ch);
              } catch {
                if (gen === projectGenRef.current) setActiveChapter(null);
              }
            } else {
              setActiveChapter(null);
            }
            if (gen !== projectGenRef.current) return;
            await invalidateCompiled(true, volId, nodeId);
          }
          pushToast(
            'neutral',
            `${direction === 'undo' ? 'Undid' : 'Redid'} ${actionName.replace(/_/g, ' ')}`,
          );
          return true;
        });
        // A failed PDF re-impose must not leave the Sheets card spinning on 'imposing'.
        if (
          done === null &&
          pdfImpose.seq !== null &&
          gen === projectGenRef.current &&
          pdfImpose.seq === imposeSeqRef.current &&
          activeVolumeIdRef.current === pdfImpose.volId
        ) {
          setCompileState('error');
        }
      };
      const next = historyChainRef.current.then(step, step);
      historyChainRef.current = next.catch(() => undefined);
      return next;
    },
    [
      waitForPendingPatches,
      clearTextDrafts,
      refreshStructureAndSettings,
      invalidateCompiled,
      runAction,
      pushToast,
    ],
  );

  const undo = useCallback(() => runHistoryStep('undo'), [runHistoryStep]);
  const redo = useCallback(() => runHistoryStep('redo'), [runHistoryStep]);

  const autoSplitVolumes = useCallback(
    async (opts: {
      targetPages: number;
      titlePrefix?: string;
      subtitlePattern?: string;
      respectContainers: boolean;
    }) => {
      // One backend call, one undo slot: the literary tree is never regrouped from here.
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        const vols = await client.autoSplitVolumes(opts);
        if (gen !== projectGenRef.current) return;
        const refreshed = await refreshStructureAndSettings(vols[0]?.volume_id ?? 1);
        if (!refreshed) return;
        await invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
        pushToast('ok', tp('toast.autoSplit', vols.length));
      }, t('busy.autoSplit'));
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast, t, tp],
  );

  const setPhysicalSplits = useCallback(
    async (specs: PhysicalSplitSpec[]) => {
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        const vols = await client.setPhysicalSplits(specs);
        if (gen !== projectGenRef.current) return;
        const refreshed = await refreshStructureAndSettings(vols[0]?.volume_id ?? 1);
        if (!refreshed) return;
        await invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
        pushToast('ok', tp('toast.booksUpdated', vols.length));
      }, t('busy.splits'));
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast, t, tp],
  );

  const organizeGroup = useCallback(
    async (
      kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
      title: string,
      memberIds: number[],
    ) => {
      await runAction(async (client) => {
        const createdId = await client.organizeLiteraryGroup(kind, title, memberIds);
        await refreshStructureAndSettings();
        selectedNodeIdRef.current = createdId;
        setSelectedNodeId(createdId);
        setLastGroupedNode({ id: createdId, token: Date.now() });
        await invalidateCompiled(false);
        pushToast('ok', `Grouped ${memberIds.length} nodes into "${title}"`);
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const ungroupLiterary = useCallback(
    async (containerId: number) => {
      await runAction(async (client) => {
        // Resolve where the selection lands before the container disappears from the tree.
        const before = structureRef.current;
        const container = before ? findNodeSummary(before.tree, containerId) : null;
        const fallbackId =
          container?.children[0]?.id ??
          (before ? firstLeafIdOf(before.tree, containerId) : null);
        await client.ungroupLiterary(containerId);
        if (selectedNodeIdRef.current === containerId) {
          selectedNodeIdRef.current = fallbackId;
          setSelectedNodeId(fallbackId);
        }
        const refreshed = await refreshStructureAndSettings();
        if (!refreshed) return;
        await invalidateCompiled(false);
        pushToast('ok', 'Ungrouped container');
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const updateNode = useCallback(
    async (nodeId: number, title?: string, kind?: NodeKind) => {
      await runAction(async (client) => {
        await client.updateNode(nodeId, title, kind);
        setRenamedNodeCount((n) => n + 1);
        const refreshed = await refreshStructureAndSettings();
        if (!refreshed) return;
        // Text view shows a leaf chapter; re-read it only when that is what was renamed.
        const node = findNodeSummary(refreshed.report.tree, nodeId);
        const isLeaf = Boolean(node && (node.block_count > 0 || node.children.length === 0));
        if (isLeaf && selectedNodeIdRef.current === nodeId) {
          const ch = await client.readChapter(nodeId, 0, 80);
          if (selectedNodeIdRef.current === nodeId) setActiveChapter(ch);
        }
        await invalidateCompiled(true, refreshed.volumeId, nodeId);
        pushToast('ok', 'Updated literary node');
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const setImagesModalOpen = useCallback(
    (open: boolean, focusAssetId?: string | null) => {
      imagesModalOpenRef.current = open;
      setImagesModalOpenState(open);
      if (focusAssetId !== undefined) {
        setSelectedImageAssetId(focusAssetId);
      }
      if (!open) {
        if (pendingPreviewRefreshRef.current) {
          pendingPreviewRefreshRef.current = false;
          void refreshQuickPreview(activeVolumeIdRef.current, selectedNodeIdRef.current);
        }
        return;
      }
      const client = clientRef.current;
      if (!client) return;
      client.inspectImages(activeVolumeId).then(setImages, () => {
        // Keep the last known list if the engine cannot re-read it.
      });
    },
    [activeVolumeId, refreshQuickPreview],
  );

  const configureImage = useCallback(
    async (assetId: string, patch: ImageSpecPatch) => {
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        const volId = activeVolumeIdRef.current;
        await client.configureImage(assetId, patch);
        if (gen !== projectGenRef.current) return;
        const [imgs, struct] = await Promise.all([
          client.inspectImages(volId),
          client.inspectStructure(0, treeLimitRef.current),
        ]);
        if (gen !== projectGenRef.current) return;
        setImages(imgs);
        structureRef.current = struct;
        setStructure(struct);
        markUnsaved();
        if (imagesModalOpenRef.current) {
          pendingPreviewRefreshRef.current = true;
          await invalidateCompiled(false, volId, selectedNodeIdRef.current);
        } else {
          await invalidateCompiled(true, volId, selectedNodeIdRef.current);
        }
        scheduleDraftSnapshot(struct.title, struct.asset_bytes);
      });
    },
    [markUnsaved, invalidateCompiled, runAction, scheduleDraftSnapshot],
  );

  const nudgeTrailingPages = useCallback(
    async (opts: { maxLeadingDeltaPt: number; maxTrackingEm: number; dryRun: boolean }) => {
      await waitForPendingPatches();
      const gen = projectGenRef.current;
      const volId = activeVolumeIdRef.current;
      return runAction(async (client) => {
        const report = await client.nudgeTrailingPages({ volumeId: volId, ...opts });
        if (gen !== projectGenRef.current) return report;
        if (opts.dryRun) {
          setDryRunSummary(
            `nudge dry-run: pages ${report.before_pages} -> ${report.after_pages}, short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
          );
        } else {
          setDryRunSummary(null);
          const compiled = await client.compileBook(volId);
          const settings = await client.getVolumeSettings(volId);
          const struct = await client.inspectStructure(0, treeLimitRef.current);
          if (gen !== projectGenRef.current) return report;
          structureRef.current = struct;
          setStructure(struct);
          markUnsaved();
          scheduleDraftSnapshot(struct.title, struct.asset_bytes);
          if (activeVolumeIdRef.current === volId) {
            diagnosticsRef.current = compiled.diagnostics;
            setDiagnostics(compiled.diagnostics);
            setCompiledPdfBytes(compiled.pdfBytes);
            imposedOutputRef.current = null;
            setImposedOutput(null);
            setCompileState('ready');
            volumeSettingsRef.current = settings;
            setVolumeSettings(settings);
          }
          pushToast(
            'ok',
            `Nudge: short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
          );
        }
        return report;
      }, opts.dryRun ? t('busy.nudgePreview') : t('busy.nudge'));
    },
    [waitForPendingPatches, runAction, markUnsaved, scheduleDraftSnapshot, pushToast, t],
  );

  const refreshAssets = useCallback(async () => {
    await runAction(async (client) => {
      setLocalAssets(await client.listLocalAssets());
    });
  }, [runAction]);

  const registerUserFont = useCallback(
    async (file: File, overwrite = true) => {
      await runAction(async (client) => {
        const gen = projectGenRef.current;
        const bytes = new Uint8Array(await file.arrayBuffer());
        await client.registerUserFont(file.name, bytes, overwrite);
        setLocalAssets(await client.listLocalAssets());
        if (structureRef.current && gen === projectGenRef.current) {
          const updated = await client.inspectStructure(0, treeLimitRef.current);
          if (gen === projectGenRef.current) {
            structureRef.current = updated;
            setStructure(updated);
          }
        }
        pushToast('ok', `${overwrite ? 'Replaced' : 'Added'} font "${file.name}"`);
      });
    },
    [runAction, pushToast],
  );

  const registerCraftAsset = useCallback(
    async (
      category: 'initials' | 'ornaments' | 'pages',
      assetId: string,
      file: File,
      overwrite = true,
    ) => {
      await runAction(async (client) => {
        const bytes = new Uint8Array(await file.arrayBuffer());
        await client.registerCraftAsset(category, assetId, file.name, bytes, overwrite);
        setLocalAssets(await client.listLocalAssets());
        pushToast(
          'ok',
          `${overwrite ? 'Replaced' : 'Registered'} ${category} asset "${assetId}"`,
        );
      });
    },
    [runAction, pushToast],
  );

  const registerCraftAssetsBatch = useCallback(
    async (
      category: 'initials' | 'ornaments' | 'pages',
      items: Array<{ assetId: string; file: File }>,
      overwrite = true,
    ): Promise<string[]> => {
      const uploaded: string[] = [];
      const failed: string[] = [];
      await runAction(async (client) => {
        for (const item of items) {
          try {
            const bytes = new Uint8Array(await item.file.arrayBuffer());
            await client.registerCraftAsset(
              category,
              item.assetId,
              item.file.name,
              bytes,
              overwrite,
            );
            uploaded.push(item.assetId);
          } catch {
            failed.push(item.file.name);
          }
        }
        setLocalAssets(await client.listLocalAssets());
        if (uploaded.length > 0) {
          pushToast(
            'ok',
            `${overwrite ? 'Updated' : 'Registered'} ${uploaded.length} ${category} asset(s)${failed.length > 0 ? ` (${failed.length} failed)` : ''}`,
          );
        } else if (failed.length > 0) {
          pushToast('danger', `Failed to register ${failed.length} file(s): ${failed.slice(0, 3).join(', ')}`);
        }
      });
      return uploaded;
    },
    [runAction, pushToast],
  );

  const removeLocalAsset = useCallback(
    async (category: 'fonts' | 'initials' | 'ornaments' | 'pages', assetId: string) => {
      await runAction(async (client) => {
        if (!client.removeLocalAsset) return;
        await client.removeLocalAsset(category, assetId);
        setLocalAssets(await client.listLocalAssets());
        pushToast('neutral', `Removed "${assetId}"`);
      });
    },
    [runAction, pushToast],
  );

  const saveCustomThemeCss = useCallback(
    async (cssText: string): Promise<boolean> => {
      const res = await runAction(async (client) => {
        if (!client.saveCustomThemeCss) return false;
        const info = await client.saveCustomThemeCss(cssText);
        setRuntime((prev) =>
          prev
            ? {
                ...prev,
                customThemeCssPresent: info.custom_theme_css_present,
                customThemeCssPath: info.custom_theme_css_path ?? prev.customThemeCssPath,
              }
            : prev,
        );
        reloadNativeThemeCss();
        pushToast('ok', 'Applied custom theme.css');
        return true;
      });
      return res === true;
    },
    [runAction, reloadNativeThemeCss, pushToast],
  );

  const deleteCustomThemeCss = useCallback(async (): Promise<boolean> => {
    const res = await runAction(async (client) => {
      if (!client.deleteCustomThemeCss) return false;
      await client.deleteCustomThemeCss();
      setRuntime((prev) => (prev ? { ...prev, customThemeCssPresent: false } : prev));
      reloadNativeThemeCss();
      pushToast('neutral', 'Reset custom theme.css to defaults');
      return true;
    });
    return res === true;
  }, [runAction, reloadNativeThemeCss, pushToast]);

  const refreshBookshelf = useCallback(async () => {
    await runAction(async (client) => {
      if (!client.listBookshelf) return;
      setBookshelf(await client.listBookshelf());
    });
  }, [runAction]);

  const saveToBookshelf = useCallback(
    async (projectId?: string, label?: string) => {
      await waitForPendingPatches();
      await runAction(async (client) => {
        if (!client.saveToBookshelf) return;
        const revAtStart = editRevisionRef.current;
        const depthAtStart = structureRef.current?.undo_depth ?? 0;
        const entry = await client.saveToBookshelf(projectId, label);
        setBookshelf(await client.listBookshelf!());
        if (draftTimerRef.current !== null) {
          window.clearTimeout(draftTimerRef.current);
          draftTimerRef.current = null;
        }
        await clearBrowserDraft();
        setRecoveredDraft(null);
        markSaved(revAtStart, depthAtStart);
        pushToast('ok', `Saved "${entry.title}" to Local Bookshelf`);
      });
    },
    [waitForPendingPatches, runAction, markSaved, pushToast],
  );

  const openFromBookshelf = useCallback(
    async (projectId: string, checkpoint?: string) => {
      const label = bookshelf.find((b) => b.project_id === projectId)?.title ?? projectId;
      await guardReplaceOrRun(label, () =>
        enqueueImport(async (isLatest) => {
          const ok = await runAction(async (client) => {
            if (!client.openFromBookshelf) return false;
            const report = await client.openFromBookshelf(projectId, checkpoint);
            if (!isLatest()) return false;
            treeLimitRef.current = 200;
            setTreeLimit(200);
            if (!(await syncAfterProjectLoad(report, 1)) || !isLatest()) return false;
            setBookshelfOpen(false);
            pushToast('ok', `Opened "${report.title}" from Bookshelf`);
            return true;
          }, t('busy.openShelf'));
          return ok === true;
        }),
      );
    },
    [bookshelf, guardReplaceOrRun, enqueueImport, runAction, syncAfterProjectLoad, pushToast, t],
  );

  const deleteFromBookshelf = useCallback(
    async (projectId: string) => {
      await runAction(async (client) => {
        if (!client.deleteFromBookshelf) return;
        await client.deleteFromBookshelf(projectId);
        setBookshelf(await client.listBookshelf!());
        pushToast('neutral', `Deleted "${projectId}" from Bookshelf`);
      });
    },
    [runAction, pushToast],
  );

  // Reading traces must not go through runAction: that would clear `lastError`, which the
  // Craft Inspector shows next to the traces for debugging.
  const getTraces = useCallback(async (clear = false) => {
    const client = clientRef.current;
    if (!client) return null;
    try {
      return await client.getTraces(clear);
    } catch {
      return null;
    }
  }, []);

  const shutdownLocalServer = useCallback(async () => {
    await runAction(async (client) => {
      if (!client.shutdownServer) return;
      await client.shutdownServer();
      setServerStopped(true);
    });
  }, [runAction]);

  const turnSpread = useCallback(
    (direction: 'next' | 'prev') => {
      const step = direction === 'next' ? nextSpreadStart : prevSpreadStart;
      if (compiledPdfBytes && diagnostics) {
        const target = step(activeSpreadPage, diagnostics.total_pages);
        if (target !== null) setActiveSpreadPage(target);
        return;
      }
      const shownStart = (chapterPreview?.page_offset ?? 0) + 1;
      const shownEnd = shownStart + Math.max(0, (chapterPreview?.svgs?.length ?? 0) - 1);
      const target = step(previewSpreadPage, shownEnd);
      if (target !== null && target >= shownStart) setPreviewSpreadPage(target);
    },
    [compiledPdfBytes, diagnostics, activeSpreadPage, previewSpreadPage, chapterPreview],
  );

  const openAutoSplit = useCallback((targetPages?: number) => {
    setAutoSplitRequest({ targetPages });
  }, []);

  const closeAutoSplit = useCallback(() => setAutoSplitRequest(null), []);

  const startTutorial = useCallback(async () => {
    // Cancel any in-flight compile/auto-impose and switch off Sheets view BEFORE importing so
    // ImposedSheetView cannot trigger a competing auto-impose while the tutorial book loads.
    projectGenRef.current += 1;
    imposeSeqRef.current += 1;
    if (imposeTimerRef.current !== null) {
      window.clearTimeout(imposeTimerRef.current);
      imposeTimerRef.current = null;
    }
    // switchCanvasView also leaves the Impose tab, so a failed tutorial download cannot strand
    // the ribbon on Impose over a Spread canvas.
    switchCanvasView('spread');
    setTutorialConfirmOpen(false);
    setInspectorOpen(false);
    setBookOptionsOpenState(false);
    bookOptionsOpenRef.current = false;
    setImposeOptionsOpenState(false);
    imposeOptionsOpenRef.current = false;
    setImagesModalOpenState(false);
    imagesModalOpenRef.current = false;
    pendingPreviewRefreshRef.current = false;
    pendingReimposeRef.current = false;
    setAssetsOpen(false);
    setSettingsOpen(false);
    setBookshelfOpen(false);
    setCommandPaletteOpen(false);
    setRightToolPanel(null);
    // One busy span covers download + import so the canvas card does not blink between them.
    await withBusy(t('busy.tutorial'), async () => {
      let file: File;
      try {
        const resp = await fetch(TUTORIAL_BOOK_URL, { cache: 'no-store' });
        if (!resp.ok) throw new Error(`HTTP ${resp.status} for ${TUTORIAL_BOOK_URL}`);
        const blob = await resp.blob();
        file = new File([blob], 'little-gingerbread-man.epub', { type: 'application/epub+zip' });
      } catch (err) {
        reportProblem(
          err instanceof Error ? err.message : String(err),
          t('busy.tutorial'),
          t('tour.loadFailed'),
        );
        return;
      }
      if (await importEpubDirect(file)) {
        canvasViewRef.current = 'spread';
        setCanvasView('spread');
        setTourRunId((n) => n + 1);
        setTourStep(0);
      }
    });
  }, [withBusy, importEpubDirect, reportProblem, setCanvasView, switchCanvasView, t]);

  useEffect(() => {
    if (!ready || route !== 'studio' || structure || tutorialQueryHandledRef.current) return;
    if (typeof window === 'undefined') return;
    const params = new URLSearchParams(window.location.search);
    if (params.get('tutorial') !== '1') return;
    tutorialQueryHandledRef.current = true;
    params.delete('tutorial');
    const nextSearch = params.toString();
    const nextUrl = `${window.location.pathname}${nextSearch ? `?${nextSearch}` : ''}${window.location.hash}`;
    window.history.replaceState({}, '', nextUrl);
    void Promise.resolve().then(() => {
      void startTutorial();
    });
  }, [ready, route, structure, startTutorial]);

  const requestExportPdf = useCallback(
    (kind: 'reading' | 'imposed') => {
      if (kind === 'reading' && isPdfRef.current) return;
      const imposedWarns = kind === 'imposed' ? (imposedOutput?.warnings.length ?? 0) : 0;
      const imgWarnCount =
        diagnostics?.image_warnings.length ??
        images.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden').length;
      const hasWarnings =
        (diagnostics?.short_trailing_pages.length ?? 0) +
          (diagnostics?.widows_and_orphans.length ?? 0) +
          imgWarnCount +
          (diagnostics?.warnings.length ?? 0) +
          imposedWarns >
        0;
      if (hasWarnings) {
        setExportPreflight({ kind });
        return;
      }
      if (kind === 'reading') {
        void downloadReadingPdf();
      } else {
        void imposeActiveVolume(true);
      }
    },
    [diagnostics, imposedOutput?.warnings, images, downloadReadingPdf, imposeActiveVolume],
  );

  const confirmExportPreflight = useCallback(async () => {
    const kind = exportPreflight?.kind;
    setExportPreflight(null);
    if (kind === 'reading') {
      if (isPdfRef.current) return;
      await downloadReadingPdf();
    } else if (kind === 'imposed') {
      await imposeActiveVolume(true);
    }
  }, [exportPreflight?.kind, downloadReadingPdf, imposeActiveVolume]);

  const cancelExportPreflight = useCallback(() => {
    setExportPreflight(null);
  }, []);

  const excludeBoilerplate = useCallback(async () => {
    const cur = structureRef.current;
    if (!cur || cur.source_kind === 'pdf' || cur.boilerplate_candidates.length === 0) return;
    const bp = new Set(cur.boilerplate_candidates.map((b) => b.node_id));
    // Work from each volume's complete node_ids, never the (possibly truncated) tree, so chapters
    // beyond the tree window, manual exclusions and volume titles all survive.
    const activeIdx = cur.volumes.findIndex((v) => v.volume_id === activeVolumeIdRef.current);
    let removed = 0;
    const kept: Array<{ spec: PhysicalSplitSpec; fromIdx: number }> = [];
    cur.volumes.forEach((v, idx) => {
      const ids = v.node_ids ?? [];
      const keep = ids.filter((id) => !bp.has(id));
      removed += ids.length - keep.length;
      if (keep.length > 0) kept.push({ spec: volumeSpec(v, keep), fromIdx: idx });
    });
    if (removed === 0) return;
    if (kept.length === 0) {
      pushToast('warn', 'Cannot exclude all chapters in the book');
      return;
    }
    await runAction(async (client) => {
      const gen = projectGenRef.current;
      await client.setPhysicalSplits(kept.map((k) => k.spec));
      if (gen !== projectGenRef.current) return;
      const keptActive = kept.findIndex((k) => k.fromIdx >= activeIdx);
      const nextVol = (keptActive >= 0 ? keptActive : kept.length - 1) + 1;
      const refreshed = await refreshStructureAndSettings(nextVol);
      if (!refreshed) return;
      await invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
      pushToast('ok', `Excluded ${removed} boilerplate section${removed === 1 ? '' : 's'} from print`);
    }, t('busy.splits'));
  }, [runAction, refreshStructureAndSettings, invalidateCompiled, pushToast, t]);

  const splitVolumeAtNode = useCallback(
    async (nodeId: number): Promise<boolean> => {
      const cur = structureRef.current;
      if (!cur || cur.source_kind === 'pdf') return false;
      const ok = await runAction(async (client) => {
        const gen = projectGenRef.current;
        const inVolume = (id: number) => cur.volumes.some((v) => (v.node_ids ?? []).includes(id));
        let leafId = nodeId;
        if (!inVolume(nodeId)) {
          // A container (or a node beyond the tree window): split at its first printed leaf.
          let summary = findNodeSummary(cur.tree, nodeId);
          if (!summary && cur.tree_truncated) {
            const full = await client.inspectStructure(0, cur.total_nodes + 1);
            if (gen !== projectGenRef.current) return false;
            summary = findNodeSummary(full.tree, nodeId);
          }
          const firstLeaf = summary ? collectLeafIds([summary]).find(inVolume) : undefined;
          if (firstLeaf === undefined) return false;
          leafId = firstLeaf;
        }
        const volIdx = cur.volumes.findIndex((v) => (v.node_ids ?? []).includes(leafId));
        if (volIdx < 0) return false;
        const target = cur.volumes[volIdx];
        const ids = target.node_ids ?? [];
        const at = ids.indexOf(leafId);
        if (at <= 0) return false;
        // The new second half is numbered by position, as is any book whose subtitle is only its
        // old sequence number, so a printed "Book N" always matches the book's place after the split.
        const parts: { v: VolumeEstimate; ids: number[]; numbered: boolean }[] = [];
        cur.volumes.forEach((v, idx) => {
          const bare = !v.subtitle?.trim() ? cur.volumes.length === 1 : isBareBookNumber(v.subtitle);
          if (idx !== volIdx) {
            parts.push({ v, ids: v.node_ids ?? [], numbered: bare });
            return;
          }
          parts.push({ v, ids: ids.slice(0, at), numbered: bare });
          parts.push({ v, ids: ids.slice(at), numbered: true });
        });
        // Renumbering keeps the user's wording ("Volume 2" stays a "Volume"); only a book with no
        // numbered subtitle to follow gets the default "Book N".
        const numberedSubtitle = (v: VolumeEstimate, n: number) =>
          isBareBookNumber(v.subtitle)
            ? v.subtitle!.trim().replace(/\d+$/, String(n))
            : t('structure.splitBookSubtitle', { n });
        const specs: PhysicalSplitSpec[] = parts.map((p, pos) =>
          volumeSpec(p.v, p.ids, p.numbered ? numberedSubtitle(p.v, pos + 1) : undefined),
        );
        await client.setPhysicalSplits(specs);
        if (gen !== projectGenRef.current) return false;
        // Keep the reader on the same book: volumes after the split shift up by one.
        const activeIdx = cur.volumes.findIndex((v) => v.volume_id === activeVolumeIdRef.current);
        const nextVol = activeIdx > volIdx ? activeIdx + 2 : Math.max(activeIdx, 0) + 1;
        const refreshed = await refreshStructureAndSettings(nextVol);
        if (!refreshed) return false;
        await invalidateCompiled(true, refreshed.volumeId, refreshed.selectedNodeId);
        pushToast('ok', tp('toast.booksUpdated', specs.length));
        return true;
      }, t('busy.splits'));
      return ok === true;
    },
    [runAction, refreshStructureAndSettings, invalidateCompiled, pushToast, t, tp],
  );

  const toggleNodeExcluded = useCallback(
    async (nodeId: number) => {
      const cur = structureRef.current;
      if (!cur || cur.source_kind === 'pdf') return;
      if (togglingExcludeRef.current.has(nodeId)) return;
      togglingExcludeRef.current.add(nodeId);
      const nodeTitle = findNodeSummary(cur.tree, nodeId)?.title ?? `Node #${nodeId}`;
      try {
        await runAction(async (client) => {
          const excluded = await client.toggleNodeExcluded(nodeId);
          // refreshStructureAndSettings clamps activeVolumeIdRef synchronously if a volume vanished.
          const refreshed = await refreshStructureAndSettings(activeVolumeIdRef.current);
          if (!refreshed) return;
          await invalidateCompiled(
            true,
            refreshed.volumeId,
            excluded ? refreshed.selectedNodeId : nodeId,
          );
          pushToast(
            excluded ? 'neutral' : 'ok',
            excluded
              ? `Excluded "${nodeTitle}" from print`
              : `Included "${nodeTitle}" in print`,
          );
        }, t('busy.splits'));
      } finally {
        togglingExcludeRef.current.delete(nodeId);
      }
    },
    [runAction, refreshStructureAndSettings, invalidateCompiled, pushToast, t],
  );

  const toggleKeepWithNext = useCallback(
    async (nodeId: number, blockIndex: number) => {
      const existing = volumeSettingsRef.current?.layout.keep_with_next_blocks?.[String(nodeId)] ?? [];
      const has = existing.includes(blockIndex);
      const next = has
        ? existing.filter((i) => i !== blockIndex)
        : [...existing, blockIndex].sort((a, b) => a - b);
      await updateTypography(
        {
          keep_with_next_blocks: {
            [String(nodeId)]: next.length > 0 ? next : null,
          },
        },
        false,
      );
      pushToast(
        'neutral',
        has
          ? 'Removed Keep with next from block'
          : 'Block will stay attached to the following block',
      );
    },
    [updateTypography, pushToast],
  );

  const requestTutorial = useCallback(() => {
    if (structure) {
      setTutorialConfirmOpen(true);
    } else {
      void startTutorial();
    }
  }, [structure, startTutorial]);

  // In Low Memory mode, reading PDF bytes are released while inspecting imposed sheets;
  // lazily re-fetch them from the engine when switching back to Spread view.
  useEffect(() => {
    if (canvasView !== 'spread' || !diagnostics || compiledPdfBytes) return;
    const client = clientRef.current;
    if (!client?.getCompiledPdf) return;
    const gen = projectGenRef.current;
    let cancelled = false;
    void client
      .getCompiledPdf(activeVolumeId)
      .then((bytes) => {
        if (!cancelled && projectGenRef.current === gen) {
          setCompiledPdfBytes(bytes);
          if (memoryProfileRef.current === 'low_memory') {
            imposedOutputRef.current = null;
            setImposedOutput(null);
          }
        }
      })
      .catch(() => {
        // Ignore if compiled cache was cleared; user can click Compile Book.
      });
    return () => {
      cancelled = true;
    };
  }, [canvasView, diagnostics, compiledPdfBytes, activeVolumeId]);

  const value = useMemo<StudioState & StudioActions>(
    () => ({
      ready,
      initError,
      authRequired,
      serverStopped,
      runtime,
      client: clientState,
      route,
      ribbonTab,
      ribbonCollapsed,
      canvasView,
      leftPaneTab,
      leftPaneOpen,
      inspectorOpen,
      inspectorTab,
      settingsOpen,
      bookshelfOpen,
      assetsOpen,
      imagesModalOpen,
      bookOptionsOpen,
      imposeOptionsOpen,
      signaturesDialogOpen,
      pageDesignTarget,
      rightToolPanel,
      commandPaletteOpen,
      spotlight,
      exportPreflight,
      selectedImageAssetId,
      smartTypographyCount,
      sawBookOptions,
      renamedNodeCount,
      exportedArchiveCount,
      showPrintGuides,
      projectGen,
      structure,
      isPdfProject,
      treeLimit,
      activeVolumeId,
      volumeSettings,
      selectedNodeId,
      activeChapter,
      images,
      localAssets,
      bookshelf,
      compileState,
      lastError,
      lastToast,
      dryRunSummary,
      diagnostics,
      compiledPdfBytes,
      imposedOutput,
      chapterPreview,
      activeSpreadPage,
      activeSheetIndex,
      recoveredDraft,
      toasts,
      busyLabel,
      autoSplitRequest,
      explicitSplitsOpen,
      previewSpreadPage,
      tourStep,
      tourRunId,
      focusedBlock,
      tutorialConfirmOpen,
      pendingReplace,
      dismissedOversize,
      memoryProfile,
      maxCompilePagesOverride,
      lastGroupedNode,
      hasUnsavedChanges,
      textDrafts,
      problemLog,
      settingsFocus,

      setMemoryProfile,
      setMaxCompilePagesOverride,
      setShowPrintGuides,
      setTextDraft,
      requestCloseProject,
      closeProject,
      setRoute,
      setRibbonTab,
      setRibbonCollapsed,
      setCanvasView,
      switchCanvasView,
      setLeftPaneTab,
      setLeftPaneOpen,
      setInspectorOpen,
      setInspectorTab,
      setSettingsOpen,
      setBookshelfOpen,
      setAssetsOpen,
      setImagesModalOpen,
      setBookOptionsOpen,
      setImposeOptionsOpen,
      setSignaturesDialogOpen,
      setPageDesignTarget,
      setRightToolPanel,
      setCommandPaletteOpen,
      pulseSpotlight,
      clearSpotlight,
      requestExportPdf,
      confirmExportPreflight,
      cancelExportPreflight,
      setSelectedImageAssetId,
      setActiveSpreadPage,
      setActiveSheetIndex,
      setPreviewSpreadPage,
      turnSpread,
      openAutoSplit,
      closeAutoSplit,
      setExplicitSplitsOpen,
      requestTutorial,
      setTutorialConfirmOpen,
      startTutorial,
      confirmPendingReplace,
      cancelPendingReplace,
      setTourStep,
      setDismissedOversize,
      openDiagnostics,
      setSettingsFocus,
      clearProblemLog,
      pushToast,
      dismissToast,
      importEpub,
      importPdf,
      importDroppedFile,
      loadArchive,
      exportArchive,
      restoreDraft,
      discardDraft,
      loadMoreTreeNodes,
      loadAllTreeNodes,
      selectVolume,
      selectNode,
      jumpToBlock,
      excludeBoilerplate,
      toggleNodeExcluded,
      toggleKeepWithNext,
      loadPreviewWindow,
      loadMoreBlocks,
      jumpToPageChapter,
      updateTypography,
      updateImposition,
      compileActiveVolume,
      imposeActiveVolume,
      downloadSignaturePdf,
      downloadAllSignaturesZip,
      downloadTestPrint,
      downloadReadingPdf,
      downloadCalibrationSheet,
      editBlock,
      deleteBlock,
      deleteBlocks,
      replaceText,
      applySmartTypography,
      undo,
      redo,
      autoSplitVolumes,
      setPhysicalSplits,
      splitVolumeAtNode,
      organizeGroup,
      ungroupLiterary,
      updateNode,
      configureImage,
      nudgeTrailingPages,
      refreshAssets,
      registerUserFont,
      registerCraftAsset,
      registerCraftAssetsBatch,
      removeLocalAsset,
      saveCustomThemeCss,
      deleteCustomThemeCss,
      refreshBookshelf,
      saveToBookshelf,
      openFromBookshelf,
      deleteFromBookshelf,
      getTraces,
      shutdownLocalServer,
      submitAuthToken,
      retryConnect,
    }),
    [
      ready,
      initError,
      authRequired,
      serverStopped,
      runtime,
      clientState,
      route,
      ribbonTab,
      ribbonCollapsed,
      canvasView,
      leftPaneTab,
      leftPaneOpen,
      inspectorOpen,
      inspectorTab,
      settingsOpen,
      bookshelfOpen,
      assetsOpen,
      imagesModalOpen,
      bookOptionsOpen,
      imposeOptionsOpen,
      signaturesDialogOpen,
      pageDesignTarget,
      rightToolPanel,
      commandPaletteOpen,
      spotlight,
      exportPreflight,
      selectedImageAssetId,
      smartTypographyCount,
      sawBookOptions,
      renamedNodeCount,
      exportedArchiveCount,
      showPrintGuides,
      projectGen,
      structure,
      isPdfProject,
      treeLimit,
      activeVolumeId,
      volumeSettings,
      selectedNodeId,
      activeChapter,
      images,
      localAssets,
      bookshelf,
      compileState,
      lastError,
      lastToast,
      dryRunSummary,
      diagnostics,
      compiledPdfBytes,
      imposedOutput,
      chapterPreview,
      activeSpreadPage,
      activeSheetIndex,
      recoveredDraft,
      toasts,
      busyLabel,
      autoSplitRequest,
      explicitSplitsOpen,
      previewSpreadPage,
      tourStep,
      tourRunId,
      focusedBlock,
      tutorialConfirmOpen,
      pendingReplace,
      dismissedOversize,
      memoryProfile,
      maxCompilePagesOverride,
      lastGroupedNode,
      hasUnsavedChanges,
      textDrafts,
      problemLog,
      settingsFocus,
      setMemoryProfile,
      setMaxCompilePagesOverride,
      setShowPrintGuides,
      setTextDraft,
      requestCloseProject,
      closeProject,
      openDiagnostics,
      clearProblemLog,
      turnSpread,
      openAutoSplit,
      closeAutoSplit,
      requestTutorial,
      startTutorial,
      confirmPendingReplace,
      cancelPendingReplace,
      setRoute,
      setRibbonTab,
      setRibbonCollapsed,
      setCanvasView,
      switchCanvasView,
      setImagesModalOpen,
      setBookOptionsOpen,
      setImposeOptionsOpen,
      setSignaturesDialogOpen,
      setPageDesignTarget,
      pulseSpotlight,
      clearSpotlight,
      requestExportPdf,
      confirmExportPreflight,
      cancelExportPreflight,
      pushToast,
      dismissToast,
      importEpub,
      importPdf,
      importDroppedFile,
      loadArchive,
      exportArchive,
      restoreDraft,
      discardDraft,
      loadMoreTreeNodes,
      loadAllTreeNodes,
      selectVolume,
      selectNode,
      jumpToBlock,
      excludeBoilerplate,
      toggleNodeExcluded,
      toggleKeepWithNext,
      loadPreviewWindow,
      loadMoreBlocks,
      jumpToPageChapter,
      updateTypography,
      updateImposition,
      compileActiveVolume,
      imposeActiveVolume,
      downloadSignaturePdf,
      downloadAllSignaturesZip,
      downloadTestPrint,
      downloadReadingPdf,
      downloadCalibrationSheet,
      editBlock,
      deleteBlock,
      deleteBlocks,
      replaceText,
      applySmartTypography,
      undo,
      redo,
      autoSplitVolumes,
      setPhysicalSplits,
      splitVolumeAtNode,
      organizeGroup,
      ungroupLiterary,
      updateNode,
      configureImage,
      nudgeTrailingPages,
      refreshAssets,
      registerUserFont,
      registerCraftAsset,
      registerCraftAssetsBatch,
      removeLocalAsset,
      saveCustomThemeCss,
      deleteCustomThemeCss,
      refreshBookshelf,
      saveToBookshelf,
      openFromBookshelf,
      deleteFromBookshelf,
      getTraces,
      shutdownLocalServer,
      submitAuthToken,
      retryConnect,
    ],
  );

  return <StudioContext.Provider value={value}>{children}</StudioContext.Provider>;
}

export function useStudio(): StudioState & StudioActions {
  const ctx = useContext(StudioContext);
  if (!ctx) throw new Error('useStudio must be used inside StudioProvider');
  return ctx;
}
