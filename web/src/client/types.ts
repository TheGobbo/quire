export type SourceKind = 'epub' | 'pdf';

export interface PdfSourceInfo {
  page_count: number;
  page_width_mm: number;
  page_height_mm: number;
  max_page_width_mm?: number;
  max_page_height_mm?: number;
  mixed_page_sizes?: boolean;
}

export type NodeKind =
  | 'front_matter'
  | 'part'
  | 'volume'
  | 'book'
  | 'chapter'
  | 'back_matter';

export type PageDirection = 'ltr' | 'rtl';
export type TextDirection = 'ltr' | 'rtl';
export type SourceWritingMode = 'horizontal_ltr' | 'horizontal_rtl' | 'vertical_rl';
export type ChapterStart = 'recto' | 'next_page' | 'same_page';
export type ChapterHeadingStyle = 'centered' | 'left' | 'ornamental';
export type FolioPosition = 'bottom_center' | 'bottom_outer' | 'top_outer';
export type TocStyle = 'classic' | 'clean' | 'compact';
export type FlipEdge = 'short_edge' | 'long_edge';
export type ImpositionFormat = 'folio' | 'quarto' | 'octavo' | 'sextodecimo';
export type DuplexMode = 'duplex' | 'manual_duplex' | 'fronts_only' | 'backs_only';
export type ScalingMode = 'original' | 'fit';
export type PagePositioning = 'spine_aligned' | 'centered';
export type MarkTone = 'black' | 'dark_gray' | 'light_gray';
export type MarkLineStyle = 'solid' | 'dashed' | 'dotted';
export type SewingMarkStyle = 'crosshair' | 'tick' | 'micro_dot';
export type SewingMarksMode = 'none' | 'spine_outside' | 'signature_center' | 'all_folios';
export type BlankPlacement =
  | 'all_at_back'
  | 'split'
  | 'more_in_front'
  | 'more_in_back'
  | 'all_at_front';
/** Quarter turn for imported PDF pages before placement; odd/even are source page numbers. */
export type SourceRotation = 'none' | 'cw90' | 'ccw90' | 'odd_cw_even_ccw' | 'odd_ccw_even_cw';

export interface SewingMarksSpec {
  mode: SewingMarksMode;
  stations: number;
  margin_mm: number;
  tape_width_mm: number;
  style?: SewingMarkStyle;
}

export interface SewingMarksPatch {
  mode?: SewingMarksMode;
  stations?: number;
  margin_mm?: number;
  tape_width_mm?: number;
  style?: SewingMarkStyle;
}
export type ImagePlacement = 'inline' | 'full_page_plate' | 'hidden';
export type DpiSeverity = 'ok' | 'low' | 'critical';

export interface TocConfig {
  enabled: boolean;
  title: string;
  style: TocStyle;
  depth: number;
}

export type DropCapStyle =
  | { mode: 'none' }
  | { mode: 'typographic'; font_family?: string | null; lines: number; gap_mm: number }
  | {
      mode: 'woodcut_images';
      assets_by_letter: Record<string, string>;
      lines: number;
      gap_mm: number;
    };

export interface ChapterOverride {
  leading_delta_pt: number;
  tracking_em: number;
  drop_cap_asset?: string | null;
}

export interface LayoutSpec {
  trim_width_mm: number;
  trim_height_mm: number;
  margin_inner_mm: number;
  margin_outer_mm: number;
  margin_top_mm: number;
  margin_bottom_mm: number;
  font_family: string;
  font_size_pt: number;
  leading_pt: number;
  indent_em: number;
  text_direction: TextDirection;
  page_direction: PageDirection;
  chapter_start: ChapterStart;
  chapter_break_space_mm: number;
  chapter_top_space_mm: number;
  chapter_heading_style: ChapterHeadingStyle;
  include_title_page: boolean;
  justify: boolean;
  hyphenate: boolean;
  widow_orphan_control: boolean;
  running_headers: boolean;
  folio_position: FolioPosition;
  scene_break_glyph: string;
  scene_break_asset?: string | null;
  scene_break_height_mm?: number;
  title_page_asset?: string | null;
  divider_page_assets?: Record<string, string>;
  include_end_page?: boolean;
  end_page_title?: string | null;
  end_page_subtitle?: string | null;
  end_page_asset?: string | null;
  drop_cap: DropCapStyle;
  chapter_overrides: Record<string, ChapterOverride>;
  keep_with_next_blocks?: Record<string, number[]>;
}

