import type { ProblemEntry } from '@/client/diagnosticReport';
import type { SelectionPick } from './selection';
import type { TutorialProgress } from '@/features/tutorial/progress';
import type { BrowserDraftStore } from '@/client/draftStore';
import type { Shelf, ShelfEntry, ShelfUsage } from '@/client/shelf';
import type {
  AcceptedWordsReport,
  DictionaryInfo,
  AppendInput,
  ApplyReplaceManuscriptArgs,
  AssetBatchApplyReport,
  AssetBatchStageReport,
  BookDiagnostics,
  BootProgress,
  ChapterBreakReport,
  ChapterBreakRule,
  OversizeErrorDetails,
  ChapterOverridePatch,
  ChapterPreview,
  ChapterView,
  CombineInput,
  DiffRun,
  EditBlockOptions,
  EditBlockResult,
  ExportManuscriptInput,
  ExportPresetArgs,
  FontRegisterResult,
  FontUploadName,
  ImageDiagnostic,
  ImageOccurrenceCaption,
  ImageSpecPatch,
  ImposedOutput,
  ImpositionPatch,
  LocalAssetListing,
  ManuscriptExportReport,
  MemoryProfile,
  NodeKind,
  NudgeReport,
  PhysicalSplitSpec,
  PresetApplied,
  PresetExported,
  PrintExport,
  ProjectCapabilities,
  QuireClient,
  QuireError,
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
  ReplaceReport,
  ReplaceTextOptions,
  RuntimeInfo,
  SegmentScanOptions,
  SettingResetFields,
  SmartRule,
  SmartTypographyOptions,
  SplitLiteraryResult,
  MoveDirection,
  SplitPoint,
  StructureReport,
  StructuredWarning,
  TextFormat,
  TypographyCleanReport,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import type { ReleaseManifest } from '@/client/version';
import type { I18nContextValue } from '@/i18n';
import type { ToastNotice } from '@/ui';
import type { ImposedSheetsMeta, RenderedSheets } from './renderedSheets';

/** File holds book-level commands; each other tab works on one canvas view (`ribbonTabs.ts`). */
export type RibbonTabId = 'file' | 'manuscript' | 'design' | 'print';
export type CanvasViewMode = 'spread' | 'edit' | 'imposed';
export type InspectorTabId = 'trailing' | 'widows' | 'images' | 'overrides' | 'warnings';
export type LeftPaneTab = 'literary' | 'physical';
export type ProofingTool = 'smart' | 'find' | 'words' | 'chapters';
export type AppRoute = 'studio' | 'download';
export type BusyKind = 'structural' | 'preview';
export type ManuscriptDownload = ManuscriptExportReport & { filename: string };

/** A Settings section another surface can open directly. */
export type SettingsFocus = 'diagnostics' | 'memory';

export interface SpotlightTarget {
  selector: string;
  label?: string;
}

/** Imposed sheets an Imposed PDF export decided its preflight from, for its download to reuse. */
export interface HeldExportImposed {
  output: ImposedOutput;
  gen: number;
  volId: number;
}

/**
 * Where closing Impose Options or Page & Paper leads: back to the check of the file it was opened
 * from.
 */
export interface PrintCheckReturn {
  returnToPrintCheck?: boolean;
  delivery?: SignaturesDelivery;
}

/** A Signatures download: one signature's PDF or the ZIP of all of them. */
export type SignaturesDelivery =
  | { type: 'signature'; signatureIndex: number }
  | { type: 'all_signatures_zip' };

/** Non-default download target gated by the export preflight (e.g. Signatures downloads). */
export type ExportPreflightDelivery = SignaturesDelivery & {
  /** Absent until the initial safety checks allow rendering the requested file. */
  file?: PrintExport;
};

/**
 * An open export preflight. An Imposed PDF preflight holds the sheets it decided from, so every
 * exit that closes it releases them.
 */
export interface ExportPreflightState {
  kind: 'reading' | 'imposed';
  imposed?: HeldExportImposed;
  /** Present when confirming the preflight delivers a Signatures export instead of the full PDF. */
  delivery?: ExportPreflightDelivery;
}

/** Only the findings follow the reader into the Inspector. Release the download bytes. */
export interface InspectorPrintReport {
  target: number | 'zip';
  warnings: StructuredWarning[];
}

/** A nested dialog must preserve the route that opened Book Options. */
type BookOptionsReturn = boolean | { returnToProofing: true };

/**
 * `returnToBookOptions` reopens Book Options when Book Pages closes. `openTab` is the settings tab
 * shown first, when it is not Text.
 */
export type PageDesignTarget = (
  | { kind: 'title_page' }
  | { kind: 'divider_page'; nodeId: number; title: string }
  | { kind: 'added_page'; id: string }
  | { kind: 'end_page' }
) & {
  returnToBookOptions?: BookOptionsReturn;
  openTab?: 'artwork' | 'ornament';
};

export interface LibraryOptions {
  initialTab?: 'fonts' | 'initials' | 'ornaments' | 'pages' | 'dictionaries';
  returnToProofing?: boolean;
  returnToBookOptions?: BookOptionsReturn;
  returnToPageDesign?: PageDesignTarget;
}

/**
 * Workspace dialogs that never stack: opening one replaces the active one, and closing a kind
 * that is not active does nothing. Each is opened from the workspace or handed off by a dialog
 * that closes itself first. Settings, the Bookshelf, Combine Manuscripts, and confirmation alerts
 * stay separate because a toast action or a window drop can open them over one of these.
 */
export type StudioModal =
  | { kind: 'proofing'; tool: ProofingTool }
  | { kind: 'exportManuscript' }
  | { kind: 'preset' }
  | { kind: 'replaceSource' }
  /**
   * `returnToBookOptions` reopens Book Options when Assets closes; `returnToPageDesign` reopens
   * Book Pages on the page it left.
   */
  | ({ kind: 'assets'; returnToBookOptions: BookOptionsReturn } & LibraryOptions)
  | { kind: 'images'; target?: { assetId: string; occurrenceKey?: string } }
  | { kind: 'bookOptions'; returnToProofing?: true }
  /**
   * Page & Paper: the sheet, fold, fit and binding of any book, and the page size, text direction
   * and margins of a manuscript. `returnToPrintCheck` works as it does for Impose Options.
   */
  | { kind: 'pagePaper'; returnToPrintCheck?: true; delivery?: SignaturesDelivery }
  /**
   * `returnToPrintCheck` asks for the same file again when it closes, which opens its check:
   * Print Sheets PDF, or the Signatures download `delivery` names.
   */
  | { kind: 'imposeOptions'; returnToPrintCheck?: true; delivery?: SignaturesDelivery }
  /** `view: 'map'` opens on the map of every signature, for a way in that promises it. */
  | { kind: 'signatures'; view?: 'map' }
  | { kind: 'pageDesign'; target: PageDesignTarget }
  | { kind: 'organize' }
  /** Split into Books, with an optional suggested pages-per-book target. */
  | { kind: 'splitBooks'; targetPages?: number }
  | { kind: 'commandPalette' }
  /** Edit Section for one chapter or container, which need not be the selected one. */
  | { kind: 'renameNode'; nodeId: number }
  /** Group Chapters, with `anchorNodeId` checked in its sibling list when given. */
  | { kind: 'groupNodes'; anchorNodeId: number | null; memberIds?: number[] }
  | { kind: 'tutorialConfirm' }
  | { kind: 'tutorialRemove' };

export type StudioModalKind = StudioModal['kind'];

export interface EditTextMark {
  /** Stable occurrence key (`${nodeId}:${blockIndex ?? 'title'}:${ordinal}`). */
  key: string;
  nodeId: number;
  blockIndex: number | null;
  ordinal: number;
  leaf?: readonly number[];
  start: number;
  end: number;
  plainStart?: number | null;
  plainEnd?: number | null;
  /**
   * The whole text of the change when the dry run read it. Text view draws a block's marks only
   * while every change still finds its text, so an edit or apply that moves or changes marked text
   * hides the block's marks until the rescan. An edit that leaves the same characters at every
   * marked offset (repeated text) still passes until then.
   */
  expect?: string;
  /**
   * The core's replacement for the whole change, for the After preview.
   * `''` is a deletion, and a match of a search has none.
   */
  after?: string;
  /** Where `after` goes when it is not all text of this leaf, addressed as `leaf` is. */
  runs?: readonly DiffRun[];
  /** The change begins on an earlier leaf, which draws its result. */
  continuation?: boolean;
  skipped: boolean;
  current: boolean;
}

export interface EditToolState {
  /** Unset follows the book language. An empty string explicitly turns off spelling checks. */
  wordDictionaryId?: string;
  wordChecks: SegmentScanOptions;
  wordFilter: string;
  /** Session-only. Remember the cursor for Undo and the rank for paged rescans. */
  wordSkips: Array<{ key: string; rank: number; occurrence: number; version: number }>;
  wordSelectedKey: string | null;
  /** Restore a selection past Load more, or its successor if a fix removed the group. */
  wordGroupIndex: number;
  wordOccurrenceIndex: number;
  /** Restore the draft only on the same word and revision. Initial exclusions aren't manual edits. */
  returnToWords?: {
    draft: { key: string; value: string; version: number };
    skippedKeys: readonly string[];
  };
  findQuery: string;
  replaceText: string;
  caseSensitive: boolean;
  wholeWord: boolean;
  /** The find text is a regular expression, and the replacement can refer to its groups. */
  regex: boolean;
  includeTitles: boolean;
  scope: 'manuscript' | 'book' | 'chapter';
  /** Rules currently enabled for Smart Typography (all 7 enabled by default). */
  enabledRules: SmartRule[];
  /** Skipped occurrence keys (`${nodeId}:${blockIndex ?? 'title'}:${ordinal}`) for the active scan. */
  skippedKeys: string[];
  /** Chapter title announced when a rescan had to drop stale skips after an edit/apply. */
  skipsResetChapter: string | null;
  /** Current occurrence in the proofing dialog or ribbon search. */
  currentOccurrenceKey: string | null;
  /** A step can revisit the same hit after the reader has scrolled away. */
  findStep: number;
  /** Match counts per node ID (including container subtree sums) shown as badges in LeftPane. */
  nodeMatchCounts: Record<number, number>;
  /** Review marks for the active chapter, keyed by block index or title. */
  activeChapterMarks: Record<number, EditTextMark[]> & { title?: EditTextMark[] };
  /** Monotonic token bumped by manual Rescan or after block edits/undo/redo. */
  rescanToken: number;
  /** Node ID for targeted per-node automatic rescan, or `null` for full-scope rescan. */
  rescanNodeId: number | null;

}

/** Which kind of rule finds chapter breaks: the tag of a `ChapterBreakRule`. */
export type ChapterBreakRuleKind =
  | 'chapter_label'
  | 'numeral'
  | 'starts_with'
  | 'headings'
  | 'format'
  | 'regex';

/**
 * Split Chapters review. Candidates are keyed `${node_id}:${block_index}`; every available
 * candidate is checked unless its key is in `excludedKeys`.
 */
export interface SplitToolState {
  rule: ChapterBreakRule;
  /** The last rule of each kind, so switching back restores the typed prefix or pattern. */
  rulesByKind: Partial<Record<ChapterBreakRuleKind, ChapterBreakRule>>;
  /** Longest block text that text and format rules read; set from `ContractBounds` on open. */
  maxChars: number | null;
  includeHeadings: boolean;
  excludedKeys: string[];
  /** Identity of the latest requested scan (rule, limits, scope and book version). */
  scanKey: string | null;
  scanPending: boolean;
  /** Only a refusal of the expression itself belongs on the input. */
  scanError: { message: string; pattern: boolean } | null;
  scanReport: ChapterBreakReport | null;
  /** The chapters the checked candidates would leave, from a dry run of `splitAt`. */
  dryRunReport: SplitLiteraryResult | null;
  dryRunPending: boolean;
  dryRunError: string | null;
  /** Candidate the reader last jumped to, highlighted in the list and the Text view. */
  activeCandidateKey: string | null;
}

export interface InspectorPeekItem {
  kind: 'spread' | 'text';
  /** Original finding index when several rows can refer to the same paragraph or page. */
  row?: number;
  page?: number;
  nodeId?: number;
  blockIndex?: number;
}

export interface BreakCue {
  /** Restarts the mark when the same spread is asked for again. */
  token: number;
  /** The marked list itself. Imposing replaces the diagnostics around it but keeps the list. */
  lines: BookDiagnostics['widows_and_orphans'];
  page: number;
  nodeId: number | null;
}

export interface InspectorPeekState {
  /** Reveal the last finding visited on return. */
  section?: InspectorTabId;
  items: InspectorPeekItem[];
  index: number;
}

export interface StagedImageBatch {
  report: AssetBatchStageReport;
  discard: () => Promise<boolean>;
}

export type ApplyBookAssetBatchResult =
  | { ok: true; report: AssetBatchApplyReport }
  | { ok: false; code?: string };

export type ApplyReplaceManuscriptResult = { ok: true } | { ok: false; code?: string };

export type CompileState = 'idle' | 'compiling' | 'imposing' | 'ready' | 'error';

export interface TestPrintReport {
  filename: string;
  warnings: string[];
}

export interface FontUploadItem {
  file: File;
  key?: string;
  /** A reviewed filename, null for an ambiguous target, or absent for an unapproved upload. */
  existing?: string | null;
}

export type RegisterFontOutcome =
  | { status: 'ok'; result: FontRegisterResult }
  | { status: 'conflict'; message: string }
  | { status: 'rejected'; error: unknown };

/** A follow-up edit can use only the revision acknowledged by its predecessor. */
export interface BookEditGuard {
  expectedStateVersion: number;
  onApplied: (version: number) => void;
  /** Stop the sequence and describe the incomplete operation after a stale or uncertain write. */
  onInterrupted?: () => string;
}

/* Only an active field that can show the reason can acknowledge delivery. */
export type FieldRefusal = (message: string, field?: string) => boolean | void;
export type TypographyResolver = (ok: boolean, message?: string, field?: string) => boolean;

export interface PendingTypography {
  guard?: BookEditGuard;
  gen: number;
  patch: TypographyPatch;
  preview: 'live' | 'onClose' | 'off';
  /** Keep a compiled book compiled in place instead of dropping back to Quick Preview. */
  recompile?: boolean;
  /** Settings shown before this queue entry's first optimistic apply (rollback fallback). */
  snapshot: VolumeSettingsView | null;
  /** Only independent calls can be separated after an atomic validation refusal. */
  intents: Array<{ patch: TypographyPatch; resolvers: TypographyResolver[] }>;
}

export interface PendingImposition {
  delivery: 'staged' | 'released' | 'immediate';
  /** The field owns its draft until accepted, including any validation message. */
  onInvalid?: (message: string) => void;
  gen: number;
  patch: ImpositionPatch;
  snapshot: VolumeSettingsView | null;
  /** Resolvers for callers whose patches were merged into this pending entry. */
  resolvers: Array<(ok: boolean) => void>;
}

export interface TextDraft {
  value: string;
  format: TextFormat;
  /** Preserve this draft separately if another writer moves or replaces its block. */
  target?: { count: number; kind: string };
}

/** Read-only, tab-local copies from retired sessions. No write target. */
export interface DetachedTextDraft extends Pick<TextDraft, 'format' | 'value'> {
  id: string;
  bookTitle: string;
  chapterTitle: string;
  blockIndex: number | null;
  submitted: boolean;
}

export interface InspectorNudgeMeta {
  projectGen: number;
  volumeId: number;
  layoutSig: string;
  trailingSig: string;
  overrideSig: string;
  totalPages: number;
  shortCount: number;
  totalSheets: number;
  maxLeading: number;
  maxTracking: number;
}

export interface InspectorNudgeState {
  report: NudgeReport;
  meta: InspectorNudgeMeta;
}

export interface InspectorSeedOverride {
  nodeId: number;
  leadingDeltaPt: number;
  trackingEm: number;
  token: number;
}

// A one-field patch keeps its identity when a different input is edited during a save.
type InspectorOverrideDraft = {
  [Field in keyof ChapterOverridePatch]: Pick<ChapterOverridePatch, Field>;
};
type InspectorOverrideDrafts = Record<number, InspectorOverrideDraft>;

export interface StudioState {
  ready: boolean;
  bootProgress: BootProgress | null;
  initError: Error | string | null;
  serverStopped: boolean;
  /** Resolved as soon as the `/api/info` probe completes, before WASM finishes booting. */
  detectedRuntimeMode: RuntimeInfo['mode'] | null;
  runtime: RuntimeInfo | null;
  client: QuireClient | null;

  route: AppRoute;
  /** True when `/download` was opened from inside the Studio rather than visited directly. */
  downloadOpenedFromStudio: boolean;
  ribbonTab: RibbonTabId;
  /** Ribbon shows only its tab row (more room for the canvas); remembered per browser. */
  ribbonCollapsed: boolean;
  /** Phone Variant A tab sheet open state (ephemeral, never stored; reload starts closed). */
  ribbonSheetOpen: boolean;
  canvasView: CanvasViewMode;
  leftPaneTab: LeftPaneTab;
  leftPaneOpen: boolean;
  /** Null in a wide layout. In drawer mode, remembers whether to restore the pinned pane. */
  leftPaneBeforeNarrowing: boolean | null;
  inspectorOpen: boolean;
  /** Phone inspector peek state: sheet steps aside into bottom-slot return bar. */
  inspectorPeek: InspectorPeekState | null;
  /** Stored inspector scroll offset restored when returning from peek. */
  inspectorScrollTop: number;
  /** True while a phone block editor holds the 36px bottom slot with its key bar. */
  phoneKeyBarActive: boolean;
  /** Collapsible sections currently expanded in the Craft Inspector dock / phone sheet. */
  inspectorOpenSections: InspectorTabId[];
  /** True once the inspector has been opened in this project (preserves user's open set). */
  inspectorHasOpened: boolean;
  /** One-shot reveal target scrolled and focused when an opener jumps to a section. */
  inspectorReveal: { section: InspectorTabId; token: number; item?: InspectorPeekItem; changedOverrides?: true } | null;
  inspectorPrintReport: (InspectorPrintReport & { volumeId: number; version: number }) | null;
  /** Persisted nudge limits (null = use `ContractBounds` default). */
  inspectorNudgeMaxLeading: number | null;
  inspectorNudgeMaxTracking: number | null;
  /** Persisted dry-run or applied nudge report with invalidation metadata. */
  inspectorNudgeState: InspectorNudgeState | null;
  /** One-shot override editor seed when Tune is clicked on a trailing row with a preview delta. */
  inspectorSeedOverride: InspectorSeedOverride | null;
  /** Unapplied per-chapter override drafts preserved across chapter switches and dock toggles. */
  inspectorOverrideDrafts: InspectorOverrideDrafts;
  /** True while the single-flight typography patch queue is flushing. */
  typographyPending: boolean;
  impositionPending: boolean;
  /** True when a differing imposition patch landed over existing sheets not yet re-imposed. */
  reimposeOwed: boolean;
  /** The open workspace dialog, if any (see `StudioModal`). */
  activeModal: StudioModal | null;
  /** App-level; may stack over `activeModal` when an error toast's "Details" opens it. */
  settingsOpen: boolean;
  /** Read-only help can sit above a draft or Settings without replacing its owner. */
  formatGuideOpen: boolean;
  themeWrite: 'upload' | 'reset' | null;
  /** May stack over `activeModal` when the draft-storage-full toast's "Manage" opens it. */
  bookshelfOpen: boolean;
  editTool: EditToolState;
  dictionaries: DictionaryInfo[];
  acceptedWords: AcceptedWordsReport | null;
  splitTool: SplitToolState;
  spotlight: SpotlightTarget | null;
  exportPreflight: ExportPreflightState | null;
  selectedImageAssetId: string | null;
  smartTypographyCount: number;
  /** Incremented every time an imposed PDF is downloaded for the active book; reset on load or close. */
  exportedImposedPdfCount: number;
  /** Whether non-printing fold/trim/margin guides are shown in canvas views (persisted). */
  showPrintGuides: boolean;
  /** Monotonic generation counter bumped on every project load, close, or worker reset. */
  projectGen: number;
  /** The engine may already hold the incoming book while the outgoing controls are visible. */
  openingProject: boolean;
  /** Monotonic version counter bumped whenever book or craft asset bytes change (replace, undo, redo, load). */
  assetVersion: number;

  structure: StructureReport | null;
  /**
   * Undo or Redo alone wrote `structure`. An Undo depth that rises without it is a new change,
   * from this client or another.
   */
  structureFromHistory: boolean;
  isPdfProject: boolean;
  /** Engine-declared capabilities for the open project (all false when no book is open). */
  capabilities: ProjectCapabilities;
  treeLimit: number;
  activeVolumeId: number;
  /** Book the user clicked while structural work is renumbering books; cleared once it opens or is superseded. */
  pendingVolumeId: number | null;
  volumeSettings: VolumeSettingsView | null;
  selectedNodeId: number | null;
  activeChapter: ChapterView | null;
  images: ImageDiagnostic[];
  localAssets: LocalAssetListing | null;
  pendingAssetWrites: Record<'fonts' | 'initials' | 'ornaments' | 'pages', number>;
  bookshelf: ShelfEntry[];
  shelfUsage: ShelfUsage | null;
  activeShelfDocId: string | null;

  /** Output requests still waiting for edits, settings or the native library. */
  printPreparations: number;
  compileState: CompileState;
  lastError: string | null;
  lastOversizeError: OversizeErrorDetails | null;
  lastToast: string | null;
  dryRunSummary: string | null;
  diagnostics: BookDiagnostics | null;
  compiledPdfBytes: Uint8Array | null;
  imposedOutput: RenderedSheets | null;
  chapterPreview: ChapterPreview | null;
  activeSpreadPage: number;
  /** Marks the widows and orphans on the open spread. Any navigation or new layout retires it. */
  breakCue: BreakCue | null;
  activeSheetIndex: number;

  recoveredDraft: ShelfEntry | null;
  toasts: ToastNotice[];

  /** Plain-language label of a structural/heavy operation in flight. */
  structuralBusyLabel: string | null;
  /** Plain-language label of a chapter-open or quick-preview operation in flight. */
  previewBusyLabel: string | null;
  /** A background preview is queued or rendering, without blocking work on visible pages. */
  quickPreviewPending: boolean;
  /** True whenever any structural mutation (labeled or unlabeled) is in flight. */
  structuralBusy: boolean;
  /** Derived (`structuralBusyLabel ?? previewBusyLabel`) for progress bar, status bar, and overlay. */
  busyLabel: string | null;
  /** First page of the spread shown in the Quick Chapter Preview. */
  previewSpreadPage: number;
  /**
   * 0-based step the open tutorial shows, `TUTORIAL_STEP_COUNT` for its finish card, or null while
   * the tutorial is closed.
   */
  tutorialStep: number | null;
  /** Persisted guided-tutorial record, or null when none (or an invalid one) is stored. */
  tutorialProgress: TutorialProgress | null;
  /** Incremented every time the tutorial starts or resumes, so its step checks start over. */
  tutorialRunId: number;
  /**
   * The open book is the tutorial book: set when the tutorial starts or resumes, or when the book
   * the tutorial record names opens, and cleared whenever a book loads or closes. Local Native
   * moves the record to a library id on Save to Library while `activeShelfDocId` keeps the draft
   * id, so an id comparison alone loses the book.
   */
  tutorialBookOpen: boolean;
  /** One-shot block highlight from diff jumps; `scrolled` prevents re-scrolling on remount. */
  focusedBlock: { nodeId: number; blockIndex: number; token: number; scrolled: boolean; reviewDraft?: boolean } | null;
  /** One-shot reading-position scroll target when syncing Spread -> Text (no diff-highlight ring). */
  pendingTextScrollBlock: { nodeId: number; blockIndex: number; token: number } | null;
  textScrollPositions: Record<number, { top: number; first: number }>;
  textSelection: { nodeId: number; indices: number[] } | null;
  /** The visible blocks in this scope may already differ from the engine. */
  textRewrite: number | 'all' | null;
  savingText: Record<string, TextDraft>;
  /** Non-null when the Combine Manuscripts dialog/sheet is open with ordered source files. */
  pendingCombineFiles: File[] | null;
  /** Non-null when opening another book or closing the current book would discard unsaved edits. */
  pendingReplace: {
    kind: 'replace' | 'close';
    title: string;
    incomingName?: string;
    restoringCheckpoint?: boolean;
    browserReason?: 'text' | 'storage' | 'deleted';
  } | null;
  /** Failed operations this session, newest first (in memory only; shown in Settings → Diagnostics). */
  problemLog: ProblemEntry[];
  /** Settings section to reveal when the dialog opens (e.g. from an error toast's "Details"). */
  settingsFocus: SettingsFocus | null;
  /** `volumeId:words` of an oversize warning the user dismissed (reappears if the volume changes). */
  dismissedOversize: string | null;
  /** Last `release.json` fetched this session (Settings update check or `/download`). */
  latestRelease: ReleaseManifest | null;
  /** Whether Local Native checks `release.json` once a day on startup (persisted, default true). */
  autoCheckUpdates: boolean;
  /** User-configurable memory vs speed profile synced to the engine & PDF canvas. */
  memoryProfile: MemoryProfile;
  /** Opt-in single-volume page limit override (`null` = profile default, `0` = unlimited, `> 0` = custom page cap). */
  maxCompilePagesOverride: number | null;
  /** Most recently created literary container (with monotonic token so LeftPane expands it once). */
  lastGroupedNode: { id: number; token: number } | null;
  savingProject: boolean;
  /** A browser import needs its first shelf write even before the first edit. */
  browserSave: 'pending' | 'saved' | 'failed' | 'deleted' | null;
  /** True when the open project has uncommitted text drafts or edits since load or last save. */
  hasUnsavedChanges: boolean;
  /** Uncommitted block-editor drafts keyed by `${nodeId}:${blockIndex}` so view switches never lose work. */
  textDrafts: Record<string, TextDraft>;
  detachedTextDrafts: DetachedTextDraft[];
  /** Chapter-wide default editing format for newly opened blocks in Text view (`plain` or `markup`). */
  textEditFormat: TextFormat;
  /** Inline validation errors keyed by `${nodeId}:${blockIndex}` (e.g. invalid canonical markup). */
  textBlockErrors: Record<string, string>;
}

export interface StudioActions {
  setMemoryProfile: (profile: MemoryProfile) => Promise<boolean>;
  setMaxCompilePagesOverride: (maxPages: number | null) => Promise<boolean>;
  setShowPrintGuides: (show: boolean) => void;
  discardDetachedTextDraft: (id: string) => boolean;
  setTextDraft: (key: string, draft: TextDraft | string | null) => void;
  setTextEditFormat: (format: TextFormat) => void;
  clearTextBlockError: (key: string) => void;
  setTextScrollTop: (projectGen: number, nodeId: number, top: number, first?: number) => void;
  setTextReadingBlock: (
    projectGen: number,
    nodeId: number,
    blockIndex: number,
    fromUser?: boolean,
  ) => void;
  clearPendingTextScroll: (token: number) => void;
  jumpToTextDraft: () => Promise<void>;
  applyTextDraft: (key: string) => Promise<boolean>;
  setTextSelection: (selection: { nodeId: number; indices: number[] } | null) => void;
  markFocusedBlockScrolled: (token: number) => void;
  /** Close Book: asks first (pendingReplace.kind 'close') when edits or drafts would be lost. */
  requestCloseProject: () => void;
  /** Closes the open book immediately, resetting every book-scoped view, dialog and timer. */
  closeProject: () => Promise<void>;
  setRoute: (route: AppRoute) => void;
  /** Syncs route state from browser history (popstate) without calling pushState. */
  syncRouteFromLocation: (pathname: string) => void;
  /** Brings a ribbon tab forward and always expands a collapsed ribbon. */
  setRibbonTab: (tab: RibbonTabId, opts?: { syncPosition?: boolean }) => void;
  setRibbonCollapsed: (collapsed: boolean) => void;
  setRibbonSheetOpen: (open: boolean) => void;
  setPhoneKeyBarActive: (active: boolean) => void;
  setInspectorPeek: (peek: InspectorPeekState | null) => void;
  setInspectorScrollTop: (top: number) => void;
  returnToInspectorFromPeek: () => void;
  setCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => void;
  /**
   * Canvas view switcher (TopBar): each view selects its own tab (Text → Manuscript, Spread →
   * Design, Sheets → Print; `ribbonTabs.ts`). For imported PDFs, Design is disabled, so Spread
   * keeps the current tab. Never auto-imposes.
   */
  switchCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => void;
  setLeftPaneTab: (tab: LeftPaneTab) => void;
  setLeftPaneOpen: (open: boolean) => void;
  /** Restore the pinned navigator preference after leaving drawer mode. */
  fitLeftPaneToWidth: (wide: boolean) => void;
  setInspectorOpen: (open: boolean) => void;
  setInspectorTab: (tab: InspectorTabId) => void;
  openInspector: (opts?: {
    sections?: InspectorTabId[];
    addSections?: InspectorTabId[];
    reveal?: InspectorTabId;
    /** Scroll to the changed rows without moving focus into a chapter editor. */
    changedOverrides?: true;
    printReport?: InspectorPrintReport;
  }) => void;
  toggleInspectorSection: (section: InspectorTabId) => void;
  /**
   * Sets the expanded sections without opening the inspector and marks it as opened before, so
   * the next open keeps exactly these sections instead of expanding every one with findings.
   */
  setInspectorSections: (sections: InspectorTabId[]) => void;
  clearInspectorReveal: () => void;
  setInspectorNudgeLimits: (maxLeading: number | null, maxTracking: number | null) => void;
  setInspectorNudgeState: (entry: InspectorNudgeState | null) => void;
  seedInspectorOverride: (
    seed: { nodeId: number; leadingDeltaPt: number; trackingEm: number } | null,
  ) => void;
  setInspectorOverrideDraft: (nodeId: number, patch: ChapterOverridePatch) => void;
  clearInspectorOverrideDrafts: (submitted: InspectorOverrideDrafts, nodeId?: number) => void;
  setSettingsOpen: (open: boolean) => void;
  setFormatGuideOpen: (open: boolean) => void;
  setBookshelfOpen: (open: boolean) => void;
  setExportManuscriptOpen: (open: boolean) => void;
  setPresetDialogOpen: (open: boolean) => void;
  setReplaceSourceOpen: (open: boolean) => void;
  setAssetsOpen: (
    open: boolean,
    options?: LibraryOptions,
  ) => void;
  /** Opening the Illustrations gallery re-reads the image list first. */
  setImagesModalOpen: (open: boolean, focusAssetId?: string | null, focusOccurrenceKey?: string) => void;
  setBookOptionsOpen: (
    open: boolean,
    options?: { returnToProofing?: boolean },
  ) => void;
  /**
   * Any book: a PDF gets the paper and how its pages fit the sheet, a manuscript also its page
   * size, text direction and margins.
   */
  setPagePaperOpen: (open: boolean, options?: PrintCheckReturn) => void;
  setImposeOptionsOpen: (open: boolean, options?: PrintCheckReturn) => void;
  setSignaturesDialogOpen: (open: boolean, options?: { view: 'map' }) => void;
  /** Opens Edit Section for `nodeId`, or closes it with `null`. */
  setRenameNodeTarget: (nodeId: number | null) => void;
  /** Opens Group Chapters around `anchorNodeId` (the selected chapter by default), or closes it. */
  setGroupNodesOpen: (open: boolean, anchorNodeId?: number | null, memberIds?: number[]) => void;
  setPageDesignTarget: (
    target: PageDesignTarget | null,
    opts?: { skipReturnToBookOptions?: boolean },
  ) => void;
  /**
   * Moves an open Book Pages dialog to another page. Changes nothing when Book Pages is not the
   * active dialog, so a write that finishes after it closed never reopens it over another dialog.
   */
  retargetPageDesign: (target: PageDesignTarget) => void;
  fixReviewWord: (findQuery: string, replaceWith: string, review?: { version: number; skippedKeys: string[] }) => void;
  refreshDictionaries: () => Promise<boolean>;
  installDictionaryArchive: (input: Parameters<QuireClient['installDictionaryArchive']>[0]) =>
    Promise<Awaited<ReturnType<QuireClient['installDictionaryArchive']>> | null>;
  installDictionaryPair: (input: Parameters<QuireClient['installDictionaryPair']>[0]) => Promise<{ dictionary: DictionaryInfo } | null>;
  removeDictionary: (id: string) => Promise<{ removed: boolean; id: string } | null>;
  refreshAcceptedWords: () => Promise<boolean>;
  reconcileWordReviewVersion: (observedVersion: number) => Promise<void>;
  acceptWords: (words: string[], version: number) => Promise<AcceptedWordsReport | null>;
  removeAcceptedWords: (words: string[], version: number) => Promise<AcceptedWordsReport | null>;
  setProofingTool: (tool: ProofingTool | null) => void;
  patchEditTool: (patch: Partial<EditToolState>) => void;
  triggerEditToolRescan: (nodeId?: number | null) => void;
  /** Opens the Split Chapters review beside the Text view (manuscripts only). */
  openSplitChapters: () => void;
  /** Sets the rule and rescans; the previous rule's checks no longer apply. */
  setSplitRule: (rule: ChapterBreakRule) => void;
  setSplitMaxChars: (maxChars: number) => void;
  setSplitIncludeHeadings: (include: boolean) => void;
  /**
   * Lists the blocks the rule matches in the review scope. Skips a scan identical to the latest
   * one unless `force`. A reply that a newer scan or another book superseded is dropped.
   */
  scanChapterBreaks: (opts?: { force?: boolean }) => Promise<void>;
  /** Checks or unchecks candidates by key and plans the split they leave with a dry run. */
  checkSplitCandidates: (keys: readonly string[], checked: boolean) => void;
  setSplitActiveCandidate: (key: string | null) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  pulseSpotlight: (selector: string, label?: string) => void;
  clearSpotlight: () => void;
  requestExportPdf: (kind: 'reading' | 'imposed') => Promise<void>;
  confirmExportPreflight: () => Promise<void>;
  cancelExportPreflight: () => void;
  setSelectedImageAssetId: (assetId: string | null) => void;
  setActiveSpreadPage: (page: number) => void;
  /** Jump to a page of the compiled book, leaving any excluded chapter preview. */
  jumpToSpreadPage: (page: number, nodeId?: number, blockIndex?: number) => void;
  /** Mark every widow and orphan on the open spread, again if it is already marked. */
  showBreakLines: () => void;
  setActiveSheetIndex: (idx: number) => void;
  jumpToSignature: (signature: number) => Promise<void>;
  setPreviewSpreadPage: (page: number) => void;
  setOrganizeOpen: (open: boolean) => void;
  openSplitEditor: (targetPages?: number) => Promise<void>;
  closeSplitEditor: () => void;
  requestTutorial: () => void;
  setTutorialConfirmOpen: (open: boolean) => void;
  setTutorialRemoveOpen: (open: boolean) => void;
  startTutorial: () => Promise<void>;
  /**
   * Reopens the in-progress tutorial book at its saved step, from the shelf or from its recovered
   * draft, or restarts when the book is gone.
   */
  resumeTutorial: () => Promise<boolean>;
  /**
   * Deletes the working copy of the tutorial in progress and its record, closing it first when it
   * is the open book. Local Native library saves stay. False when the tutorial stays in place.
   */
  removeTutorial: () => Promise<boolean>;
  /** Closes the tutorial and marks the stored tutorial record done. */
  finishTutorial: () => void;
  confirmPendingReplace: (choice: 'discard' | 'save') => Promise<boolean>;
  cancelPendingReplace: () => void;
  setTutorialStep: (step: number | null) => void;
  setDismissedOversize: (key: string | null) => void;
  setLatestRelease: (manifest: ReleaseManifest | null) => void;
  setAutoCheckUpdates: (enabled: boolean) => boolean;
  pushToast: (
    tone: ToastNotice['tone'],
    message: string,
    action?: ToastNotice['action'],
    opts?: Pick<ToastNotice, 'onDismiss' | 'persistent'>,
  ) => number;
  openDiagnostics: () => void;
  /** Opens Settings on the section that holds `focus`. */
  openSettingsAt: (focus: SettingsFocus) => void;
  setSettingsFocus: (focus: SettingsFocus | null) => void;
  clearProblemLog: () => void;
  dismissToast: (id: number) => void;
  setToastsPaused: (paused: boolean) => void;

  /** Resolves `true` when the manuscript (EPUB, Word .docx, Markdown, plain text, or HTML) was imported. */
  importManuscript: (file: File) => Promise<boolean>;
  /** Opens the shared Combine Manuscripts dialog/sheet for 2+ selected/dropped files. */
  openCombineImport: (files: File[]) => void;
  /** Closes the Combine Manuscripts dialog/sheet without importing. */
  closeCombineImport: () => void;
  /** Combines multiple literary manuscripts in order into a fresh active project. */
  importManuscripts: (files: File[], options?: CombineInput) => Promise<boolean>;
  /** Appends one literary manuscript onto the open project without renumbering existing nodes. */
  appendManuscript: (
    file: File,
    options?: AppendInput,
    canReceive?: (state: StudioState) => boolean,
  ) => Promise<boolean>;
  /** Resolves `true` when the pre-typeset PDF was imported. */
  importPdf: (file: File) => Promise<boolean>;
  /** Sniffs magic bytes/extension for dropped manuscripts, PDFs, `.quire` archives, or extensionless files. */
  importDroppedFile: (file: File) => Promise<void>;
  /** Handles 1 dropped/picked file normally or opens CombineImportBody for 2+ files. */
  importDroppedFiles: (
    files: FileList | readonly File[],
    canReceive?: (state: StudioState) => boolean,
  ) => Promise<void>;
  loadArchive: (file: File) => Promise<void>;
  exportArchive: () => Promise<boolean>;
  /** Exports the active literary manuscript (EPUB 3, DOCX, Markdown, or Typst bundle); returns report or null on error/abort. */
  exportManuscript: (args: ExportManuscriptInput) => Promise<ManuscriptDownload | null>;
  /** Exports a portable `.quire-preset.json` craft recipe and triggers a file download. */
  exportPreset: (args?: Partial<ExportPresetArgs>) => Promise<PresetExported | null>;
  /** Validates and applies a `.quire-preset.json` onto one or all physical volumes in one undo step. */
  applyPreset: (
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ) => Promise<PresetApplied | null>;
  /** Stages a literary manuscript replacement and returns the exact dry-run migration report. */
  stageReplaceManuscript: (
    filename: string,
    bytes: Uint8Array,
    options?: Partial<ReplaceManuscriptStageOptions>,
  ) => Promise<ReplaceManuscriptStageReport | null>;
  /** Commits the staged manuscript replacement atomically and refreshes structure, settings, and preview. */
  applyReplaceManuscript: (args: ApplyReplaceManuscriptArgs) => Promise<ApplyReplaceManuscriptResult>;
  /** Discards any currently staged manuscript replacement, or only `stageId` when provided. */
  discardReplaceManuscript: (stageId?: string) => Promise<void>;
  /** Opens the recovered draft (or the named one); true once it is the open book. */
  restoreDraft: (draftId?: string) => Promise<boolean>;
  discardDraft: (draftId?: string) => Promise<void>;

  loadMoreTreeNodes: () => Promise<void>;
  /**
   * When `structure.tree_truncated`, re-reads the whole literary tree so every chapter's metadata
   * is in `structure.tree`. Resolves the complete report (or the current one when already whole).
   */
  loadAllTreeNodes: () => Promise<StructureReport | null>;
  selectVolume: (volumeId: number) => Promise<void>;
  /**
   * Selects a chapter. In Spread view it doubles as a table of contents: a compiled volume jumps
   * to the chapter's first page, otherwise the chapter is previewed. `atEnd` opens that preview
   * on the chapter's last page instead of its first.
   */
  selectNode: (
    nodeId: number,
    switchToEdit?: boolean,
    opts?: { atEnd?: boolean; stayOnCanvas?: boolean; occurrence?: ImageOccurrenceCaption },
  ) => Promise<void>;
  jumpToBlock: (nodeId: number, blockIndex: number, forCurrentMatch?: () => boolean) => Promise<void>;
  excludeBoilerplate: () => Promise<void>;
  setNodeExcluded: (target: number | readonly number[], excluded: boolean, sourceVersion?: number) => Promise<boolean>;
  toggleKeepWithNext: (nodeId: number, blockIndex: number) => Promise<void>;
  loadPreviewWindow: (
    pageOffset: number,
    opts?: { maxPages?: number; targetSpreadPage?: number; forSelection?: boolean },
  ) => Promise<void>;
  loadMoreBlocks: (edge?: 'before' | 'after') => Promise<void>;
  jumpToPageChapter: (pageNumber: number) => Promise<void>;

  updateTypography: (
    patch: TypographyPatch,
    autoPreview?: boolean,
    opts?: { recompileIfCompiled?: boolean; volumeId?: number; guard?: BookEditGuard; onInvalid?: FieldRefusal },
  ) => Promise<boolean>;
  stageImposition: (patch: ImpositionPatch) => void;
  updateImposition: (patch: ImpositionPatch, onInvalid?: (message: string) => void) => Promise<boolean>;
  /**
   * Puts the named settings of the active book back to its defaults in one core command and one
   * undo step, after every edit already sent or staged. Names already at their default are left
   * out. True once the core confirmed it, or when nothing was left to reset.
   */
  resetSettings: (fields: SettingResetFields) => Promise<boolean>;
  compileActiveVolume: (opts?: { preservePage?: boolean }) => Promise<BookDiagnostics | null>;
  imposeActiveVolume: () => Promise<RenderedSheets | null>;
  downloadSignaturePdf: (signatureIndex: number) => Promise<void>;
  downloadAllSignaturesZip: () => Promise<void>;
  downloadTestPrint: (opts: { page: number; imposedSheet: boolean; nodeId?: number }) => Promise<TestPrintReport | null>;
  downloadReadingPdf: () => Promise<void>;
  downloadCalibrationSheet: () => Promise<void>;

  editBlock: (
    nodeId: number,
    blockIndex: number,
    patch: string | EditBlockOptions,
  ) => Promise<EditBlockResult | null>;
  deleteBlock: (nodeId: number, blockIndex: number) => Promise<boolean>;
  deleteBlocks: (nodeId: number, indices: number[]) => Promise<boolean>;
  /** `onPatternFault` takes a refusal of the typed pattern in place of the error notice. */
  replaceText: (
    opts: ReplaceTextOptions,
    onPatternFault?: (error: QuireError) => void,
  ) => Promise<ReplaceReport | null>;
  applySmartTypography: (opts: SmartTypographyOptions) => Promise<TypographyCleanReport | null>;

  undo: (expectedStateVersion?: number) => Promise<void>;
  redo: () => Promise<void>;
  /**
   * Undoes every change above Undo history depth `depth`, as one operation with one notice, so
   * Redo brings each change back. Refuses while text drafts wait or history no longer reaches
   * that depth. `failed` leaves the book at whatever state the engine reports.
   */
  rewindHistory: (depth: number) => Promise<'done' | 'refused' | 'failed'>;

  checkSplitSource: (sourceVersion: number) => Promise<void>;
  setPhysicalSplits: (
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
    sourceVersion?: number,
  ) => Promise<boolean>;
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
  ) => Promise<boolean>;
  ungroupLiterary: (containerId: number) => Promise<boolean>;
  updateNode: (
    nodeId: number,
    title?: string,
    kind?: NodeKind,
    excluded?: boolean,
    onInvalid?: FieldRefusal,
  ) => Promise<boolean>;
  /** Appends a leaf chapter to its preceding leaf sibling and selects the result. */
  mergeNodeWithPrevious: (nodeId: number) => Promise<boolean>;
  splitParagraph: (nodeId: number, blockIndex: number, charOffset: number, stateVersion: number) => Promise<boolean>;
  joinParagraph: (nodeId: number, blockIndex: number, stateVersion: number) => Promise<boolean>;
  moveFigure: (nodeId: number, blockIndex: number, direction: MoveDirection, stateVersion: number) => Promise<boolean>;
  /**
   * Starts chapters at the given blocks in one undo step. More than one point needs the
   * `state_version` they were chosen at (the open book's by default). Toasts only on success.
   */
  splitChaptersAt: (points: SplitPoint[], expectedStateVersion?: number) => Promise<boolean>;

  configureImage: (assetId: string, patch: ImageSpecPatch) => Promise<boolean>;
  setImageDpiCaps: (enabled: boolean) => Promise<boolean>;
  replaceBookAsset: (assetId: string, file: File) => Promise<ImageDiagnostic | null>;
  stageBookAssetBatch: (files: File[], signal: AbortSignal) => Promise<StagedImageBatch | null>;
  applyBookAssetBatch: (
    batchId: string,
    opts?: { selectedAssetIds?: string[]; expectedStateVersion?: number },
  ) => Promise<ApplyBookAssetBatchResult>;
  downloadBookAsset: (assetId: string) => Promise<void>;
  downloadAllBookAssetsZip: () => Promise<void>;
  showImageInView: (
    assetId: string,
    view: 'edit' | 'spread',
    targetNodeId?: number | null,
    occurrenceKey?: string | null,
  ) => Promise<void>;
  nudgeTrailingPages: (opts: {
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
    expectedStateVersion?: number;
  }, onApplied?: (before: StudioStore) => void) => Promise<NudgeReport | null>;

  refreshAssets: () => Promise<void>;
  normalizeFontFilename: (file: File) => Promise<FontUploadName | null>;
  registerUserFont: (
    file: File,
    overwrite?: boolean,
    opts?: { silent?: boolean; libraryRevision?: string },
  ) => Promise<RegisterFontOutcome | null>;
  registerUserFontsBatch: (
    items: FontUploadItem[],
    opts?: { libraryRevision?: string; current?: () => boolean },
  ) => Promise<FontUploadItem[] | null>;
  registerCraftAsset: (
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    file: File,
    overwrite?: boolean,
    opts?: { onConflict?: () => void; libraryRevision?: string },
  ) => Promise<boolean>;
  registerCraftAssetsBatch: (
    category: 'initials' | 'ornaments' | 'pages',
    items: Array<{ assetId: string; file: File }>,
    overwrite?: boolean | ReadonlySet<string>,
    opts?: { onConflicts?: (conflictIds: string[]) => void; libraryRevision?: string; current?: () => boolean },
  ) => Promise<string[]>;
  /**
   * Removes `assetIds` from the library as one change; `name` labels the toast. True only when
   * the host removed every id.
   */
  removeLocalAssets: (
    category: keyof StudioState['pendingAssetWrites'],
    assetIds: readonly string[],
    name: string,
    opts?: { libraryRevision?: string; guard?: BookEditGuard; deferSuccess?: boolean },
  ) => Promise<boolean>;
  /**
   * Lifts the crash quarantine of one font (filename or digest); `displayName` labels the toast.
   * True only when the host re-enabled it.
   */
  reenableQuarantinedFont: (idOrDigest: string, displayName: string) => Promise<boolean>;
  /** Deletes a quarantined font from the library, the open book, and the quarantine list. */
  removeQuarantinedFont: (idOrDigest: string, displayName: string, libraryRevision?: string) => Promise<boolean>;
  setCustomThemeCss: (file: File | null) => Promise<boolean>;

  refreshBookshelf: () => Promise<void>;
  saveProject: (focusedDraftKey?: string) => Promise<boolean>;
  saveToBookshelf: (projectId?: string, label?: string) => Promise<boolean>;
  openFromBookshelf: (
    id: string,
    opts?: { checkpoint?: string; asCopy?: boolean; bookKey?: string },
  ) => Promise<boolean>;
  downloadFromBookshelf: (id: string, bookKey?: string) => Promise<boolean>;
  deleteFromBookshelf: (id: string, bookKey?: string) => Promise<boolean>;

  getTraces: (clear?: boolean) => Promise<unknown>;
  shutdownLocalServer: () => Promise<boolean>;
  retryConnect: () => void;
  /** Connects the active client (called by StudioProvider on mount or tests). */
  connectClient: (isCancelled?: () => boolean) => Promise<void>;
}

