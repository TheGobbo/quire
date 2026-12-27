import type { ProblemEntry } from '@/client/diagnosticReport';
import { matchedSheetPresetId } from '@/client/sheetPresets';
import {
  QuireError,
  type ChapterBreakCandidate,
  type ChapterBreakReport,
  type ChapterBreakRule,
  type ChapterOverride,
  type ImportBounds,
  type ImpositionPatch,
  type ImpositionSpec,
  type MemoryProfile,
  type PageArtworkFraming,
  type PageArtworkFramingPatch,
  type ProjectCapabilities,
  type QuireClient,
  type SplitPoint,
  type StructureReport,
  type TypographyPatch,
  type VolumeSettingsView,
} from '@/client/types';
import type {
  CachedVolumeCompile,
  ChapterBreakRuleKind,
  EditToolState,
  ExportPreflightDelivery,
  PageDesignTarget,
  StorageLike,
  StudioModal,
  StudioModalKind,
  SplitToolState,
  StudioState,
} from './types';
import type { SmartRule } from '@/client/types';

export const LEFT_PANE_DRAWER_MAX_WIDTH = 720;

/** Cap both PDF.js image decoding and the painted canvas at 16 or 64 MB of RGBA per buffer. */
export const MEMORY_PROFILE_VIEW: Record<
  MemoryProfile,
  { previewPages: number; maxCanvasDpr: number; maxPdfPixels: number }
> = {
  low_memory: { previewPages: 2, maxCanvasDpr: 1, maxPdfPixels: 4_000_000 },
  balanced: { previewPages: 6, maxCanvasDpr: 2, maxPdfPixels: 16_000_000 },
  fast: { previewPages: 6, maxCanvasDpr: 2, maxPdfPixels: 16_000_000 },
};

export const ALL_SMART_RULES: readonly SmartRule[] = [
  'double_quotes',
  'single_quotes',
  'dashes',
  'ellipsis',
  'primes',
  'hebrew',
  'spaces',
];

export const DEFAULT_FIND_OPTIONS = {
  caseSensitive: false,
  wholeWord: false,
  regex: false,
  includeTitles: true,
};

export function initialEditToolState(): EditToolState {
  return {
    wordChecks: { include_artifacts: true, include_source_markers: true, include_unknown_words: true },
    wordFilter: '',
    wordSkips: [],
    wordSelectedKey: null,
    wordGroupIndex: 0,
    wordOccurrenceIndex: 0,
    wordRulesOpen: null,
    returnToWords: false,
    findQuery: '',
    replaceText: '',
    ...DEFAULT_FIND_OPTIONS,
    scope: 'manuscript',
    enabledRules: [...ALL_SMART_RULES],
    skippedKeys: [],
    skipsResetChapter: null,
    currentOccurrenceKey: null,
    findStep: 0,
    nodeMatchCounts: {},
    activeChapterMarks: {},
    rescanToken: 0,
    rescanNodeId: null,
  };
}

/** The review a scan, a dry run and the reader built; the rule and its limits stay. */
const CLEARED_SPLIT_REVIEW = {
  scanKey: null,
  scanPending: false,
  scanError: null,
  scanReport: null,
  dryRunReport: null,
  dryRunPending: false,
  dryRunError: null,
  activeCandidateKey: null,
} satisfies Partial<SplitToolState>;

export function initialSplitToolState(): SplitToolState {
  return {
    rule: 'chapter_label',
    rulesByKind: {},
    maxChars: null,
    includeHeadings: true,
    excludedKeys: [],
    ...CLEARED_SPLIT_REVIEW,
  };
}

/** Split Chapters closed or switched to another tool: its next opening scans afresh. */
export function clearedSplitReview(tool: SplitToolState): SplitToolState {
  return { ...tool, ...CLEARED_SPLIT_REVIEW, excludedKeys: [] };
}

/** Key of a chapter break candidate: its chapter and block. */
export function splitCandidateKey(c: Pick<ChapterBreakCandidate, 'node_id' | 'block_index'>): string {
  return `${c.node_id}:${c.block_index}`;
}

/** Every checked candidate the core can split at, in the report's reading order. */
export function checkedSplitPoints(
  report: ChapterBreakReport,
  excludedKeys: readonly string[],
): SplitPoint[] {
  const excluded = new Set(excludedKeys);
  return report.candidates
    .filter((c) => !c.unavailable && !excluded.has(splitCandidateKey(c)))
    .map((c) => ({ node_id: c.node_id, block_index: c.block_index, keep_block: false }));
}

/** A prefix or pattern the reader has not typed yet: there is nothing to scan for. */
export function ruleAwaitsText(rule: ChapterBreakRule): boolean {
  if (typeof rule === 'string') return false;
  if ('starts_with' in rule) return rule.starts_with.prefix === '';
  if ('regex' in rule) return rule.regex.pattern === '';
  return false;
}

export function chapterBreakRuleKind(rule: ChapterBreakRule): ChapterBreakRuleKind {
  if (typeof rule === 'string') return rule;
  if ('headings' in rule) return 'headings';
  if ('starts_with' in rule) return 'starts_with';
  if ('format' in rule) return 'format';
  return 'regex';
}