export interface ImpositionSpec {
  sheet_width_mm: number;
  sheet_height_mm: number;
  format?: ImpositionFormat;
  sheets_per_signature: number;
  balance_signatures: boolean;
  uniform_signatures?: boolean;
  custom_signatures?: number[] | null;
  flip_edge: FlipEdge;
  duplex_mode?: DuplexMode;
  reverse_manual_backs?: boolean;
  creep_mm: number;
  back_offset_x_mm: number;
  back_offset_y_mm: number;
  sheet_margin_mm?: number;
  scaling_mode?: ScalingMode;
  page_positioning?: PagePositioning;
  fold_marks: boolean;
  trim_marks: boolean;
  collation_marks: boolean;
  spine_bounds_marks?: boolean;
  mark_tone?: MarkTone;
  mark_line_style?: MarkLineStyle;
  sewing_marks?: SewingMarksSpec;
  page_direction: PageDirection;
  blank_placement: BlankPlacement;
  front_flyleaves: number;
  back_flyleaves: number;
  page_range?: string | null;
  /** PDF imports only; ignored for EPUB projects. */
  source_rotation?: SourceRotation;
}

export interface SignaturePlan {
  logical_pages: number;
  padded_pages: number;
  blank_pages: number;
  pages_per_sheet?: number;
  front_flyleaf_pages?: number;
  back_flyleaf_pages?: number;
  leading_blank_pages?: number;
  trailing_blank_pages?: number;
  total_sheets: number;
  sheets_per_sig: number[];
}

export interface NodeSummary {
  id: number;
  kind: NodeKind;
  title: string;
  word_count: number;
  block_count: number;
  children: NodeSummary[];
}

export interface VolumeEstimate {
  volume_id: number;
  title: string;
  subtitle?: string | null;
  author_line?: string | null;
  chapter_count: number;
  node_count: number;
  node_ids?: number[];
  word_count: number;
  first_node?: number | null;
  last_node?: number | null;
  literary_containers: string[];
  estimated_pages: number;
  estimated_spine_mm: number;
  estimated_signature_plan: SignaturePlan;
  warnings?: string[];
}

export interface BoilerplateCandidate {
  node_id: number;
  title: string;
  kind: NodeKind;
  word_count: number;
  reason: string;
}

export interface StructureReport {
  quire_version: string;
  source_kind?: SourceKind;
  pdf_source?: PdfSourceInfo | null;
  title: string;
  authors: string[];
  language?: string | null;
  detected_language?: string | null;
  source_page_direction?: PageDirection | null;
  source_writing_mode?: SourceWritingMode | null;
  total_nodes: number;
  chapter_count: number;
  total_words: number;
  asset_count: number;
  asset_bytes: number;
  loaded_font_families: string[];
  undo_depth: number;
  redo_depth: number;
  volumes: VolumeEstimate[];
  boilerplate_candidates: BoilerplateCandidate[];
  import_warnings?: string[];
  warnings?: string[];
  tree_truncated: boolean;
  tree: NodeSummary[];
}

export interface VolumeSettingsView {
  volume_id: number;
  title: string;
  subtitle?: string | null;
  author_line?: string | null;
  chapter_count: number;
  node_count: number;
  toc: TocConfig;
  layout: LayoutSpec;
  imposition: ImpositionSpec;
  paper_caliper_mm: number;
  warnings?: string[];
  structured_warnings?: StructuredWarning[];
  imposition_summary?: ImpositionSummary;
  /** Plan of the compiled book under the current imposition; absent until it is compiled. */
  compiled_signature_plan?: SignaturePlan | null;
  compiled_spine_mm?: number | null;
  /** Compiled diagnostics warnings refreshed for the current imposition; absent until compiled. */
  compiled_warnings?: string[] | null;
  compiled_structured_warnings?: StructuredWarning[] | null;
}

export interface PhysicalSplitSpec {
  title: string;
  subtitle?: string;
  author_line?: string;
  node_ids: number[];
  include_toc?: boolean;
  toc?: Partial<TocConfig>;
}

export interface ReadableBlock {
  index: number;
  kind: string;
  text: string;
  asset_id?: string | null;
  caption?: string | null;
  alt?: string | null;
}