export type StudioStore = StudioState & StudioActions;

export type I18nBridge = Pick<I18nContextValue, 't' | 'tp'> &
  Partial<Pick<I18nContextValue, 'formatNumber'>>;

export interface ThemeBridge {
  attachNativeThemeCss: (supported: boolean) => void;
  reloadNativeThemeCss: () => void;
}

export interface StorageLike {
  getItem: (key: string) => string | null;
  setItem: (key: string, value: string) => void;
  removeItem: (key: string) => void;
}

export interface StudioDeps {
  createClient: (
    onBootProgress?: (progress: BootProgress) => void,
    onModeDetected?: (mode: RuntimeInfo['mode']) => void,
  ) => Promise<QuireClient>;
  browserDraftStore: BrowserDraftStore;
  localStorage: StorageLike | null;
  sessionStorage: StorageLike | null;
  triggerDownload: (bytes: Uint8Array, filename: string, mime: string) => void;
  fetchTutorialFile: () => Promise<File>;
  getPathname: () => string;
  pushPathname: (path: string) => void;
  getViewportWidth: () => number;
  i18n: I18nBridge;
  theme: ThemeBridge;
}

/** Cached compiled output per volume so switching between already-compiled books stays instant. */
export interface CachedVolumeCompile {
  diagnostics: BookDiagnostics;
  compiledPdfBytes: Uint8Array | null;
  activeSpreadPage: number;
}