/** Bundled public-domain 1906 tutorial book (Oscar Wilde / Wallace Goldsmith, Project Gutenberg #14522). */
export const TUTORIAL_BOOK_URL = '/samples/canterville-ghost.epub';
export const TUTORIAL_BOOK_COVER_URL = '/samples/canterville-ghost-cover.jpg';
/** Rough minutes the tutorial takes, shown on the landing. */
export const TUTORIAL_MINUTES = 4;
/** Problems kept in the in-memory Diagnostics log. */
export const MAX_PROBLEMS = 50;
/** Local undo depth ceiling fallback used only before a structure report arrives. */
// mirrors crates/quire-core/src/policy.rs (MAX_UNDO_DEPTH)
export const ENGINE_MAX_UNDO_DEPTH = 30;

/** Authoritative engine undo depth ceiling from `structure.bounds.edit`, with fallback. */
export function maxUndoDepthOf(structure: StructureReport | null | undefined): number {
  return structure?.bounds?.edit?.max_undo_depth ?? ENGINE_MAX_UNDO_DEPTH;
}

const RIBBON_COLLAPSED_KEY = 'quire.ribbonCollapsed';
const MEMORY_PROFILE_KEY = 'quire.memoryProfile';
const COMPILE_LIMIT_KEY = 'quire.maxCompilePagesOverride';
const SHOW_PRINT_GUIDES_KEY = 'quire.showPrintGuides';
const PROBLEM_LOG_KEY = 'quire.problemLog';

export const EMPTY_CAPABILITIES: ProjectCapabilities = {
  can_edit_structure: false,
  can_edit_text: false,
  can_typeset: false,
  can_impose: false,
  can_configure_images: false,
  can_split_volumes: false,
  can_preview_chapter: false,
  can_nudge_trailing_pages: false,
};

export function deriveCapabilities(report: StructureReport | null): ProjectCapabilities {
  return report ? report.capabilities : EMPTY_CAPABILITIES;
}

/** The active workspace dialog when it is `kind`, typed with that kind's payload. */
export function activeModalOf<K extends StudioModalKind>(
  s: Pick<StudioState, 'activeModal'>,
  kind: K,
): Extract<StudioModal, { kind: K }> | null {
  const modal = s.activeModal;
  return modal?.kind === kind ? (modal as Extract<StudioModal, { kind: K }>) : null;
}

export function proofingToolOf(state: Pick<StudioState, 'activeModal'>) {
  return activeModalOf(state, 'proofing')?.tool ?? null;
}

/** Typeset dialogs: the preview behind them refreshes once they close. */
export function defersTypographyPreview(modal: StudioModalKind | undefined): boolean {
  return modal === 'bookOptions' || modal === 'pagePaper' || modal === 'pageDesign' || modal === 'assets';
}

/** Dialogs that change the sheets: the canvas behind them re-imposes once they close. */
export function defersImposeWork(modal: StudioModalKind | undefined): boolean {
  return modal === 'imposeOptions' || modal === 'signatures' || modal === 'pagePaper';
}

/**
 * The open dialog holds back new sheets for the canvas behind it: it changes the sheets, or the
 * pages they are made from. Imposing before it closes would render settings still being edited.
 */
export function holdsCanvasImpose(s: Pick<StudioState, 'activeModal'>): boolean {
  const kind = s.activeModal?.kind;
  return defersImposeWork(kind) || defersTypographyPreview(kind);
}

/**
 * The dialogs that wait behind the active one, nearest first: each handed off to the one above it
 * and reopens when that one closes. They stay mounted, hidden, until then, so the user comes back
 * to the section, view, and scroll they left.
 */
export function suspendedModalsOf(
  s: Pick<StudioState, 'activeModal'>,
): readonly ('pageDesign' | 'bookOptions')[] {
  const modal = s.activeModal;
  if (modal?.kind === 'pageDesign') return modal.target.returnToBookOptions ? ['bookOptions'] : [];
  if (modal?.kind !== 'assets') return [];
  const page = modal.returnToPageDesign;
  if (page) return page.returnToBookOptions ? ['pageDesign', 'bookOptions'] : ['pageDesign'];
  return modal.returnToBookOptions ? ['bookOptions'] : [];
}

/**
 * Text view drafts not yet saved. Every output is made from the book without them, so every
 * surface that makes one says so before the file is made.
 */
export function selectTextDraftCount(s: Pick<StudioState, 'textDrafts'>): number {
  return Object.keys(s.textDrafts).length;
}

/** Book Pages target while Book Pages is the active dialog, or waits behind Assets. */
export function selectPageDesignTarget(s: Pick<StudioState, 'activeModal'>): PageDesignTarget | null {
  return (
    activeModalOf(s, 'pageDesign')?.target ?? activeModalOf(s, 'assets')?.returnToPageDesign ?? null
  );
}

/**
 * The compile in the store matches the current project state, so compiling again would produce
 * the same book. Every change that invalidates a compile clears `diagnostics`; a running or
 * failed compile or impose and a typography patch still flushing each read as not current, so a
 * retry stays possible.
 */
export function isCompileCurrent(
  s: Pick<StudioState, 'diagnostics' | 'compileState' | 'typographyPending'>,
): boolean {
  return s.diagnostics !== null && s.compileState === 'ready' && !s.typographyPending;
}

/** Keep the previous PDF on the canvas during a deferred re-impose.
 * Its plan and warnings no longer describe the current settings. A write commits its settings
 * before it can mark the re-impose owed, so sheets from another version are never current. */
export function selectCurrentSheets(
  s: Pick<StudioState, 'imposedOutput' | 'reimposeOwed' | 'impositionPending' | 'volumeSettings'>,
) {
  const superseded = s.volumeSettings && s.volumeSettings.state_version !== s.imposedOutput?.state_version;
  return s.reimposeOwed || s.impositionPending || superseded ? null : s.imposedOutput;
}