export interface ChapterView {
  node_id: number;
  kind: NodeKind;
  title: string;
  word_count: number;
  total_blocks: number;
  blocks: ReadableBlock[];
}

export interface EditBlockResult {
  changed: boolean;
  warnings?: string[];
}

/** One rule of the Smart Typography pass; every substitution belongs to exactly one. */
export type SmartRule =
  | 'ellipsis'
  | 'dashes'
  | 'double_quotes'
  | 'single_quotes'
  | 'primes'
  | 'hebrew'
  | 'spaces';

/** Which changed items a report returns as samples (default: the first 20 of the scope). */
export interface SampleWindow {
  /** Only this node's items. */
  node_id?: number;
  offset?: number;
  limit?: number;
}

/** A run of a sample's text: unchanged when `after` is absent, else `text` becomes `after`. */
export interface DiffSegment {
  text: string;
  after?: string;
  rule?: SmartRule;
}

export interface TypographyDiffSample {
  node_id: number;
  block_index?: number | null;
  before: string;
  after: string;
  /** Substitutions (Smart Typography) or matches (Find & Replace) in the whole block. */
  count?: number;
  rules?: SmartRule[];
  segments?: DiffSegment[];
}

export interface ReplaceReport {
  dry_run: boolean;
  replacements: number;
  affected_nodes: number[];
  by_node?: Array<{ node_id: number; title: string; count: number }>;
  /** Changed items the sample window selects from. */
  samples_total?: number;
  samples: TypographyDiffSample[];
}

export interface TypographyCleanReport {
  dry_run: boolean;
  blocks_modified: number;
  titles_modified: number;
  substitutions?: number;
  by_rule?: Partial<Record<SmartRule, number>>;
  /** Changed nodes in reading order; `blocks` leaves the title out. */
  by_node?: Array<{ node_id: number; title: string; blocks: number; substitutions: number }>;
  samples_total?: number;
  samples: TypographyDiffSample[];
}

export interface ReplaceTextOptions {
  scopeNodeIds?: number[];
  find: string;
  replace: string;
  caseSensitive: boolean;
  dryRun: boolean;
  includeTitles: boolean;
  wholeWord?: boolean;
  samples?: SampleWindow;
}

export interface SmartTypographyOptions {
  scopeNodeIds?: number[];
  dryRun: boolean;
  /** Rules to run; omitted runs every rule. */
  rules?: SmartRule[];
  samples?: SampleWindow;
}

export interface UndoReport {
  reverted_action: string;
  remaining_undo_depth: number;
  redo_depth: number;
}

export interface RedoReport {
  reapplied_action: string;
  undo_depth: number;
  remaining_redo_depth: number;
}

export interface ImageDiagnostic {
  asset_id: string;
  mime: string;
  size_bytes: number;
  width_px?: number | null;
  height_px?: number | null;
  placement: ImagePlacement;
  grayscale: boolean;
  contrast: number;
  brightness: number;
  width_percent: number;
  cap_to_natural_size: boolean;
  caption_override?: string | null;
  effective_dpi?: number | null;
  severity: DpiSeverity;
  note?: string | null;
}

export interface ImageSpecPatch {
  placement?: ImagePlacement;
  grayscale?: boolean;
  contrast?: number;
  brightness?: number;
  width_percent?: number;
  cap_to_natural_size?: boolean;
  caption_override?: string | null;
}

export interface TypographyPatch {
  trim_width_mm?: number;
  trim_height_mm?: number;
  margin_inner_mm?: number;
  margin_outer_mm?: number;
  margin_top_mm?: number;
  margin_bottom_mm?: number;
  font_family?: string;
  font_size_pt?: number;
  leading_pt?: number;
  indent_em?: number;
  text_direction?: TextDirection;
  page_direction?: PageDirection;
  chapter_start?: ChapterStart;
  chapter_break_space_mm?: number;
  chapter_top_space_mm?: number;
  chapter_heading_style?: ChapterHeadingStyle;
  include_title_page?: boolean;
  justify?: boolean;
  hyphenate?: boolean;
  widow_orphan_control?: boolean;
  running_headers?: boolean;
  folio_position?: FolioPosition;
  include_toc?: boolean;
  toc?: Partial<TocConfig>;
  scene_break_glyph?: string;
  scene_break_asset?: string | null;
  scene_break_height_mm?: number;
  title?: string;
  subtitle?: string | null;
  author_line?: string | null;
  title_page_asset?: string | null;
  divider_page_assets?: Record<string, string | null>;
  include_end_page?: boolean;
  end_page_title?: string | null;
  end_page_subtitle?: string | null;
  end_page_asset?: string | null;
  drop_cap?: DropCapStyle;
  clear_chapter_overrides?: boolean;
  chapter_overrides?: Record<string, Partial<ChapterOverride> | null>;
  keep_with_next_blocks?: Record<string, number[] | null>;
}

