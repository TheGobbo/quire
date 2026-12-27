import type {
  AcceptedWordsReport,
  DictionaryInfo,
  ListWordOccurrencesArgs,
  WordOccurrencesReport,
  WordReviewOptions,
  WordReviewReport,
  AppendOptions,
  ApplyReplaceManuscriptArgs,
  AssetBatchApplyReport,
  AssetBatchSelectionReport,
  AssetBatchStageReport,
  BlockAlignPatch,
  BookDiagnostics as CoreBookDiagnostics,
  ChapterPreview as CoreChapterPreview,
  ChangeOccurrence,
  CombineOptions,
  ErrorCode,
  ErrorReason,
  ExportManuscriptArgs,
  ExportManuscriptFormat,
  ExportPresetArgs,
  FontAdmissionErrorCode,
  ImpositionFormat,
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionPatch,
  ImpositionSpec,
  ImportBounds,
  ImageDiagnostic,
  ImageDpiCapsReport,
  ImageSpec,
  ImageSpecPatch,
  ChapterBreakReport,
  FindChapterBreaksArgs,
  LiteraryMergeReport,
  ManuscriptExportReport,
  SplitLiteraryResult,
  BlockRepairResult,
  MoveDirection,
  SplitPoint,
  MarkupErrorDetail,
  MemoryProfile,
  NodeId,
  NodeKind,
  NudgeReport,
  RangeUnit,
  RoomShortfall,
  StructuredError,
  PhysicalSplitSpec,
  PresetApplied,
  PresetExported,
  PresetInspection,
  PreviewPageKind,
  QuarantinedFontEntry,
  RedoReport,
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
  ReplaceReport,
  SampleWindow,
  SignaturePlan,
  SmartRule,
  SourceKind,
  SplitPreviewReport,
  StructurePolicy,
  StructureReport,
  StructuredWarning,
  TextFormat,
  TypographyCleanReport,
  TypographyPatch,
  TypographyPreviewReport,
  UndoReport,
  VolumeEstimate,
  VolumeSettingsView,
  ChapterView,
  EditBlockResult,
} from './generated/core';