/**
 * The Sheets view already shows sheets imposed from the current state, so imposing again would
 * show the same sheets. From another view, imposing also navigates to Sheets, so it stays useful.
 */
export function isImposedViewCurrent(
  s: Parameters<typeof selectCurrentSheets>[0] & Pick<StudioState, 'canvasView' | 'compileState'>,
): boolean {
  return (
    selectCurrentSheets(s) !== null &&
    s.canvasView === 'imposed' &&
    s.compileState === 'ready'
  );
}

/**
 * Whether work the user started holds the buttons that make a file. The sheets and previews also
 * refresh on their own: a button that turned off for that would drop a press already under way.
 * An export asked for during a refresh waits for it or joins it, so only work the user started
 * counts here, named or not: a press during a regroup or a text rewrite would be dropped.
 */
export function holdsOutputButtons(s: Pick<StudioState, 'structuralBusy'>): boolean {
  return s.structuralBusy;
}

/** Closes `kind` only while it is the active dialog, so a late close never closes its replacement. */
export function closeModalPatch(
  s: Pick<StudioState, 'activeModal'>,
  kind: StudioModalKind,
): Partial<Pick<StudioState, 'activeModal'>> {
  return s.activeModal?.kind === kind ? { activeModal: null } : {};
}

/** Late reads may neither undo a newer edit nor collapse an expanded chapter list. */
export function currentReport(current: StructureReport | null, next: StructureReport): StructureReport | null {
  if (!current || next.state_version > current.state_version) return next;
  if (next.state_version < current.state_version) return null;
  if (next.tree_truncated && current.tree.length > next.tree.length) {
    return { ...next, tree: current.tree, tree_truncated: current.tree_truncated };
  }
  return next;
}

/**
 * Keeps `structure`, `isPdfProject`, `capabilities`, and `structureFromHistory` strictly in
 * lockstep on every write.
 */
export function structureSlicePatch(report: StructureReport | null, fromHistory = false) {
  return {
    structure: report,
    structureFromHistory: fromHistory,
    isPdfProject: report?.source_kind === 'pdf',
    capabilities: deriveCapabilities(report),
  };
}

export function readShowPrintGuides(storage: StorageLike | null): boolean {
  try {
    const raw = storage?.getItem(SHOW_PRINT_GUIDES_KEY);
    if (raw === '0' || raw === 'false') return false;
  } catch {
    // Ignore storage unavailability.
  }
  return true;
}

export function writeShowPrintGuides(storage: StorageLike | null, show: boolean) {
  try {
    storage?.setItem(SHOW_PRINT_GUIDES_KEY, show ? '1' : '0');
  } catch {
    // Ignore storage unavailability.
  }
}

export function readCompileLimitOverride(storage: StorageLike | null): number | null {
  try {
    const raw = storage?.getItem(COMPILE_LIMIT_KEY);
    if (raw === null || raw === undefined || raw === '' || raw === 'default') return null;
    const parsed = Number(raw);
    if (Number.isInteger(parsed) && parsed >= 0) return parsed;
  } catch {
    // Ignore storage unavailability.
  }
  return null;
}

export function writeCompileLimitOverride(storage: StorageLike | null, limit: number | null) {
  try {
    if (limit === null) {
      storage?.removeItem(COMPILE_LIMIT_KEY);
    } else {
      storage?.setItem(COMPILE_LIMIT_KEY, String(limit));
    }
  } catch {
    // Ignore storage unavailability.
  }
}

export function readMemoryProfile(storage: StorageLike | null): MemoryProfile {
  try {
    const raw = storage?.getItem(MEMORY_PROFILE_KEY);
    if (raw === 'low_memory' || raw === 'balanced' || raw === 'fast') return raw;
  } catch {
    // Ignore storage unavailability.
  }
  return 'balanced';
}

export function writeMemoryProfile(storage: StorageLike | null, profile: MemoryProfile) {
  try {
    storage?.setItem(MEMORY_PROFILE_KEY, profile);
  } catch {
    // Ignore storage unavailability.
  }
}