export interface ImpositionPatch {
  sheet_width_mm?: number;
  sheet_height_mm?: number;
  format?: ImpositionFormat;
  sheets_per_signature?: number;
  balance_signatures?: boolean;
  uniform_signatures?: boolean;
  custom_signatures?: number[] | null;
  flip_edge?: FlipEdge;
  duplex_mode?: DuplexMode;
  reverse_manual_backs?: boolean;
  creep_mm?: number;
  back_offset_x_mm?: number;
  back_offset_y_mm?: number;
  sheet_margin_mm?: number;
  scaling_mode?: ScalingMode;
  page_positioning?: PagePositioning;
  fold_marks?: boolean;
  trim_marks?: boolean;
  collation_marks?: boolean;
  spine_bounds_marks?: boolean;
  mark_tone?: MarkTone;
  mark_line_style?: MarkLineStyle;
  sewing_marks?: SewingMarksPatch;
  page_direction?: PageDirection;
  blank_placement?: BlankPlacement;
  front_flyleaves?: number;
  back_flyleaves?: number;
  page_range?: string | null;
  source_rotation?: SourceRotation;
  paper_caliper_mm?: number;
}

export interface ChapterMetrics {
  node_id: number;
  title: string;
  start_page: number;
  end_page: number;
  page_span: number;
  trailing_lines: number;
  trailing_fill_ratio: number;
}

export interface ShortTrailingPage {
  node_id: number;
  title: string;
  page: number;
  trailing_lines: number;
  trailing_fill_ratio: number;
}

export interface WidowOrphanIssue {
  page: number;
  kind: 'widow' | 'orphan';
  snippet: string;
}

export type SpecialPageKind = 'title_page' | 'divider_page' | 'end_page';

export interface SpecialPageMarker {
  kind: SpecialPageKind;
  page: number;
  node_id?: number;
  title: string;
}

export type WarningCode =
  | 'trim_marks_suppressed'
  | 'pages_scaled_down'
  | 'inner_gutter_narrow'
  | 'outer_margins_narrow'
  | 'missing_glyphs'
  | 'creep_excessive'
  | 'page_range_applied'
  | 'page_range_invalid'
  | 'custom_signatures_mismatch'
  | 'spine_thick'
  | 'collation_marks_dense'
  | 'vertical_writing_fallback'
  | 'static_index_pages'
  | 'line_overflow'
  | 'source_pdf_damaged'
  | 'mixed_page_sizes'
  | 'general';

export interface StructuredWarning {
  code: WarningCode;
  message: string;
}

export interface MarkLine {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  width_pt: number;
  styled: boolean;
}

export interface MarkBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface SheetMarksGeometry {
  fold: MarkLine[];
  trim: MarkLine[];
  spine_bounds: MarkLine[];
  collation: MarkBox[];
  sewing_lines: MarkLine[];
  sewing_dots: MarkBox[];
}