export type {
  AcceptedWordsReport,
  DictionaryInfo,
  ListWordOccurrencesArgs,
  WordOccurrencesReport,
  WordReviewOptions,
  WordReviewReport,
  AcceptWordsArgs,
  SegmentScanOptions,
  WordOccurrenceItem,
  WordReviewCategory,
  WordReviewGroup,
  WordReviewReason,
  WordReviewSample,
  ActiveFontRef,
  AddedPage,
  AddedPageKind,
  AddedPagePosition,
  AddedPageStart,
  AppendOptions,
  ApplyPresetArgs,
  ApplyReplaceManuscriptArgs,
  AssetBatchApplyReport,
  AssetBatchDpi,
  AssetBatchRow,
  AccentTargets,
  AccentTargetsPatch,
  AssetBatchRowStatus,
  AssetBatchSelectionReport,
  AssetBatchStageReport,
  AssetId,
  BlankPlacement,
  BlockAlignPatch,
  BoilerplateCandidate,
  BookLanguage,
  BookPageEntry,
  BookPageFacing,
  BookPageInactiveReason,
  BookPageKey,
  BreakIssueKind,
  ChangeOccurrence,
  ChapterHeadingOrnamentPosition,
  ChapterHeadingStyle,
  ChapterLabelMode,
  ChapterLabelWord,
  ChapterMetrics,
  ChapterNeighbor,
  ChapterOverride,
  ChapterOverrideBounds,
  ChapterOverridePatch,
  ChapterSeamKind,
  ChapterStart,
  ChapterView,
  ChromeAssetAction,
  ChromeAssetMigrationItem,
  ChromeAssetPolicy,
  ClipSide,
  CollationLayout,
  CombineMode,
  CombineOptions,
  ContractBounds,
  CraftPreset,
  CreepMode,
  DiffMark,
  DiffRun,
  DiffSegment,
  DpiSeverity,
  DropCapStyle,
  DuplexMode,
  EditBlockResult,
  EditBounds,
  EndPageLines,
  ErrorCode,
  ErrorReason,
  ExportManuscriptArgs,
  ExportManuscriptFormat,
  ExportPresetArgs,
  ExportScope,
  FlipEdge,
  HistoryScope,
  PageArtworkBounds,
  PageArtworkFit,
  PageArtworkFraming,
  PageArtworkFramingPatch,
  PageDesignBounds,
  PageOrnamentBounds,
  PageOrnamentPatch,
  PageOrnamentSpec,
  PageNumberPosition,
  PageNumberStart,
  ImageAlignment,
  ImageBounds,
  ImageDiagnostic,
  ImageDpiCapsReport,
  ImageDpiMark,
  ImageHeldBy,
  ImageLimits,
  ImageOccurrenceCaption,
  ImagePlacement,
  ImageRole,
  ImageRotation,
  ImageSpec,
  ImageSpecPatch,
  ImportBounds,
  ImportSplitRule,
  ImpositionBounds,
  ImpositionFormat,
  ImpositionPatch,
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionShiftField,
  ImpositionSpec,
  ImpositionSummary,
  Inline,
  IntBound,
  LayoutBounds,
  LayoutSpec,
  LeafSplitEstimate,
  LightTableGeometry,
  LineBounds,
  LiteraryMergeReport,
  MarkBox,
  MarkLine,
  MarkLineStyle,
  MarkTone,
  ManuscriptExportReport,
  MarkupErrorDetail,
  MemoryProfile,
  NodeId,
  NodeKind,
  NodeMatchCount,
  NodeSummary,
  NodeTypographyCount,
  NudgeAction,
  NudgeBounds,
  NudgeReport,
  NumericBound,
  OpeningLeadIn,
  OpeningLeadInStyle,
  OverflowSide,
  OversizeErrorDetails,
  MarginAxis,
  MarginsHeld,
  PageDirection,
  PageFitFixes,
  PagePositioning,
  PageRangeErrorKind,
  PageSizeMode,
  PdfSourceInfo,
  PhysicalSplitSpec,
  PlacedCellGeometry,
  PlainInlineSpan,
  PlainSpanKind,
  PreambleDecision,
  PresetApplied,
  PresetAssetRef,
  PresetDirectionSpec,
  PresetDropCapSpec,
  PresetExported,
  PresetInspection,
  PresetImpositionSpec,
  PresetKeptSettings,
  PresetLayoutSpec,
  PresetPageArtworkFraming,
  PresetPageNumberStart,
  PresetTocConfig,
  PreviewFormat,
  PreviewPageKind,
  ProjectCapabilities,
  QuarantinedFontEntry,
  ReadableBlock,
  RedoReport,
  ReplaceImageConflict,
  ReplaceImageConflictPolicy,
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
  ReplaceMatchDecision,
  ReplaceMatchEvidence,
  ReplaceMatchReviewKind,
  ReplaceMatchReviewRow,
  ReplaceReport,
  RuleSamplePair,
  RunningHeadRecto,
  SampleLocationKind,
  SampleWindow,
  ScalingMode,
  SetSessionLimitsArgs,
  SettingFields,
  SewingLayout,
  SewingMarkStyle,
  SewingMarksMode,
  SewingMarksPatch,
  SewingMarksSpec,
  SheetGeometry,
  SheetMarksGeometry,
  ShortTrailingPage,
  SignaturePlan,
  SmartRule,
  SourceFormat,
  SourceKind,
  SourceRotation,
  SourceTurnSuggestion,
  SourceWritingMode,
  SpecialPageKind,
  SpecialPageMarker,
  ChapterBreakCandidate,
  ChapterBreakMatch,
  ChapterBreakNodeCount,
  ChapterBreakReport,
  ChapterBreakRule,
  FindChapterBreaksArgs,
  FormatBreakSignal,
  SplitBlockKind,
  SplitChapterFact,
  SplitChapterUnavailableReason,
  SplitLiteraryResult,
  BlockRepairResult,
  MoveDirection,
  SplitPoint,
  SplitPreviewReport,
  SplitSuggestion,
  SplitSuggestionVolume,
  SplitsMigrationStatus,
  StructureDecision,
  StructurePolicy,
  StructureReport,
  StructuredError,
  RangeUnit,
  RangeViolation,
  RoomShortfall,
  CompileBounds,
  CompileLimits,
  StructuredWarning,
  SystemFontSkipReason,
  TextAlign,
  TextCase,
  TextDirection,
  TextFormat,
  ThroughCellGeometry,
  TitlePageLines,
  TocConfig,
  TocPatch,
  TocPreviewEntry,
  TocStyle,
  TrimPreset,
  TrimPresetFit,
  TypographyCleanReport,
  TypographyDiffSample,
  TypographyPatch,
  TypographyPreviewReport,
  TypstFontSkipReason,
  UndoReport,
  VolumeChapterRef,
  VolumeEstimate,
  VolumeSettingsView,
  WarningCode,
  WarningDetail,
  WidowOrphanIssue,
} from './generated/core';