export function readStoredProblems(storage: StorageLike | null): ProblemEntry[] {
  try {
    const raw = storage?.getItem(PROBLEM_LOG_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.slice(0, MAX_PROBLEMS) as ProblemEntry[];
  } catch {
    return [];
  }
}

export function writeStoredProblems(storage: StorageLike | null, entries: ProblemEntry[]) {
  try {
    storage?.setItem(PROBLEM_LOG_KEY, JSON.stringify(entries.slice(0, MAX_PROBLEMS)));
  } catch {
    // Ignore storage unavailability.
  }
}

export function readRibbonCollapsed(storage: StorageLike | null): boolean {
  try {
    return storage?.getItem(RIBBON_COLLAPSED_KEY) === '1';
  } catch {
    return false;
  }
}

export function writeRibbonCollapsed(storage: StorageLike | null, collapsed: boolean) {
  try {
    storage?.setItem(RIBBON_COLLAPSED_KEY, collapsed ? '1' : '0');
  } catch {
    // Storage unavailable (private mode, blocked site data): keep in-memory state only.
  }
}

export function triggerBrowserDownload(bytes: Uint8Array, filename: string, mime: string) {
  if (typeof document === 'undefined' || typeof URL === 'undefined') return;
  const copy = new Uint8Array(bytes);
  const blob = new Blob([copy], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  globalThis.setTimeout(() => URL.revokeObjectURL(url), 5000);
}

const UNSAFE_FILENAME_FORMAT_RE = /[\u061C\u200E\u200F\u2028-\u202E\u2066-\u2069]+/g;

export function slugFile(title: string, suffix: string): string {
  const normalized = title
    .normalize('NFKC')
    .toLowerCase()
    .replace(UNSAFE_FILENAME_FORMAT_RE, '')
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/^-+|-+$/g, '');
  // Editions often differ only at the end. Reserve one separator within the title budget.
  const limit = 48;
  const letters = [...normalized];
  let slug = normalized;
  if (letters.length > limit) {
    const head = letters.slice(0, Math.floor(limit / 2)).join('').replace(/-$/, '');
    const tail = letters.slice(-Math.floor((limit - 1) / 2)).join('').replace(/^-/, '');
    slug = `${head}-${tail}`;
  }
  const cleanSuffix = suffix.replace(UNSAFE_FILENAME_FORMAT_RE, '');
  return `${slug || 'quire'}-${cleanSuffix}`;
}

export function sheetSizeSlug(imp?: { sheet_width_mm: number; sheet_height_mm: number }): string {
  if (!imp) return 'a4';
  const w = imp.sheet_width_mm;
  const h = imp.sheet_height_mm;
  const id = matchedSheetPresetId(imp);
  if (id === 'custom') return `${w}x${h}mm`;
  return h > w ? `${id}-portrait` : id;
}

/** Shared read_chapter options for Studio Text view: always fetch canonical markup + inline AST. */
export const STUDIO_READ_CHAPTER_OPTS = {
  format: 'markup' as const,
  includeInlines: true,
};

export function findFirstLeafNodeId(nodes: StructureReport['tree']): number | null {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) return n.id;
    const child = findFirstLeafNodeId(n.children);
    if (child !== null) return child;
  }
  return null;
}

export function isDownloadPathname(pathname: string): boolean {
  return pathname === '/download' || pathname.startsWith('/download/');
}

export function imposedFilenameSuffix(
  volumeId: number,
  imp?: Pick<ImpositionSpec, 'sheet_width_mm' | 'sheet_height_mm' | 'format' | 'duplex_mode'>,
  delivery?: ExportPreflightDelivery,
): string {
  const mode = imp?.duplex_mode;
  const pass = mode && mode !== 'duplex' ? `-${mode.split('_', 1)[0]}` : '';
  if (delivery?.type === 'signature') {
    return `vol${volumeId}-sig${delivery.signatureIndex}${pass}.pdf`;
  }
  if (delivery?.type === 'all_signatures_zip') {
    return `vol${volumeId}-signatures${pass}.zip`;
  }
  const format = imp?.format && imp.format !== 'folio' ? `-${imp.format}` : '';
  return `vol${volumeId}-imposed${format}${pass}-${sheetSizeSlug(imp)}.pdf`;
}

/** File input `accept` list for manuscript front-door imports (EPUB, Word .docx, Markdown, Plain Text, clean HTML). */
export const MANUSCRIPT_ACCEPT =
  '.epub,.docx,.md,.markdown,.txt,.html,.xhtml,.htm,application/epub+zip,application/vnd.openxmlformats-officedocument.wordprocessingml.document,text/markdown,text/plain,text/html';

/** File input `accept` list for every import: manuscripts, a PDF to impose, or a saved `.quire` project. */
export const IMPORT_ACCEPT = `${MANUSCRIPT_ACCEPT},.pdf,application/pdf,.quire`;

// mirrors crates/quire-core/src/model/bounds.rs (MAX_COMBINE_FILES, MAX_COMBINE_INPUT_BYTES, MAX_PRESET_JSON_BYTES)
export const DEFAULT_IMPORT_BOUNDS = {
  max_combine_files: 200,
  max_combine_input_bytes: 256 * 1024 * 1024,
  max_preset_json_bytes: 256 * 1024,
} as const;

/**
 * Browser WASM preflight guard shared by front-door imports, Append, and Replace Source so
 * oversized files reject immediately from `file.size` without reading hundreds of MiB into RAM.
 * Uses only core-exported `ImportBounds` (populated at `init()` and on every `StructureReport`,
 * with zero mirrored PDF/archive/container limits in TypeScript).
 */
export function checkBrowserImportFileSize(
  clientMode: QuireClient['info']['mode'] | undefined,
  bounds:
    | Pick<
        ImportBounds,
        'max_source_pdf_bytes' | 'max_archive_total_bytes' | 'max_archive_container_bytes'
      >
    | undefined,
  file: Pick<File, 'size'>,
  kind: 'manuscript' | 'pdf' | 'archive',
): void {
  if (clientMode !== 'browser_wasm' || !bounds) return;
  const reportedLimit =
    kind === 'pdf' ? bounds.max_source_pdf_bytes : bounds.max_archive_total_bytes;
  const rawLimit = kind === 'archive' ? bounds.max_archive_container_bytes : reportedLimit;
  if (file.size <= rawLimit) return;
  const mib = (Math.ceil((file.size / (1024 * 1024)) * 10) / 10).toFixed(1);
  const maxMib = Math.round(reportedLimit / (1024 * 1024));
  if (kind === 'pdf') {
    throw new QuireError(
      `source PDF is too large (${mib} MiB; maximum is ${maxMib} MiB)`,
      'pdf_import_failed',
      { reason: 'pdf_too_large', limit: reportedLimit },
    );
  }
  if (kind === 'archive') {
    throw new QuireError(
      `project archive exceeds size limit (${mib} MiB; maximum is ${maxMib} MiB)`,
      'archive_failed',
      { reason: 'archive_size_limit', limit: reportedLimit },
    );
  }
  throw new QuireError(
    `source archive is too large (${mib} MiB; maximum is ${maxMib} MiB)`,
    'import_failed',
    { reason: 'import_size_limit', limit: reportedLimit },
  );
}