export interface PlacedCellGeometry {
  col: number;
  row: number;
  rotate_180: boolean;
  quarter_turn: -1 | 0 | 1;
  label: number;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface SheetGeometry {
  sheet_w: number;
  sheet_h: number;
  cols: number;
  rows: number;
  margin: number;
  cells: PlacedCellGeometry[];
  rotate_180: boolean;
  off_x: number;
  off_y: number;
  vertical_folds: number[];
  horizontal_folds: number[];
  marks: SheetMarksGeometry;
}

export type FeedTokenKind = 'front' | 'back' | 'gap';

export interface FeedToken {
  kind: FeedTokenKind;
  n: number;
}

export interface EngineSourceTurnSuggestion {
  scale: number;
  turned_scale: number;
}

export interface ImpositionSummary {
  pages_per_sheet: number;
  spine_fold_layers: number;
  max_sewing_stations: number;
  back_needs_180: boolean;
  centerfold_is_back: boolean;
  vertical_fold_fracs: number[];
  horizontal_fold_fracs: number[];
  trim_suppressed: boolean;
  trim_clearance_mm: number;
  trim_min_margin_mm: number;
  suggested_creep_mm: number;
  source_turn_suggestion?: EngineSourceTurnSuggestion | null;
}

export interface ImpositionPreviewQuery {
  is_back?: boolean;
  sheet_in_sig?: number;
  sig_index?: number;
  logical_pages?: number | null;
  source_page_w_mm?: number | null;
  source_page_h_mm?: number | null;
  upright_source?: boolean;
  caliper_mm?: number | null;
  include_registration_front?: boolean;
}

export interface ImpositionPreviewResult {
  sheet: SheetGeometry;
  registration_front?: SheetGeometry | null;
  plan: SignaturePlan;
  feed_order: FeedToken[];
  summary: ImpositionSummary;
}

export interface BookDiagnostics {
  total_pages: number;
  blank_verso_pages: number[];
  estimated_spine_mm: number;
  chapters: ChapterMetrics[];
  special_pages?: SpecialPageMarker[];
  short_trailing_pages: ShortTrailingPage[];
  widows_and_orphans: WidowOrphanIssue[];
  image_warnings: ImageDiagnostic[];
  signature_plan: SignaturePlan;
  signature_overflow_pages?: number | null;
  warnings: string[];
  structured_warnings?: StructuredWarning[];
  reading_pdf_download_url?: string;
}

export interface NudgeAction {
  node_id: number;
  title: string;
  before_trailing_lines: number;
  leading_delta_pt: number;
  tracking_em: number;
  resolved: boolean;
}

export interface NudgeReport {
  dry_run: boolean;
  volume_id: number;
  before_pages: number;
  after_pages: number;
  before_short_trailing: number;
  after_short_trailing: number;
  before_sheets: number;
  after_sheets: number;
  actions: NudgeAction[];
  warnings?: string[];
}

export interface ChapterPreview {
  node_id: number;
  title: string;
  format: 'svg' | 'pdf';
  page_offset?: number;
  total_chapter_pages: number;
  rendered_pages: number;
  truncated: boolean;
  svgs?: string[];
  page_download_urls?: string[];
  warnings: string[];
}

export interface ImposedOutput {
  pdfBytes: Uint8Array;
  outputPdfPages?: number;
  scaleFactor?: number;
  warnings: string[];
  structured_warnings?: StructuredWarning[];
  plan?: SignaturePlan;
}

export interface BookshelfEntry {
  project_id: string;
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

export interface LocalAssetListing {
  fonts: string[];
  initials: string[];
  ornaments: string[];
  pages: string[];
  loaded_font_families: string[];
}

export type RuntimeMode = 'browser_wasm' | 'local_native';
export type MemoryProfile = 'low_memory' | 'balanced' | 'fast';

export interface RuntimeCapabilities {
  bookshelf: boolean;
  localAssets: boolean;
  localMcp: boolean;
  customThemeCss: boolean;
  canShutdown: boolean;
  draftRecovery: boolean;
  canOverrideCompileLimit: boolean;
  lanEnabled?: boolean;
}

export interface RuntimeInfo {
  mode: RuntimeMode;
  version: string;
  capabilities: RuntimeCapabilities;
  localMcpUrl?: string;
  lanMcpUrl?: string | null;
  customThemeCssPresent?: boolean;
  customThemeCssPath?: string | null;
}

export interface AssetBinary {
  mime: string;
  bytes: Uint8Array;
}

export interface QuireClient {
  readonly info: RuntimeInfo;
  init(): Promise<RuntimeInfo>;
  dispose(): Promise<void>;

  importEpub(filename: string, bytes: Uint8Array): Promise<StructureReport>;
  importPdf(filename: string, bytes: Uint8Array): Promise<StructureReport>;
  inspectStructure(offset?: number, limit?: number): Promise<StructureReport>;
  getVolumeSettings(volumeId: number): Promise<VolumeSettingsView>;