/** Settings named by `TypographyPatch` and `ImpositionPatch` field, as `SettingFields` lists them. */
export interface SettingResetFields {
  typography?: readonly (keyof TypographyPatch)[];
  imposition?: readonly (keyof ImpositionPatch)[];
}

/** Core `BookDiagnostics` plus the optional HTTP download link attached by `quire serve`. */
export type BookDiagnostics = CoreBookDiagnostics & {
  download_url?: string;
};

/** Core `ChapterPreview` plus optional per-page HTTP download links attached by `quire serve`. */
export type ChapterPreview = CoreChapterPreview & {
  page_download_urls?: string[];
};

export interface ReadChapterOptions {
  format?: TextFormat;
  includeInlines?: boolean;
  includeNeighbors?: boolean;
}

export interface EditBlockOptions {
  newText?: string;
  format?: TextFormat;
  align?: BlockAlignPatch;
  expectedStateVersion?: number;
}

/** What a reviewed text edit covers. */
export interface TextEditScope {
  captionPlacements?: boolean;
  scopeNodeIds?: number[];
  /** Only the title and text of the nodes in scope, without the chapters below them. */
  ownOnly?: boolean;
  samples?: SampleWindow;
  skip?: ChangeOccurrence[];
  only?: ChangeOccurrence[];
  dryRun: boolean;
  expectedStateVersion?: number;
}

export interface ReplaceTextOptions extends TextEditScope {
  find: string;
  /** Left out, this is a search: the report lists every match, and `dryRun` must be set. */
  replace?: string;
  caseSensitive: boolean;
  includeTitles: boolean;
  wholeWord?: boolean;
  /** Read `find` as a regular expression, and `$1` and `$$` in `replace` as a group and a dollar sign. */
  regex?: boolean;
}

export interface SmartTypographyOptions extends TextEditScope {
  /** Rules to run; omitted runs every rule. */
  rules?: SmartRule[];
}

export interface StagedBatchFilePayload {
  filename: string;
  bytes?: Uint8Array;
  mime?: string;
  declaredSizeBytes?: number;
}

export interface AssetBatchSelection {
  selectedAssetIds: string[];
  expectedStateVersion: number;
}

export interface ImposedOutput {
  pdfBytes: Uint8Array;
  outputPdfPages?: number;
  scaleFactor?: number;
  warnings: string[];
  structured_warnings?: StructuredWarning[];
  plan?: SignaturePlan;
}

export interface ExportedArchive {
  bytes: Uint8Array;
  warnings: string[];
  structured_warnings: StructuredWarning[];
}

export interface PrintExport {
  bytes: Uint8Array;
  structured_warnings: StructuredWarning[];
}

/** Request shape of an options DTO whose `structure_policy` the core defaults to `auto`. */
type WithDefaultStructurePolicy<T extends { structure_policy: StructurePolicy }> = Omit<
  T,
  'structure_policy'
> & { structure_policy?: StructurePolicy };

export type CombineInput = WithDefaultStructurePolicy<CombineOptions>;
export type AppendInput = WithDefaultStructurePolicy<AppendOptions>;

export type LiteraryMergeResult = LiteraryMergeReport;


export type ExportManuscriptInput = Partial<Omit<ExportManuscriptArgs, 'format'>> & {
  format: ExportManuscriptFormat;
};

export interface ExportedManuscript extends Omit<ManuscriptExportReport, 'bytes'> {
  bytes: Uint8Array;
  filename?: string;
}

export interface BookshelfEntry {
  project_id: string;
  /** Persists across checkpoints. A new book can reuse the same project_id. */
  book_key?: string;
  source_kind?: SourceKind;
  page_count?: number | null;
  title: string;
  authors: string[];
  volume_count: number;
  total_words: number;
  saved_at_unix: number;
  archive_bytes: number;
  checkpoints: string[];
}

export type FontUploadName = { zip: true } | { zip: false; stored_name: string; key: string };