export type CombineFileBadge = 'epub' | 'docx' | 'html' | 'md' | 'txt' | 'pdf' | 'quire' | 'other';

/** Returns a short format badge from a filename extension for CombineImportBody display & pre-check. */
export function detectCombineFileBadge(filename: string): CombineFileBadge {
  const lower = filename.trim().toLowerCase();
  const base = lower.split(/[\\/]/).pop() ?? lower;
  const dot = base.lastIndexOf('.');
  const ext = dot > 0 && dot + 1 < base.length ? base.slice(dot + 1) : '';
  switch (ext) {
    case 'epub':
      return 'epub';
    case 'docx':
      return 'docx';
    case 'html':
    case 'xhtml':
    case 'htm':
      return 'html';
    case 'md':
    case 'markdown':
      return 'md';
    case 'txt':
      return 'txt';
    case 'pdf':
      return 'pdf';
    case 'quire':
      return 'quire';
    default:
      return 'other';
  }
}

// mirrors crates/quire-core/src/importer/mod.rs (ImporterRegistry::sniff)
const MANUSCRIPT_DECLARED_EXTENSIONS = new Set([
  'epub',
  'docx',
  'doc',
  'docm',
  'odt',
  'md',
  'markdown',
  'txt',
  'html',
  'xhtml',
  'htm',
]);

/**
 * Classifies a dropped file by declared Quire extension first, then by first-1KB magic bytes for
 * all other names (including dotted names like `Report v1.2` or `scan.bin`), matching
 * `ImporterRegistry::sniff` across WASM and Native.
 */
export function sniffDroppedFileKind(
  fileName: string,
  head: Uint8Array,
): 'archive' | 'pdf' | 'manuscript' {
  const lower = fileName.trim().toLowerCase();
  const base = lower.split(/[\\/]/).pop() ?? lower;
  const lastDot = base.lastIndexOf('.');
  const declaredExt = lastDot > 0 && lastDot + 1 < base.length ? base.slice(lastDot + 1) : null;
  if (declaredExt === 'quire') return 'archive';
  if (declaredExt === 'pdf') return 'pdf';
  if (declaredExt !== null && MANUSCRIPT_DECLARED_EXTENSIONS.has(declaredExt)) {
    return 'manuscript';
  }
  const isOle2 =
    head.length >= 4 &&
    head[0] === 0xd0 &&
    head[1] === 0xcf &&
    head[2] === 0x11 &&
    head[3] === 0xe0;
  if (isOle2) return 'manuscript';
  const isZip =
    head.length >= 4 &&
    head[0] === 0x50 &&
    head[1] === 0x4b &&
    (head[2] === 0x03 || head[2] === 0x05 || head[2] === 0x07);
  if (isZip) return 'manuscript';
  for (let i = 0; i + 5 <= head.length; i++) {
    if (
      head[i] === 0x25 &&
      head[i + 1] === 0x50 &&
      head[i + 2] === 0x44 &&
      head[i + 3] === 0x46 &&
      head[i + 4] === 0x2d
    ) {
      return 'pdf';
    }
  }
  return 'manuscript';
}

/** The layout fields that hold the ornament of a title, divider or end page. */
const PAGE_ORNAMENTS = ['title_page_ornament', 'divider_ornament', 'end_page_ornament'] as const;