/**
 * Identifies which view owns the live reading position for one physical book, plus which views
 * have already synced to it. Live coordinates stay on state (`selectedNodeId`, `activeChapter`,
 * `textReadingBlockByNode`, `previewSpreadPage`, `activeSpreadPage`, `(imposedOutput, activeSheetIndex)`).
 */
export type NavAuthorityKind = 'chapter_pick' | 'text' | 'spread' | 'preview' | 'imposed';

export interface NavAuthority {
  kind: NavAuthorityKind;
  volumeId: number;
  synced: {
    edit: boolean;
    spread: boolean;
    imposed: boolean;
  };
}

/** Per-store mutable coordination state (timers, in-flight queues, sequence guards). */
export interface StudioRuntime {
  toastSeq: number;
  toastTimers: Map<number, ReturnType<typeof setTimeout>>;
  toastDeadlines: Map<number, { remainingMs: number; startedAt: number }>;
  toastPaused: boolean;
  problemSeq: number;
  shelf: Shelf | null;
  /** Monotonic counter bumped whenever structure is marked unknown or a project transitions. */
  structureReadEpoch: number;
  /** Project generation whose live structure/asset size is unknown after a failed follow-up read. */
  structureUnknownGen: number | null;
  /** `structureReadEpoch` at which live structure was last marked unknown. */
  structureUnknownEpoch: number;
  /** True when the latest browser autosave failed with `full`; clears once saved or project changes. */
  draftBlockedByFull: boolean;
  /** True after a peer Browser Storage entry was deleted while full, prompting autosave on dialog close. */
  shelfCapacityFreed: boolean;
  /** Project generation for which the storage-full warning toast has already been shown. */
  draftFullWarnedGen: number | null;
  nativeLargeDraftWarning: { projectGen: number; id: number } | null;
  /** Monotonic sequence bumped on explicit shelf saves, deletes, and project transitions to drop stale autosaves. */
  draftWriteSeq: number;
  editorWrites: Set<Promise<unknown>>;
  /** Monotonic sequence guarding concurrent shelf listings from overwriting newer state. */
  shelfRefreshSeq: number;
  /** Monotonic sequence guarding concurrent Native recovery-draft refreshes. */
  nativeRecoveryRefreshSeq: number;
  imposeTimer: ReturnType<typeof setTimeout> | null;
  imposeSeq: number;
  /** Monotonic sequence so only the latest Reading or Imposed PDF export request proceeds. */
  exportRequestSeq: number;
  spotlightTimer: ReturnType<typeof setTimeout> | null;
  typoPendingByVol: Map<number, PendingTypography[]>;
  typoInFlight: boolean;
  typoInFlightGen: number | null;
  typoWaiters: Array<() => void>;
  impPendingByVol: Map<number, PendingImposition[]>;
  impInFlight: boolean;
  impInFlightGen: number | null;
  impWaiters: Array<() => void>;
  compiledByVol: Map<number, CachedVolumeCompile>;
  importSeq: number;
  textNavSeq: number;
  navAuthority: NavAuthority | null;
  /** Lightweight sheet pass metadata retained across Low Memory `imposedOutput` release (zero PDF bytes). */
  lastImposedMeta: ImposedSheetsMeta | null;
  /** True only while the active book remains at its untouched opening before explicit user navigation. */
  bookOpeningUntouched: boolean;
  textScrollToken: number;
  textReadingBlockByNode: Map<number, number>;
  /** Opening baseline text/markup captured when a text draft starts, for save conflict checks. */
  textDraftBases: Map<string, { text: string; markup: string | null }>;
  importQueue: Promise<unknown>;
  /** Includes loading the first preview after the incoming project is published. */
  opening: Promise<boolean> | null;
  explicitSave: Promise<boolean> | null;
  pendingReplace: ((choice: 'discard' | 'save') => Promise<boolean>) | null;
  lastProblem: { raw: string; message: string; at: number } | null;
  togglingExclude: Set<number>;
  loadingMoreBlocks: Set<string>;
  pendingPreviewRefresh: boolean;
  pendingReimpose: boolean;
  editRevision: number;
  savedRevision: number;
  savedUndoDepth: number | null;
  lastUndoDepth: number | null;
  /** A new or detached book has no entry. A lost native reply may have bound one. */
  savedShelfEntry: Pick<ShelfEntry, 'id' | 'bookKey'> | 'unknown' | null;
  structuralBusyStack: string[];
  previewBusyStack: string[];
  unlabeledStructuralCount: number;
  /** Works in flight that renumber the books or take the selection, and the book picks waiting for them. */
  bookChanges: number;
  bookChangeWaiters: Array<() => void>;
  assetFailureUnsub: (() => void) | null;
  fatalUnsub: (() => void) | null;
  sessionLostUnsub: (() => void) | null;
  libraryUnsub: (() => void) | null;
  disposed: boolean;
}