export interface LocalAssetListing {
  /** Opaque token of the native listing shown before a library change. */
  library_revision?: string;
  fonts: string[];
  initials: string[];
  /** Stored artwork ID to letter. The engine omits names with no unambiguous letter. */
  initial_letters?: Record<string, string>;
  ornaments: string[];
  pages: string[];
  loaded_font_families: string[];
  /**
   * Family names the core parsed from each file in `fonts`, keyed by filename. A file is absent
   * when its families are unknown (a host that predates the field).
   */
  font_families?: Record<string, string[]>;
  /** Core SHA-256 digest of each file in `fonts`, keyed by filename. */
  font_digests?: Record<string, string>;
  /** Upload key to stored file, including the spellings of older library entries. */
  font_upload_targets?: Record<string, string | null>;
  /**
   * Fonts skipped after a compile crash, until Re-enable or Remove. Both clients always set it;
   * it is optional only so fixtures that predate the quarantine stay valid.
   */
  quarantined_fonts?: QuarantinedFontEntry[];
}

export interface CraftRegisterResult {
  /** Whether this upload changed the open project's archive. Older hosts omit it. */
  project_changed?: boolean;
}

export interface LibraryChange {
  changed: boolean;
  project_changed?: boolean;
}

export interface FontRemoval extends LibraryChange {
  /** The book version immediately after removing the reviewed files. */
  state_version: number;
}

export interface FontRegisterResult {
  replacedCount?: number;
  project_changed?: boolean;
  families: string[];
  filenames: string[];
  skippedVariableCount: number;
  skippedCorruptCount?: number;
  skippedCorruptNames?: string[];
}

export type RuntimeMode = 'browser_wasm' | 'local_native';

export interface BootProgress {
  loaded: number;
  total: number;
  phase: 'downloading' | 'compiling';
}

export interface RuntimeCapabilities {
  bookshelf: boolean;
  localAssets: boolean;
  localMcp: boolean;
  customThemeCss: boolean;
  canShutdown: boolean;
  draftRecovery: boolean;
}

export type AdapterErrorCode =
  | 'bookshelf_changed'
  | 'asset_library_changed'
  | 'local_asset_library_changed'
  | 'font_library_changed'
  | 'font_quarantine_storage'
  | 'io_error'
  | 'file_read_failed'
  | 'recovery_required'
  | 'internal'
  | 'payload_too_large'
  | 'forbidden'
  | 'session_expired'
  | 'session_limit'
  | 'server_busy'
  | 'request_timeout'
  | 'wasm_panic'
  | 'wasm_oom'
  | 'write_unconfirmed'
  | 'invalid_response'
  | 'network_error';

export type QuireErrorCode = ErrorCode | AdapterErrorCode | (string & {});

/** The typed fields of a core `StructuredError` beyond its code and English message. */
export type QuireErrorDetail = Omit<StructuredError, 'code' | 'message'> & {
  font_admission_code?: FontAdmissionErrorCode;
};

export class QuireError extends Error {
  readonly code?: QuireErrorCode;
  readonly detail: QuireErrorDetail;

  constructor(message: string, code?: QuireErrorCode, detail: QuireErrorDetail = {}) {
    super(message);
    this.name = 'QuireError';
    this.code = code;
    this.detail = detail;
  }
}

/** The engine refused the typed pattern itself, so the field that holds it can say why. */
export function isPatternFault(error: unknown): error is QuireError {
  return error instanceof QuireError &&
    (error.detail.reason === 'invalid_pattern' || error.detail.reason === 'pattern_too_complex');
}

// A failed upload or local read cannot have changed the engine's current project.
export class BeforeCommandError extends QuireError {
  constructor(error: unknown) {
    super(
      error instanceof Error ? error.message : String(error),
      error instanceof QuireError ? error.code : undefined,
      error instanceof QuireError ? error.detail : undefined,
    );
  }
}

const isNum = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);