export function mergeTypographyPatch(
  base: TypographyPatch,
  incoming: TypographyPatch,
): TypographyPatch {
  const merged: TypographyPatch = { ...base, ...incoming };
  // The core refuses fit_sheet next to a typed trim, so the later of the two picks wins.
  // Dropping fit_sheet is enough for a trim: a typed trim already makes the page fixed.
  if (incoming.page_size === 'fit_sheet') {
    if (incoming.trim_width_mm === undefined) delete merged.trim_width_mm;
    if (incoming.trim_height_mm === undefined) delete merged.trim_height_mm;
  } else if (
    incoming.page_size === undefined &&
    base.page_size === 'fit_sheet' &&
    (incoming.trim_width_mm !== undefined || incoming.trim_height_mm !== undefined)
  ) {
    delete merged.page_size;
  }
  if (base.toc || incoming.toc) {
    merged.toc = { ...(base.toc ?? {}), ...(incoming.toc ?? {}) };
  }
  if (base.accent_targets || incoming.accent_targets) {
    merged.accent_targets = { ...(base.accent_targets ?? {}), ...(incoming.accent_targets ?? {}) };
  }
  for (const page of PAGE_ORNAMENTS) {
    if (base[page] || incoming[page]) merged[page] = { ...base[page], ...incoming[page] };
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
  if (base.title_page_framing || incoming.title_page_framing) {
    merged.title_page_framing = {
      ...(base.title_page_framing ?? {}),
      ...(incoming.title_page_framing ?? {}),
    };
  }
  if (incoming.title_page_asset === null && !incoming.title_page_framing) {
    delete merged.title_page_framing;
  }
  if (base.end_page_framing || incoming.end_page_framing) {
    merged.end_page_framing = {
      ...(base.end_page_framing ?? {}),
      ...(incoming.end_page_framing ?? {}),
    };
  }
  if (incoming.end_page_asset === null && !incoming.end_page_framing) {
    delete merged.end_page_framing;
  }
  if (base.divider_page_assets || incoming.divider_page_assets) {
    merged.divider_page_assets = {
      ...(base.divider_page_assets ?? {}),
      ...(incoming.divider_page_assets ?? {}),
    };
  }
  if (base.divider_page_framings || incoming.divider_page_framings) {
    const nextFramings: Record<string, PageArtworkFramingPatch | null> = {
      ...(base.divider_page_framings ?? {}),
    };
    for (const [k, v] of Object.entries(incoming.divider_page_framings ?? {})) {
      if (v === null) {
        nextFramings[k] = null;
      } else {
        const prev = nextFramings[k];
        nextFramings[k] =
          prev === null
            ? { fit: 'contain', rotation: 'deg0', zoom: 1, offset_x: 0, offset_y: 0, ...v }
            : prev
              ? { ...prev, ...v }
              : { ...v };
      }
    }
    merged.divider_page_framings = nextFramings;
  }
  return merged;
}

export function applyOptimisticTypography(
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
  if (patch.page_size !== undefined) {
    nextLayout.page_size = patch.page_size;
  } else if (patch.trim_width_mm !== undefined || patch.trim_height_mm !== undefined) {
    nextLayout.page_size = 'fixed';
  }
  if (patch.margin_inner_mm !== undefined) nextLayout.margin_inner_mm = patch.margin_inner_mm;
  if (patch.margin_outer_mm !== undefined) nextLayout.margin_outer_mm = patch.margin_outer_mm;
  if (patch.margin_top_mm !== undefined) nextLayout.margin_top_mm = patch.margin_top_mm;
  if (patch.margin_bottom_mm !== undefined) nextLayout.margin_bottom_mm = patch.margin_bottom_mm;
  if (patch.font_family !== undefined) nextLayout.font_family = patch.font_family;
  if (patch.font_size_pt !== undefined) nextLayout.font_size_pt = patch.font_size_pt;
  if (patch.leading_pt !== undefined) nextLayout.leading_pt = patch.leading_pt;
  if (patch.indent_em !== undefined) nextLayout.indent_em = patch.indent_em;
  if (patch.language !== undefined) nextLayout.language = patch.language?.trim() || null;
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
  if (patch.chapter_heading_font !== undefined) {
    nextLayout.chapter_heading_font = patch.chapter_heading_font?.trim() || null;
  }
  if (patch.monospace_font !== undefined) {
    nextLayout.monospace_font = patch.monospace_font?.trim() || null;
  }
  if (patch.chapter_heading_ornament_asset !== undefined) {
    nextLayout.chapter_heading_ornament_asset = patch.chapter_heading_ornament_asset;
  }
  if (patch.chapter_heading_ornament_position !== undefined) {
    nextLayout.chapter_heading_ornament_position = patch.chapter_heading_ornament_position;
  }
  if (patch.chapter_heading_ornament_height_mm !== undefined) {
    nextLayout.chapter_heading_ornament_height_mm = patch.chapter_heading_ornament_height_mm;
  }
  if (patch.chapter_heading_ornament_opacity !== undefined) {
    nextLayout.chapter_heading_ornament_opacity = patch.chapter_heading_ornament_opacity;
  }
  for (const page of PAGE_ORNAMENTS) {
    if (patch[page]) nextLayout[page] = { ...nextLayout[page], ...patch[page] };
  }
  if (patch.chapter_title_size_pt !== undefined) {
    nextLayout.chapter_title_size_pt = patch.chapter_title_size_pt;
  }
  if (patch.chapter_title_case !== undefined) nextLayout.chapter_title_case = patch.chapter_title_case;
  if (patch.chapter_title_tracking_em !== undefined) {
    nextLayout.chapter_title_tracking_em = patch.chapter_title_tracking_em;
  }
  // Core validates and uppercases the ink; a refused one rolls back with the reply.
  if (patch.accent_color !== undefined) nextLayout.accent_color = patch.accent_color?.trim() || null;
  if (patch.accent_targets) {
    nextLayout.accent_targets = { ...nextLayout.accent_targets, ...patch.accent_targets };
  }
  if (patch.chapter_label_mode !== undefined) nextLayout.chapter_label_mode = patch.chapter_label_mode;
  if (patch.chapter_label_text !== undefined) {
    nextLayout.chapter_label_text = patch.chapter_label_text?.trim() || null;
  }
  if (patch.chapter_ornament_gap_mm !== undefined) {
    nextLayout.chapter_ornament_gap_mm = patch.chapter_ornament_gap_mm;
  }
  if (patch.chapter_after_space_mm !== undefined) {
    nextLayout.chapter_after_space_mm = patch.chapter_after_space_mm;
  }
  if (patch.opening_lead_in !== undefined) nextLayout.opening_lead_in = patch.opening_lead_in;
  if (patch.opening_lead_in_words !== undefined) {
    nextLayout.opening_lead_in_words = patch.opening_lead_in_words;
  }
  if (patch.opening_lead_in_style !== undefined) {
    nextLayout.opening_lead_in_style = patch.opening_lead_in_style;
  }
  if (patch.running_head_size_pt !== undefined) {
    nextLayout.running_head_size_pt = patch.running_head_size_pt;
  }
  if (patch.running_head_case !== undefined) nextLayout.running_head_case = patch.running_head_case;
  if (patch.running_head_italic !== undefined) {
    nextLayout.running_head_italic = patch.running_head_italic;
  }
  if (patch.running_head_tracking_em !== undefined) {
    nextLayout.running_head_tracking_em = patch.running_head_tracking_em;
  }
  if (patch.running_head_recto !== undefined) nextLayout.running_head_recto = patch.running_head_recto;
  if (patch.include_title_page !== undefined) {
    nextLayout.include_title_page = patch.include_title_page;
  }
  if (patch.justify !== undefined) nextLayout.justify = patch.justify;
  if (patch.hyphenate !== undefined) nextLayout.hyphenate = patch.hyphenate;
  if (patch.widow_orphan_control !== undefined) {
    nextLayout.widow_orphan_control = patch.widow_orphan_control;
  }
  if (patch.running_headers !== undefined) nextLayout.running_headers = patch.running_headers;
  if (patch.page_number_position !== undefined) nextLayout.page_number_position = patch.page_number_position;
  if (patch.page_number_size_pt !== undefined) nextLayout.page_number_size_pt = patch.page_number_size_pt;
  if (patch.page_number_start !== undefined) nextLayout.page_number_start = patch.page_number_start;
  if (patch.page_number_first !== undefined) nextLayout.page_number_first = patch.page_number_first;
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
  const defaultFraming: PageArtworkFraming = {
    fit: 'contain',
    rotation: 'deg0',
    zoom: 1,
    offset_x: 0,
    offset_y: 0,
  };
  if (patch.title_page_asset !== undefined) {
    nextLayout.title_page_asset = patch.title_page_asset;
    if (patch.title_page_asset === null && !patch.title_page_framing) {
      nextLayout.title_page_framing = { ...defaultFraming };
    }
  }
  if (patch.title_page_framing) {
    nextLayout.title_page_framing = {
      ...(nextLayout.title_page_framing ?? defaultFraming),
      ...patch.title_page_framing,
    };
  }
  if (patch.divider_page_assets) {
    const nextDivs = { ...(nextLayout.divider_page_assets ?? {}) };
    const nextDivFramings = { ...(nextLayout.divider_page_framings ?? {}) };
    for (const [k, v] of Object.entries(patch.divider_page_assets)) {
      if (v === null) {
        delete nextDivs[k];
        delete nextDivFramings[k];
      } else {
        nextDivs[k] = v;
      }
    }
    nextLayout.divider_page_assets = nextDivs;
    nextLayout.divider_page_framings = nextDivFramings;
  }
  if (patch.divider_page_framings) {
    const nextDivFramings: Record<string, PageArtworkFraming> = {
      ...(nextLayout.divider_page_framings ?? {}),
    };
    for (const [k, v] of Object.entries(patch.divider_page_framings)) {
      if (v === null) {
        delete nextDivFramings[k];
      } else {
        nextDivFramings[k] = {
          ...(nextDivFramings[k] ?? defaultFraming),
          ...v,
        };
      }
    }
    nextLayout.divider_page_framings = nextDivFramings;
  }
  if (patch.include_end_page !== undefined) nextLayout.include_end_page = patch.include_end_page;
  if (patch.end_page_title !== undefined) nextLayout.end_page_title = patch.end_page_title;
  if (patch.end_page_subtitle !== undefined) nextLayout.end_page_subtitle = patch.end_page_subtitle;
  if (patch.end_page_asset !== undefined) {
    nextLayout.end_page_asset = patch.end_page_asset;
    if (patch.end_page_asset === null && !patch.end_page_framing) {
      nextLayout.end_page_framing = { ...defaultFraming };
    }
  }
  if (patch.end_page_framing) {
    nextLayout.end_page_framing = {
      ...(nextLayout.end_page_framing ?? defaultFraming),
      ...patch.end_page_framing,
    };
  }
  if (patch.added_pages !== undefined) {
    nextLayout.added_pages = patch.added_pages;
  }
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

  // The core's page floor is the margins plus its text block, so it moves by what the margins
  // move until the reply brings the core's own floor.
  const curLayout = cur.layout;
  return {
    ...cur,
    title: nextTitle,
    subtitle: nextSubtitle,
    author_line: nextAuthor,
    toc: nextToc,
    layout: nextLayout,
    imposition: nextImp,
    page_floor_width_mm: cur.page_floor_width_mm +
      (nextLayout.margin_inner_mm + nextLayout.margin_outer_mm) -
      (curLayout.margin_inner_mm + curLayout.margin_outer_mm),
    page_floor_height_mm: cur.page_floor_height_mm +
      (nextLayout.margin_top_mm + nextLayout.margin_bottom_mm) -
      (curLayout.margin_top_mm + curLayout.margin_bottom_mm),
  };
}

export function mergeImpositionPatch(
  base: ImpositionPatch,
  incoming: ImpositionPatch,
): ImpositionPatch {
  const merged: ImpositionPatch = { ...base, ...incoming };
  if (base.sewing_marks || incoming.sewing_marks) {
    merged.sewing_marks = { ...(base.sewing_marks ?? {}), ...(incoming.sewing_marks ?? {}) };
  }
  return merged;
}

export function applyOptimisticImposition(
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
  if (patch.creep_mode !== undefined) nextImp.creep_mode = patch.creep_mode;
  if (patch.print_offset_x_mm !== undefined) nextImp.print_offset_x_mm = patch.print_offset_x_mm;
  if (patch.print_offset_y_mm !== undefined) nextImp.print_offset_y_mm = patch.print_offset_y_mm;
  if (patch.back_offset_x_mm !== undefined) nextImp.back_offset_x_mm = patch.back_offset_x_mm;
  if (patch.back_offset_y_mm !== undefined) nextImp.back_offset_y_mm = patch.back_offset_y_mm;
  if (patch.printer_checked !== undefined) nextImp.printer_checked = patch.printer_checked;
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
      ...nextImp.sewing_marks,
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

/** Typography keys whose change can move page estimates or the tree, so the report is re-read. */
const STRUCTURE_AFFECTING_TYPO_KEYS = new Set<keyof TypographyPatch>([
  'trim_width_mm',
  'trim_height_mm',
  'page_size',
  'margin_inner_mm',
  'margin_outer_mm',
  'margin_top_mm',
  'margin_bottom_mm',
  'font_family',
  'chapter_heading_font',
  'monospace_font',
  'font_size_pt',
  'leading_pt',
  'indent_em',
  'text_direction',
  'page_direction',
  'chapter_start',
  'chapter_break_space_mm',
  'chapter_top_space_mm',
  'include_title_page',
  'title_page_asset',
  'include_end_page',
  'end_page_asset',
  'divider_page_assets',
  'chapter_heading_ornament_asset',
  'scene_break_asset',
  'drop_cap',
  'added_pages',
  'include_toc',
  'toc',
  'title',
  'subtitle',
  'author_line',
  'clear_chapter_overrides',
  'chapter_overrides',
  'keep_with_next_blocks',
]);

export function typographyNeedsStructureInspect(patch: TypographyPatch): boolean {
  return (Object.keys(patch) as Array<keyof TypographyPatch>).some(
    (k) => patch[k] !== undefined && STRUCTURE_AFFECTING_TYPO_KEYS.has(k),
  );
}

/**
 * True when the engine-side typography state differs, i.e. set_typography pushed an undo step.
 * Both sides come from the engine's own serialization, so a JSON comparison is exact.
 */
export function typographyStateDiffers(a: VolumeSettingsView, b: VolumeSettingsView): boolean {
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

export function impositionStateDiffers(a: VolumeSettingsView, b: VolumeSettingsView): boolean {
  const pick = (v: VolumeSettingsView) =>
    JSON.stringify([v.imposition, v.layout.page_direction, v.paper_caliper_mm]);
  return pick(a) !== pick(b);
}

/** A paper thickness change also moves the pages when automatic creep is active. */
export function isCaliperOnlyPatch(patch: ImpositionPatch): boolean {
  const keys = (Object.keys(patch) as Array<keyof ImpositionPatch>).filter(
    (k) => patch[k] !== undefined,
  );
  return keys.length > 0 && keys.every((k) => k === 'paper_caliper_mm');
}

const MAX_CACHED_COMPILED_VOLS = 4;
const MIB = 1024 * 1024;

export const COMPILED_PDF_CACHE_BYTE_CAP: Record<MemoryProfile, number> = {
  low_memory: 64 * MIB,
  balanced: 192 * MIB,
  fast: 384 * MIB,
};

/**
 * Enforces the active memory profile's compiled-PDF cache policy on `cache`: clears cached
 * volumes in `low_memory` mode, or evicts oldest non-active entries until total cached PDF bytes
 * fit under `COMPILED_PDF_CACHE_BYTE_CAP[memoryProfile]`.
 */
export function trimCompiledVolumeCache(
  cache: Map<number, CachedVolumeCompile>,
  memoryProfile: MemoryProfile,
  keepVolId?: number,
): void {
  if (memoryProfile === 'low_memory') {
    cache.clear();
    return;
  }
  const capBytes = COMPILED_PDF_CACHE_BYTE_CAP[memoryProfile] ?? COMPILED_PDF_CACHE_BYTE_CAP.balanced;
  let totalBytes = 0;
  for (const cached of cache.values()) {
    totalBytes += cached.compiledPdfBytes?.byteLength ?? 0;
  }
  if (totalBytes <= capBytes) return;
  // Map iterates oldest-first; drop oldest non-current volumes until total bytes fit under budget.
  for (const [vid, cached] of cache) {
    if (totalBytes <= capBytes) break;
    if (vid === keepVolId) continue;
    totalBytes -= cached.compiledPdfBytes?.byteLength ?? 0;
    cache.delete(vid);
  }
}

/**
 * Stores a volume's compiled diagnostics and PDF in a small LRU cache so switching volumes
 * does not discard an already-compiled book. Skips caching in `low_memory` mode or PDF projects,
 * and evicts the oldest non-current volume entries whenever total cached PDF bytes exceed the
 * active memory profile's heap budget.
 */
export function cacheCompiledVolume(
  cache: Map<number, CachedVolumeCompile>,
  volId: number,
  entry: CachedVolumeCompile,
  memoryProfile: MemoryProfile,
  isPdfProject: boolean,
): void {
  if (memoryProfile === 'low_memory' || isPdfProject) {
    cache.delete(volId);
    return;
  }
  cache.delete(volId);
  cache.set(volId, entry);
  while (cache.size > MAX_CACHED_COMPILED_VOLS) {
    const oldest = cache.keys().next().value;
    if (oldest === undefined) break;
    cache.delete(oldest);
  }
  trimCompiledVolumeCache(cache, memoryProfile, volId);
}