/** Internal cross-slice methods wired during store construction (never exported to UI). */
export interface StoreInternals {
  handleLibraryChange: (bookChanged: boolean) => void;
  /** No promise for a local chapter. A switch returns null if another pick wins. */
  switchBookForNode: (nodeId: number) => Promise<SelectionPick | null> | null;
  flushImposition: () => void;
  resetWorkspaceState: (nextCompileState: CompileState) => void;
  syncAfterProjectLoad: (
    report: StructureReport,
    preferredVolId?: number,
    opts?: {
      preserveDocId?: string;
      savedShelfEntry?: StudioRuntime['savedShelfEntry'];
      skipInitialDraft?: boolean;
      markUnsaved?: boolean;
    },
  ) => Promise<boolean>;
  /**
   * Reconciles a structural edit with the latest user pick. A printed chapter determines
   * its book, with `volId` as a fallback for an excluded chapter or a PDF.
   */
  refreshStructureAndSettings: (
    volId?: number,
    limit?: number,
    opts?: {
      /** The write moved through history, or its outcome is unknown: the dirty flag follows the depth. */
      fromHistory?: boolean;
      /** The depth may not match the saved one: an unconfirmed write, or another writer joined the move. */
      historyEvicted?: boolean;
      /** Re-read a failed structural refresh without counting the same edit twice. */
      recovery?: boolean;
      selectResult?: { started: SelectionPick; nodeId: number };
      changedChapters?: readonly number[];
      fallbackNodeId?: number | null;
      removedNodeId?: number | null;
    },
  ) => Promise<StructureReport | null>;
  /** Serializes project loads; `isLatest` turns false once a newer load or a close starts. */
  enqueueImport: (fn: (isLatest: () => boolean) => Promise<boolean>) => Promise<boolean>;
  /** Asks before replacing a book with unsaved work (resolving false); otherwise runs `action`. */
  guardReplaceOrRun: (
    incomingName: string | undefined,
    action: () => Promise<boolean>,
    options?: { stillRequested?: () => boolean; checkpointBookId?: string },
  ) => Promise<boolean>;
  cancelQueuedPreview: () => void;
  refreshQuickPreview: (volId: number, nodeId: number | null) => Promise<void>;
  /**
   * Resolves when the running preview render loop ends, follow-up renders included: at once when
   * none runs, and after the render in hand when the store is disposed while it waits.
   */
  previewSettled: () => Promise<void>;
  scheduleQuickPreview: (volId: number, nodeId: number | null, delayMs?: number) => void;
  invalidateCompiled: (
    refreshPreview?: boolean,
    volId?: number,
    nodeId?: number | null,
  ) => Promise<void>;
  scheduleAutoImpose: (volId: number, delayMs?: number) => void;
  requireLayoutRead: () => void;
  ensureBookSelection: () => boolean | Promise<boolean>;
  ensureLayoutSettings: () => Promise<boolean>;
  refreshLoadedChapter: (client: QuireClient) => Promise<void>;
  /** Prepare a single commit for the view and its reading position, if there is a position to sync. */
  syncReadingPosition: (
    fromView: CanvasViewMode,
    toView: CanvasViewMode,
  ) => ((view: SliceStatePatch) => void) | undefined;
  openChapterForPage: (
    nodeId: number,
    page: number,
    startPage: number,
    endPage: number,
    opts?: { switchView?: boolean; authToAck?: NavAuthority | null },
  ) => Promise<void>;
}

/** Selection keys owned exclusively by `selection.ts`. */
export type SelectionKeys =
  | 'selectedNodeId'
  | 'activeChapter'
  | 'chapterPreview'
  | 'activeVolumeId';

/**
 * Partial store update allowed outside `selection.ts`. Maps every key in `SelectionKeys` to
 * `never` so TypeScript rejects any direct slice write to selection state.
 */
export type SliceStatePatch = Partial<Omit<StudioStore, SelectionKeys>> & {
  [K in SelectionKeys]?: never;
};

export type SliceSet = (
  partial: SliceStatePatch | ((state: StudioStore) => StudioStore | SliceStatePatch),
  replace?: false,
) => void;

export type StoreSet = (
  partial:
    | StudioStore
    | Partial<StudioStore>
    | ((state: StudioStore) => StudioStore | Partial<StudioStore>),
  replace?: false,
) => void;

export type StoreGet = () => StudioStore;