/** Keeps the well-formed `StructuredError` detail fields of an untrusted wire object. */
export function parseErrorDetail(value: unknown): QuireErrorDetail {
  if (!value || typeof value !== 'object') return {};
  const v = value as Record<string, unknown>;
  const out: QuireErrorDetail = {};
  if (typeof v.reason === 'string') out.reason = v.reason as ErrorReason;
  if (typeof v.font_admission_code === 'string' && v.font_admission_code) {
    out.font_admission_code = v.font_admission_code as FontAdmissionErrorCode;
  }
  if (isNum(v.limit)) out.limit = v.limit;
  if (isNum(v.volume_id)) out.volume_id = v.volume_id;
  if (isNum(v.page) && Number.isSafeInteger(v.page) && v.page > 0) out.page = v.page;
  if (Array.isArray(v.causes)) out.causes = v.causes.filter((c) => typeof c === 'string');
  const r = v.range as Record<string, unknown> | undefined;
  if (r && typeof r.field === 'string' && isNum(r.min) && isNum(r.max)) {
    out.range = { field: r.field, min: r.min, max: r.max };
    if (typeof r.unit === 'string') out.range.unit = r.unit as RangeUnit;
    if (isNum(r.got)) out.range.got = r.got;
  }
  const o = v.oversize as Record<string, unknown> | undefined;
  if (
    o &&
    isNum(o.volume_id) &&
    isNum(o.words) &&
    isNum(o.estimated_pages) &&
    isNum(o.max_words) &&
    isNum(o.max_pages)
  ) {
    out.oversize = {
      volume_id: o.volume_id,
      words: o.words,
      estimated_pages: o.estimated_pages,
      max_words: o.max_words,
      max_pages: o.max_pages,
    };
    if (isNum(o.table_cells)) out.oversize.table_cells = o.table_cells;
    if (isNum(o.max_table_cells)) out.oversize.max_table_cells = o.max_table_cells;
  }
  const m = parseMarkupErrorDetail(v.markup);
  if (m) out.markup = m;
  const room = parseRoomShortfall(v.room);
  if (room) out.room = room;
  return out;
}

const IMPOSITION_FORMATS: readonly string[] = ['folio', 'quarto', 'octavo', 'sextodecimo'] satisfies ImpositionFormat[];

function parseRoomShortfall(value: unknown): RoomShortfall | undefined {
  if (!value || typeof value !== 'object') return undefined;
  const r = value as Record<string, unknown>;
  if (!Array.isArray(r.fields)) return undefined;
  const fields = r.fields.filter((f): f is string => typeof f === 'string');
  const pair = (p: unknown): [number, number] | null =>
    Array.isArray(p) && p.length === 2 && isNum(p[0]) && isNum(p[1]) ? [p[0], p[1]] : null;
  switch (r.kind) {
    case 'margins': {
      const margins = pair(r.margins_mm);
      const fit = pair(r.fit_margins_mm);
      return margins && fit && (r.axis === 'horizontal' || r.axis === 'vertical') &&
        isNum(r.trim_mm) && isNum(r.min_trim_mm)
        ? {
            kind: 'margins', fields, axis: r.axis, margins_mm: margins, trim_mm: r.trim_mm,
            min_trim_mm: r.min_trim_mm, fit_margins_mm: fit,
          }
        : undefined;
    }
    case 'sheet_margin':
      return isNum(r.value_mm) && isNum(r.max_mm) && isNum(r.sheet_width_mm) && isNum(r.sheet_height_mm)
        ? {
            kind: 'sheet_margin', fields, value_mm: r.value_mm, max_mm: r.max_mm,
            sheet_width_mm: r.sheet_width_mm, sheet_height_mm: r.sheet_height_mm,
          }
        : undefined;
    case 'fit_page':
      return isNum(r.room_width_mm) && isNum(r.room_height_mm) && isNum(r.floor_mm) &&
        typeof r.format === 'string' && IMPOSITION_FORMATS.includes(r.format) &&
        isNum(r.sheet_width_mm) && isNum(r.sheet_height_mm)
        ? {
            kind: 'fit_page', fields, room_width_mm: r.room_width_mm, room_height_mm: r.room_height_mm,
            floor_mm: r.floor_mm, format: r.format as ImpositionFormat,
            sheet_width_mm: r.sheet_width_mm, sheet_height_mm: r.sheet_height_mm,
          }
        : undefined;
    default:
      return undefined;
  }
}

function parseMarkupErrorDetail(value: unknown): MarkupErrorDetail | undefined {
  if (!value || typeof value !== 'object') return undefined;
  const m = value as Record<string, unknown>;
  const kind = m.kind;
  if (typeof kind !== 'string') return undefined;
  const str = (k: string) => (typeof m[k] === 'string' ? (m[k] as string) : null);
  switch (kind) {
    case 'unsupported_alias': {
      const tag = str('tag');
      const canonical = str('canonical');
      return tag !== null && canonical !== null ? { kind, tag, canonical } : undefined;
    }
    case 'unsupported_tag':
    case 'tag_attributes':
    case 'unexpected_close':
    case 'self_closing':
    case 'empty_tag':
    case 'nested_in_plain_tag':
    case 'malformed_close': {
      const tag = str('tag');
      return tag !== null ? { kind, tag } : undefined;
    }
    case 'mismatched_close': {
      const found = str('found');
      const expected = str('expected');
      return found !== null && expected !== null ? { kind, found, expected } : undefined;
    }
    case 'unclosed_tag': {
      const tag = str('tag');
      const expected = str('expected');
      return tag !== null && expected !== null ? { kind, tag, expected } : undefined;
    }
    case 'invalid_entity': {
      const entity = str('entity');
      return entity !== null ? { kind, entity } : undefined;
    }
    case 'nesting_too_deep':
      return isNum(m.max) ? { kind, max: m.max } : undefined;
    case 'closing_br':
    case 'nested_footnote':
    case 'rt_outside_ruby':
    case 'ruby_format':
    case 'unescaped_lt':
    case 'too_large':
    case 'nul_byte':
      return { kind };
    default:
      return undefined;
  }
}