  organizeLiteraryGroup(
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ): Promise<number>;
  ungroupLiterary(containerId: number): Promise<number>;
  updateNode(nodeId: number, title?: string, kind?: NodeKind): Promise<void>;

  setPhysicalSplits(specs: PhysicalSplitSpec[]): Promise<VolumeEstimate[]>;
  toggleNodeExcluded(nodeId: number): Promise<boolean>;
  autoSplitVolumes(opts: {
    nodeIds?: number[];
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }): Promise<VolumeEstimate[]>;

  readChapter(nodeId: number, offset?: number, limit?: number): Promise<ChapterView>;
  editBlock(nodeId: number, blockIndex: number, newText: string): Promise<EditBlockResult>;
  deleteBlock(nodeId: number, blockIndex: number): Promise<void>;
  deleteBlocks(nodeId: number, blockIndices: number[]): Promise<number>;
  replaceText(opts: ReplaceTextOptions): Promise<ReplaceReport>;
  applySmartTypography(opts: SmartTypographyOptions): Promise<TypographyCleanReport>;

  undo(): Promise<UndoReport>;
  redo(): Promise<RedoReport>;

  inspectImages(volumeId: number): Promise<ImageDiagnostic[]>;
  configureImage(assetId: string, patch: ImageSpecPatch): Promise<void>;
  getAssetBytes(assetId: string, category?: 'initials' | 'ornaments' | 'pages'): Promise<AssetBinary>;
  getCompiledPdf?(volumeId: number): Promise<Uint8Array>;
  setMemoryProfile?(profile: MemoryProfile): Promise<void>;
  setMaxCompilePagesOverride?(maxPages: number | null): Promise<void>;
  onFatalReset?(listener: (rawError: string) => void): () => void;

  setTypography(volumeId: number, patch: TypographyPatch): Promise<VolumeSettingsView>;
  setImposition(volumeId: number, patch: ImpositionPatch): Promise<VolumeSettingsView>;
  previewImposition(
    spec: ImpositionSpec,
    query: ImpositionPreviewQuery,
  ): Promise<ImpositionPreviewResult>;
  nudgeTrailingPages(opts: {
    volumeId: number;
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
  }): Promise<NudgeReport>;

  previewChapterSvg(
    volumeId: number,
    nodeId?: number,
    maxPages?: number,
    pageOffset?: number,
    allowUnassigned?: boolean,
  ): Promise<ChapterPreview>;
  compileBook(volumeId: number): Promise<{ diagnostics: BookDiagnostics; pdfBytes: Uint8Array }>;
  imposePdf(volumeId: number, signatureIndex?: number): Promise<ImposedOutput>;
  exportAllSignaturesZip(volumeId: number): Promise<Uint8Array>;
  exportTestPrintPdf(
    volumeId: number,
    opts: { nodeId?: number; page: number; imposedSheet: boolean },
  ): Promise<Uint8Array>;
  calibrationSheetPdf(volumeId?: number): Promise<Uint8Array>;

  exportProjectArchive(): Promise<Uint8Array>;
  loadProjectArchive(filename: string, bytes: Uint8Array): Promise<StructureReport>;

  listFontFamilies(): Promise<string[]>;
  registerUserFont(filename: string, bytes: Uint8Array, overwrite?: boolean): Promise<string[]>;
  registerCraftAsset(
    category: 'initials' | 'ornaments' | 'pages',
    assetId: string,
    filename: string,
    bytes: Uint8Array,
    overwrite?: boolean,
  ): Promise<void>;
  listLocalAssets(): Promise<LocalAssetListing>;
  removeLocalAsset?(
    category: 'fonts' | 'initials' | 'ornaments' | 'pages',
    assetId: string,
  ): Promise<boolean>;

  saveCustomThemeCss?(
    cssText: string,
  ): Promise<{ custom_theme_css_present: boolean; custom_theme_css_path?: string }>;
  deleteCustomThemeCss?(): Promise<boolean>;

  listBookshelf?(): Promise<BookshelfEntry[]>;
  saveToBookshelf?(projectId?: string, label?: string): Promise<BookshelfEntry>;
  openFromBookshelf?(projectId: string, checkpoint?: string): Promise<StructureReport>;
  deleteFromBookshelf?(projectId: string): Promise<boolean>;

  getTraces(clear?: boolean): Promise<unknown>;
  shutdownServer?(): Promise<void>;
}