export interface RuntimeInfo {
  mode: RuntimeMode;
  version: string;
  capabilities: RuntimeCapabilities;
  localMcpUrl?: string;
  customThemeCssPresent?: boolean;
  customThemeCssPath?: string | null;
  /** Runtime import bounds exported directly by `quire-core` at startup (before the first book opens). */
  importBounds?: ImportBounds;
}

export interface AssetBinary {
  /** Only explicit book illustration downloads carry a name from the current ZIP inventory. */
  export_name?: string;
  mime: string;
  bytes: Uint8Array;
}

type DictionaryMetadata = {
  id: string;
  name: string;
  language?: string;
  source?: string;
  license?: string;
};

export type DictionaryArchiveInput = Partial<DictionaryMetadata> & {
  bytes: Uint8Array;
  preferredStem?: string;
};

export type DictionaryPairInput = DictionaryMetadata & { affBytes: Uint8Array; dicBytes: Uint8Array };
export type DictionaryArchiveResult = { dictionary: DictionaryInfo; available_stems: string[] };

export interface QuireClient {
  readonly info: RuntimeInfo;
  init(): Promise<RuntimeInfo>;
  closeProject(): Promise<void>;
  dispose(): Promise<void>;

  importManuscript(
    filename: string,
    bytes: Uint8Array,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport>;
  /** Streaming/zero-copy file import: uploads `File` directly on Native or transfers once on WASM. */
  importManuscriptFile?(
    file: File,
    structurePolicy?: StructurePolicy,
  ): Promise<StructureReport>;
  importManuscripts(
    files: ReadonlyArray<{ filename: string; bytes: Uint8Array }>,
    options?: CombineInput,
  ): Promise<StructureReport>;
  appendManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: AppendInput,
  ): Promise<StructureReport>;
  importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport>;
  importPdfFile?(file: File): Promise<StructureReport>;
  loadProjectArchiveFile?(file: File): Promise<StructureReport>;
  inspectStructure(offset?: number, limit?: number): Promise<StructureReport>;
  getVolumeSettings(volumeId: number): Promise<VolumeSettingsView>;

  organizeLiteraryGroup(
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ): Promise<number>;
  ungroupLiterary(containerId: number, onWarnings?: (warnings: StructuredWarning[]) => void): Promise<number>;
  /** Sets any supplied title, kind, and print exclusion as one undo step. */
  updateNode(nodeId: number, title?: string, kind?: NodeKind, excluded?: boolean): Promise<void>;
  mergeLiteraryWithPrevious(nodeId: NodeId): Promise<LiteraryMergeResult>;
  /**
   * Splits chapters at chosen blocks in one undo step. More than one point needs the
   * `state_version` the points were chosen at. A dry run changes nothing and reports the
   * chapters the split would leave.
   */
  splitAt(
    points: SplitPoint[],
    expectedStateVersion?: number,
    dryRun?: boolean,
  ): Promise<SplitLiteraryResult>;
  /** Lists blocks that could open a chapter, judged as `splitAt` would judge them. */
  findChapterBreaks(args: FindChapterBreaksArgs): Promise<ChapterBreakReport>;

  setPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string; expectedStateVersion?: number },
  ): Promise<VolumeEstimate[]>;
  previewPhysicalSplits(
    specs: PhysicalSplitSpec[],
    opts?: { subtitlePattern?: string },
  ): Promise<SplitPreviewReport>;
  /** Sets print exclusion idempotently and returns the resulting state. */
  setNodeExcluded(nodeId: number, excluded: boolean): Promise<boolean>;
  setNodesExcluded(nodeIds: number[], excluded: boolean, expectedStateVersion?: number): Promise<number>;
  autoSplitVolumes(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
    expectedStateVersion?: number;
  }): Promise<VolumeEstimate[]>;
  previewAutoSplits(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<SplitPreviewReport>;

  readChapter(
    nodeId: number,
    offset?: number,
    limit?: number,
    options?: ReadChapterOptions,
  ): Promise<ChapterView>;
  editBlock(
    nodeId: number,
    blockIndex: number,
    patch: string | EditBlockOptions,
  ): Promise<EditBlockResult>;
  splitParagraph(nodeId: number, blockIndex: number, charOffset: number, expectedStateVersion?: number): Promise<BlockRepairResult>;
  joinParagraph(nodeId: number, blockIndex: number, expectedStateVersion?: number): Promise<BlockRepairResult>;
  moveFigure(nodeId: number, blockIndex: number, direction: MoveDirection, expectedStateVersion?: number): Promise<BlockRepairResult>;
  deleteBlock(
    nodeId: number,
    blockIndex: number,
    expectedStateVersion?: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<void>;
  deleteBlocks(
    nodeId: number,
    blockIndices: number[],
    expectedStateVersion?: number,
    onWarnings?: (warnings: StructuredWarning[]) => void,
  ): Promise<number>;
  replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport>;
  applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport>;

  listDictionaries(): Promise<DictionaryInfo[]>;
  installDictionaryArchive(input: DictionaryArchiveInput): Promise<DictionaryArchiveResult>;
  installDictionaryPair(input: DictionaryPairInput): Promise<{ dictionary: DictionaryInfo }>;
  removeDictionary(id: string): Promise<{ removed: boolean; id: string }>;
  reviewWords(options: WordReviewOptions, dictionaryId?: string | null): Promise<WordReviewReport>;
  listWordOccurrences(args: ListWordOccurrencesArgs, dictionaryId?: string | null): Promise<WordOccurrencesReport>;
  acceptWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport>;
  removeAcceptedWords(words: string[], expectedStateVersion?: number): Promise<AcceptedWordsReport>;
  listAcceptedWords(filter?: string): Promise<AcceptedWordsReport>;

  undo(expectedStateVersion?: number): Promise<UndoReport>;
  redo(expectedStateVersion?: number): Promise<RedoReport>;

  inspectImages(volumeId: number): Promise<ImageDiagnostic[]>;
  configureImage(assetId: string, patch: ImageSpecPatch): Promise<ImageSpec>;
  setImageDpiCaps(enabled: boolean): Promise<ImageDpiCapsReport>;
  replaceBookAsset(
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    mime?: string,
    volumeId?: number,
  ): Promise<ImageDiagnostic>;
  stageBookAssetBatchZip(
    filename: string,
    bytes: Uint8Array,
    volumeId?: number,
  ): Promise<AssetBatchStageReport>;
  stageBookAssetBatchFiles(
    files: StagedBatchFilePayload[],
    volumeId?: number,
  ): Promise<AssetBatchStageReport>;
  previewBookAssetBatch(batchId: string, selection: AssetBatchSelection): Promise<AssetBatchSelectionReport>;
  applyBookAssetBatch(
    batchId: string,
    opts?: Partial<AssetBatchSelection>,
  ): Promise<AssetBatchApplyReport>;
  discardBookAssetBatch(batchId?: string): Promise<boolean>;
  exportBookAssetsZip(): Promise<Uint8Array>;
  getAssetBytes(assetId: string, category?: 'initials' | 'ornaments' | 'pages'): Promise<AssetBinary>;
  /** A blocked preview or an asset removed during thumbnail loading returns null. */
  getAssetPreview(
    assetId: string,
    category?: 'initials' | 'ornaments' | 'pages',
    signal?: AbortSignal,
  ): Promise<AssetBinary | null>;
  getCompiledPdf?(volumeId: number): Promise<Uint8Array>;
  setMemoryProfile?(profile: MemoryProfile): Promise<void>;
  setMaxCompilePagesOverride?(maxPages: number | null): Promise<void>;
  onAssetStorageFailure?(listener: (reason?: 'quarantine') => void): () => void;
  onFatalReset?(listener: (rawError: string, code?: string) => void): () => void;
  onSessionLost?(listener: (rawError: string) => void): () => void;
  /** Native libraries and browser font decisions can change this book without a local edit. */
  onLibraryChange?(listener: (bookChanged: boolean) => void): () => void;
  checkLibrary?(): Promise<void>;

  setTypography(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<VolumeSettingsView>;
  previewTypographyImpact(
    volumeId: number,
    patch: TypographyPatch,
    opts?: { expectedStateVersion?: number },
  ): Promise<TypographyPreviewReport>;
  setImposition(volumeId: number, patch: ImpositionPatch): Promise<VolumeSettingsView>;
  /**
   * Puts the named settings back to the book's defaults in one undo step. Settings already at
   * their default change nothing.
   */
  resetSettings(volumeId: number, fields: SettingResetFields): Promise<VolumeSettingsView>;
  previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
    sourceVolumeId?: number,
  ): Promise<ImpositionPreviewResult>;
  nudgeTrailingPages(opts: {
    volumeId: number;
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
    expectedStateVersion?: number;
  }): Promise<NudgeReport>;

  previewChapterSvg(
    volumeId: number,
    nodeId?: number,
    maxPages?: number,
    pageOffset?: number,
    allowUnassigned?: boolean,
    pageKind?: PreviewPageKind,
    addedPageId?: string,
  ): Promise<ChapterPreview>;
  compileBook(
    volumeId: number,
    opts?: { fetchPdf?: boolean },
  ): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array | null }>;
  imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput>;
  exportAllSignaturesZip(volumeId: number): Promise<PrintExport>;
  exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<PrintExport>;
  calibrationSheetPdf(volumeId?: number): Promise<Uint8Array>;

  exportProjectArchive(): Promise<Uint8Array>;
  exportProjectArchiveWithReport(): Promise<ExportedArchive>;
  exportManuscript(args: ExportManuscriptInput): Promise<ExportedManuscript>;
  exportPreset(args?: Partial<ExportPresetArgs>): Promise<PresetExported>;
  inspectPreset(presetJson: string): Promise<PresetInspection>;
  applyPreset(
    presetJson: string,
    opts?: { volumeId?: number | null; applyDirection?: boolean },
  ): Promise<PresetApplied>;
  stageReplaceManuscript(
    filename: string,
    bytes: Uint8Array,
    options?: Partial<ReplaceManuscriptStageOptions>,
  ): Promise<ReplaceManuscriptStageReport>;
  applyReplaceManuscript(args: ApplyReplaceManuscriptArgs): Promise<StructureReport>;
  discardReplaceManuscript(stageId?: string): Promise<boolean>;
  loadProjectArchive(filename: string, bytes: Uint8Array): Promise<StructureReport>;

  registerUserFont(
    filename: string,
    bytes: Uint8Array,
    overwrite?: boolean,
    expectedLibraryRevision?: string,
  ): Promise<FontRegisterResult>;
  normalizeFontFilename?(filename: string, headerBytes?: Uint8Array): Promise<FontUploadName>;
  ornamentUploadId(filename: string, typed: string, existing: string[]): Promise<string | null>;
  identifyInitials(names: string[]): Promise<Record<string, string>>;
  registerCraftAsset(
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    overwrite?: boolean,
    expectedLibraryRevision?: string,
  ): Promise<CraftRegisterResult>;
  listLocalAssets(): Promise<LocalAssetListing>;
  /** Lifts the crash quarantine of one font, matched by filename or SHA-256 digest. */
  reenableQuarantinedFont(idOrDigest: string, expectedLibraryRevision?: string): Promise<LibraryChange>;
  /** Removes a reviewed group of library files without deleting fonts embedded in books. */
  removeFonts?(
    filenames: readonly string[],
    expectedLibraryRevision?: string,
    expectedStateVersion?: number,
  ): Promise<FontRemoval>;
  removeLocalAsset?(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
    expectedLibraryRevision?: string,
  ): Promise<LibraryChange>;

  saveCustomThemeCss?(
    cssText: string,
  ): Promise<{ custom_theme_css_present: boolean; custom_theme_css_path?: string }>;
  deleteCustomThemeCss?(): Promise<boolean>;

  /** PNG for one visible book, read without opening the saved project. */
  getBookshelfCover?(projectId: string, signal?: AbortSignal, bookKey?: string): Promise<Uint8Array | null>;
  listBookshelf?(): Promise<BookshelfEntry[]>;
  saveToBookshelf?(projectId?: string, label?: string): Promise<BookshelfEntry>;
  openFromBookshelf?(projectId: string, checkpoint?: string, bookKey?: string): Promise<StructureReport>;
  downloadBookshelfArchive?(projectId: string, checkpoint?: string, bookKey?: string): Promise<Uint8Array>;
  deleteFromBookshelf?(projectId: string, bookKey?: string): Promise<boolean>;

  getTraces(clear?: boolean): Promise<unknown>;
  shutdownServer?(): Promise<void>;
}
