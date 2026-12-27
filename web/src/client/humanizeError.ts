import {
  QuireError,
  type AddedPageKind,
  type ClipSide,
  type ErrorReason,
  type ImageRole,
  type ImportSplitRule,
  type ImpositionFormat,
  type ImpositionShiftField,
  type MarkupErrorDetail,
  type OversizeErrorDetails,
  type QuireErrorCode,
  type QuireErrorDetail,
  type RangeViolation,
  type RoomShortfall,
  type SourceFormat,
  type StructuredWarning,
  type StructurePolicy,
  type TypographyPatch,
  type WarningDetail,
} from '@/client/types';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import { defaultTranslator, type I18nContextValue, type MessageKey, type Translate } from '@/i18n';

export interface HumanError {
  /** `oversize` lets the UI offer the split actions instead of only a message. */
  kind: 'oversize' | 'generic';
  /** Plain-language one-liner for toasts. Never contains engine tool names. */
  message: string;
  /** The unmodified engine/transport message, kept for the Craft Inspector. */
  raw: string;
  /** True when `message` is already a complete, localized user-facing sentence. */
  localized?: boolean;
  /** True when only `raw` names the cause, so Settings -> Diagnostics shows it expanded. */
  rawIsCause?: boolean;
  oversize?: OversizeErrorDetails;
}

/**
 * A file or book size in the reader's number format: 0 KB only when there are no bytes, at least
 * 1 KB otherwise, and MB with one decimal from 1 MiB.
 */
export function formatByteSize(
  bytes: number,
  t: Translate,
  formatNumber: I18nContextValue['formatNumber'],
): string {
  if (bytes >= 1024 * 1024) {
    return t('common.sizeMb', { size: formatNumber(bytes / (1024 * 1024), 1, 1) });
  }
  const kb = bytes <= 0 ? 0 : Math.max(1, Math.round(bytes / 1024));
  return t('bookshelf.sizeKb', { size: formatNumber(kb, 0) });
}

/** A byte limit in whole KB below 1 MiB, else in MB with at most one decimal. */
export function formatByteLimit(bytes: number, t: Translate): string {
  const mib = bytes / (1024 * 1024);
  if (mib >= 1) {
    return t('common.sizeMb', {
      size: mib.toLocaleString(undefined, { maximumFractionDigits: 1 }),
    });
  }
  return t('bookshelf.sizeKb', {
    size: Math.max(1, Math.round(bytes / 1024)).toLocaleString(),
  });
}

/** Messages that need no detail beyond the error code. */
const CODE_MESSAGES: Partial<Record<QuireErrorCode, MessageKey>> = {
  payload_too_large: 'errors.payloadTooLarge',
  forbidden: 'errors.requestBlocked',
  session_expired: 'errors.sessionExpired',
  session_limit: 'errors.serverBusy',
  server_busy: 'errors.tooManyConnections',
  request_timeout: 'errors.requestTimeout',
  wasm_panic: 'errors.engineCrashed',
  wasm_oom: 'errors.outOfMemory',
  invalid_response: 'errors.invalidResponse',
  network_error: 'errors.serverUnreachable',
  io_error: 'errors.storageAccess',
  file_read_failed: 'errors.fileReadFailed',
  write_unconfirmed: 'errors.writeUnconfirmed',
  no_project: 'errors.noProject',
  node_not_found: 'errors.nodeNotFound',
  asset_not_found: 'errors.assetNotFound',
  bookshelf_changed: 'errors.bookshelfChanged',
  local_asset_library_changed: 'errors.localAssetLibraryChanged',
  asset_library_changed: 'errors.assetLibraryChanged',
  font_library_changed: 'errors.assetLibraryChanged',
  font_quarantine_storage: 'errors.fontQuarantineStorage',
  nothing_to_undo: 'errors.nothingToUndo',
  nothing_to_redo: 'errors.nothingToRedo',
  unsupported_for_pdf: 'errors.epubOnly',
  plain_newline_unsupported: 'errors.plainNewlineUnsupported',
  stale_preview: 'errors.stalePreview',
};

/** Reasons that read as a complete sentence whatever the error code. */
const REASON_MESSAGES: Partial<Record<ErrorReason, MessageKey>> = {
  empty_file: 'errors.emptyFile',
  quire_as_source: 'errors.quireAsSource',
  docm_unsupported: 'errors.importDocmUnsupported',
  doc_legacy_unsupported: 'errors.importDocLegacyUnsupported',
  odt_unsupported: 'errors.importOdtUnsupported',
  docx_not_enabled: 'errors.importDocxNotEnabled',
  docx_is_epub: 'errors.importDocxIsEpub',
  invalid_docx: 'errors.importInvalidDocx',
  invalid_text_encoding: 'errors.importInvalidTextEncoding',
  html_tag_soup: 'errors.importHtmlTagSoup',
  unsupported_format: 'errors.unsupportedFormat',
  combine_pdf_or_quire: 'errors.combineUnsupportedPdfOrQuire',
  append_pdf_or_quire: 'errors.appendUnsupportedPdfOrQuire',
  replace_pdf_or_quire: 'errors.replaceUnsupportedPdfOrQuire',
  replacement_expired: 'errors.replacementExpired',
  pdf_invalid: 'errors.pdfInvalid',
  pdf_encrypted: 'errors.pdfEncrypted',
  pdf_empty: 'errors.pdfEmpty',
  invalid_image: 'errors.invalidImage',
  no_illustrations: 'errors.noIllustrations',
  signature_index_min: 'errors.signatureIndexMin',
  invalid_color: 'errors.invalidColor',
  missing_asset: 'errors.assetNotFound',
  invalid_structure: 'errors.invalidStructure',
  invalid_settings: 'errors.invalidSettings',
  invalid_page_range: 'impose.pageRangeError.syntax',
  empty_page_range: 'impose.pageRangeError.empty',
  split_not_chapter: 'errors.splitNotChapter',
  split_block_out_of_range: 'errors.splitBlockOutOfRange',
  split_not_boundary: 'errors.splitNotBoundary',
  split_empty_chapter: 'errors.splitEmptyChapter',
  split_at_chapter_start: 'errors.splitAtChapterStart',
  invalid_paragraph_split: 'errors.invalidParagraphSplit',
  invalid_paragraph_join: 'errors.invalidParagraphJoin',
  invalid_figure_move: 'errors.invalidFigureMove',
  split_point_repeated: 'errors.splitPointRepeated',
};

/** Why a source manuscript could not be read, completing `errors.importFailed`. */
const IMPORT_CAUSES: Partial<Record<ErrorReason, MessageKey>> = {
  not_zip: 'errors.importCauseNotZip',
  corrupt_container: 'errors.importCauseCorruptContainer',
  drm: 'errors.importCauseDrm',
  import_size_limit: 'errors.importCauseSizeLimit',
  content_limit: 'errors.importCauseContentLimit',
  missing_package: 'errors.importCauseMissingPackage',
  no_content: 'errors.importCauseNoChapters',
  malformed_markup: 'errors.importCauseMalformedXml',
};

/** Why a `.quire` archive could not be opened, completing `errors.archiveFailedWithCause`. */
const ARCHIVE_CAUSES: Partial<Record<ErrorReason, MessageKey>> = {
  corrupt_zip: 'errors.archiveCauseCorruptZip',
  missing_manifest: 'errors.archiveCauseMissingManifest',
  bad_manifest: 'errors.archiveCauseBadManifest',
  unsupported_version: 'errors.archiveCauseUnsupportedVersion',
  missing_asset: 'errors.archiveCauseMissingAsset',
  unsafe_path: 'errors.archiveCauseUnsafePath',
  pdf_invalid: 'errors.archiveCauseCorruptPdf',
  pdf_empty: 'errors.pdfEmpty',
  pdf_encrypted: 'errors.pdfEncrypted',
  pdf_too_large: 'errors.pdfCauseTooLarge',
  invalid_structure: 'errors.archiveCauseInvalidStructure',
  invalid_settings: 'errors.archiveCauseInvalidSettings',
  invalid_page_range: 'errors.archiveCauseInvalidSettings',
};

/** Stage failures whose reason completes a `{cause}` sentence. */
const STAGE_CAUSES: Partial<Record<ErrorReason, [message: MessageKey, cause: MessageKey]>> = {
  pdf_too_large: ['errors.pdfImportFailed', 'errors.pdfCauseTooLarge'],
  no_fonts: ['errors.typesetFailed', 'errors.typesetCauseNoFonts'],
  invalid_impose_option: ['errors.imposeFailed', 'errors.imposeCauseInvalidOption'],
};

/** The generic message of a stage that failed for a reason the UI does not single out. */
const STAGE_FALLBACKS: Partial<Record<QuireErrorCode, MessageKey>> = {
  pdf_import_failed: 'errors.pdfImportFailed',
  typeset_failed: 'errors.typesetFailed',
  impose_failed: 'errors.imposeFailed',
};

/** UI labels of the core field names a `RangeViolation` reports. */
const FIELD_LABELS: Record<string, MessageKey> = {
  'image width_percent': 'images.widthPercent',
  'volume title': 'pageDesign.bookTitle',
  'volume subtitle': 'pageDesign.subtitle',
  'volume author_line': 'pageDesign.authorLine',
  end_page_title: 'pageDesign.endTitle',
  end_page_subtitle: 'pageDesign.endSubtitle',
  'added_pages.name': 'pageDesign.name',
  'added_pages.text': 'pageDesign.tabText',
  'added_pages.source': 'pageDesign.source',
  'toc.title': 'typeset.tocTitle',
  'toc.depth': 'typeset.tocDepth',
  scene_break_glyph: 'typeset.sceneBreak',
  font_family: 'typeset.fontFamily',
  'drop_cap.font_family': 'bookOpt.dropCapFont',
  name: 'preset.exportNameLabel',
  description: 'preset.exportDescLabel',
  title: 'structure.nodeTitle',
  new_volume_title: 'structure.volumeTitle',
  'split.title': 'structure.volumeTitle',
  'split.subtitle': 'structure.volumeSubtitle',
  'split.subtitle_pattern': 'structure.subtitlePattern',
  'split.author_line': 'structure.volumeAuthor',
  target_pages: 'errors.field.targetPages',
  max_pages: 'errors.field.pages',
  leading_pt: 'errors.field.leading',
  max_leading_delta_pt: 'errors.field.maxLeading',
  max_tracking_em: 'errors.field.maxTracking',
  font_size_pt: 'errors.field.fontSize',
  indent_em: 'errors.field.indent',
  chapter_top_space_mm: 'typeset.chapterTopSpace',
  chapter_break_space_mm: 'typeset.chapterBreakSpace',
  scene_break_height_mm: 'bookOpt.ornamentHeight',
  chapter_heading_font: 'bookOpt.headingFont',
  monospace_font: 'bookOpt.monospaceFont',
  chapter_heading_ornament_height_mm: 'bookOpt.headingOrnamentHeight',
  chapter_heading_ornament_opacity: 'errors.field.ornamentOpacity',
  'title_page_ornament.height_mm': 'bookOpt.headingOrnamentHeight',
  'title_page_ornament.opacity': 'errors.field.pageOrnamentOpacity',
  'title_page_ornament.gap_mm': 'errors.field.pageOrnamentGap',
  'divider_ornament.height_mm': 'bookOpt.headingOrnamentHeight',
  'divider_ornament.opacity': 'errors.field.pageOrnamentOpacity',
  'divider_ornament.gap_mm': 'errors.field.pageOrnamentGap',
  'end_page_ornament.height_mm': 'bookOpt.headingOrnamentHeight',
  'end_page_ornament.opacity': 'errors.field.pageOrnamentOpacity',
  'end_page_ornament.gap_mm': 'errors.field.pageOrnamentGap',
  chapter_title_size_pt: 'errors.field.chapterTitleSize',
  chapter_title_tracking_em: 'errors.field.chapterTitleTracking',
  chapter_label_text: 'bookOpt.labelText',
  chapter_ornament_gap_mm: 'errors.field.headingGap',
  chapter_after_space_mm: 'errors.field.chapterAfterSpace',
  opening_lead_in_words: 'errors.field.leadInWords',
  running_head_size_pt: 'errors.field.runningHeadSize',
  running_head_tracking_em: 'errors.field.runningHeadTracking',
  paper_caliper_mm: 'impose.caliper',
  creep_mm: 'impose.creep',
  sheets_per_signature: 'impose.sheetsPerSig',
  margin_inner_mm: 'inspector.actInnerMargin',
  margin_outer_mm: 'errors.field.marginOuter',
  margin_top_mm: 'errors.field.marginTop',
  margin_bottom_mm: 'errors.field.marginBottom',
  trim_width_mm: 'errors.field.trimWidth',
  trim_height_mm: 'errors.field.trimHeight',
  sheet_width_mm: 'impose.sheetWidth',
  sheet_height_mm: 'impose.sheetHeight',
  print_offset_x_mm: 'impose.printOffsetX',
  print_offset_y_mm: 'impose.printOffsetY',
  back_offset_x_mm: 'impose.offsetX',
  back_offset_y_mm: 'impose.offsetY',
  custom_signatures: 'impose.customSigs',
  page_range: 'impose.pageRange',
  sheet_margin_mm: 'impose.sheetMargin',
  'sewing_marks.stations': 'impose.sewingStations',
  'sewing_marks.margin_mm': 'impose.sewingMargin',
  'sewing_marks.tape_width_mm': 'impose.sewingTape',
  signature_index: 'errors.field.signatureIndex',
  max_chars: 'chapterSplit.maxLength',
  levels: 'chapterSplit.levels',
  prefix: 'chapterSplit.prefixLabel',
  pattern: 'chapterSplit.rule.regex',
  points: 'chapterSplit.field.points',
  scope_node_ids: 'chapterSplit.field.scope',
};

/** Fields whose bounds count characters although the core reports no unit. */
const CHARACTER_FIELDS = new Set(['prefix', 'pattern']);

const COUNTED_UNITS: Partial<Record<NonNullable<RangeViolation['unit']>, MessageKey>> = {
  characters: 'errors.field.characters',
  pages: 'errors.field.pages',
  lines: 'errors.field.lines',
  stations: 'errors.field.stations',
};

export function rangeFieldPath(field: string): string {
  return field.replace(/\[\d+\]/g, '');
}

/** The label of a core field name, or of an MCP argument path that ends in one (`patch.creep_mm`). */
function fieldLabel(field: string): MessageKey | undefined {
  const segments = rangeFieldPath(field).split('.');
  for (let i = 0; i < segments.length; i++) {
    const key = FIELD_LABELS[segments.slice(i).join('.')];
    if (key) return key;
  }
  return undefined;
}

function formatRange(range: RangeViolation, t: Translate): string {
  const { field, min, max, unit, got } = range;
  if (field === 'page_range' && got !== undefined) {
    return t('impose.pageRangeError.exceeds', { page: got, total: max });
  }
  if (field.includes('caption') && unit === 'characters' && got !== undefined) {
    return t('err.captionTooLong', { max, got });
  }
  const key = fieldLabel(field);
  const label = key ? t(key) : field;
  if (unit === 'characters' && min === 0) {
    return t('errors.maxCharacters', { field: label, max });
  }
  if (CHARACTER_FIELDS.has(rangeFieldPath(field).split('.').pop() ?? '')) {
    return t('errors.lengthBetween', { field: label, min: String(min), max: String(max) });
  }
  const unitKey = unit && COUNTED_UNITS[unit];
  let maxText = unit ? `${max} ${unitKey ? t(unitKey) : unit}` : String(max);
  if (unit === 'percent') maxText = `${max}%`;
  return t('errors.valueBetween', {
    field: label.charAt(0).toUpperCase() + label.slice(1),
    min: String(min),
    max: maxText,
  });
}

/** A millimetre value in a refusal: at most two decimals, as the core rounds the room it names. */
const roomMm = (mm: number) => String(Math.round(mm * 100) / 100);

/** A refusal that names the room a setting lacks, in the words of the setting. */
function formatRoom(room: RoomShortfall, t: Translate): string {
  switch (room.kind) {
    case 'margins': {
      const [a, b] = room.margins_mm;
      return t('errors.roomMargins', { a: roomMm(a), b: roomMm(b), trim: roomMm(room.trim_mm) });
    }
    case 'sheet_margin':
      return t('errors.roomSheetMargin', { value: roomMm(room.value_mm), max: roomMm(room.max_mm) });
    case 'fit_page': {
      const sheet = { sheet_width_mm: room.sheet_width_mm, sheet_height_mm: room.sheet_height_mm };
      const preset = SHEET_PRESETS.find((p) => p.id === matchedSheetPresetId(sheet));
      return t('errors.roomFitPage', {
        fold: formatImpositionFormatName(room.format, t),
        paper: preset?.name ?? t('pane.pdfSize', { w: roomMm(room.sheet_width_mm), h: roomMm(room.sheet_height_mm) }),
        w: roomMm(room.room_width_mm),
        h: roomMm(room.room_height_mm),
        floor: roomMm(room.floor_mm),
      });
    }
  }
}

/**
 * The margins the core found would fit a refused page, as the one typography change that applies
 * them. Null unless the refusal was the margins leaving no room for text.
 */
export function fitMarginsPatch(detail: QuireErrorDetail): TypographyPatch | null {
  const room = detail.room;
  if (room?.kind !== 'margins') return null;
  const [a, b] = room.fit_margins_mm;
  return room.axis === 'horizontal'
    ? { margin_inner_mm: a, margin_outer_mm: b }
    : { margin_top_mm: a, margin_bottom_mm: b };
}

function sentence(text: string): string {
  const trimmed = text.trim();
  if (!trimmed) return trimmed;
  const capped = trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
  return /[.!?…]$/.test(capped) ? capped : `${capped}.`;
}

function localize(err: QuireError, t: Translate): string | HumanError | null {
  const { code, detail } = err;
  const { reason, limit, page, volume_id: id } = detail;
  if (code === 'recovery_required') {
    return {
      kind: 'generic', raw: err.message, localized: true, rawIsCause: true,
      message: t('errors.recoveryRequired'),
    };
  }
  if (detail.oversize) {
    const o = detail.oversize;
    const message =
      o.table_cells !== undefined && o.max_table_cells !== undefined
        ? t('errors.oversizeTables', {
            id: o.volume_id,
            cells: o.table_cells.toLocaleString(),
            maxCells: o.max_table_cells.toLocaleString(),
          })
        : t('errors.oversize', {
            id: o.volume_id,
            pages: o.estimated_pages.toLocaleString(),
            maxPages: o.max_pages.toLocaleString(),
          });
    return {
      kind: 'oversize',
      raw: err.message,
      localized: true,
      oversize: o,
      message,
    };
  }
  if (detail.markup) return humanizeMarkupError(detail.markup, t);
  if (code === 'invalid_input' && detail.font_admission_code) {
    if (detail.font_admission_code === 'invalid_filename') return t('errors.fontFilename');
    if (detail.font_admission_code === 'zip_rejected') return t('errors.fontZipRejected');
    return t('errors.fontRejected');
  }
  if (reason === 'missing_book_title' && id !== undefined) return t('errors.missingBookTitle', { id });
  if (reason === 'text_outside_trim') return t('errors.textOutsideTrim');
  if (reason === 'would_empty_book') return t('errors.wouldEmptyBook', { dialog: t('structure.explicitTitle') });
  if (reason === 'page_hidden') return t('errors.pageHidden');
  if (reason === 'invalid_inline_markup') return t('errors.markupInvalid');
  if (reason === 'invalid_pattern') {
    // The regular expression engine's own account of the fault, in its terms, when it gave one.
    const cause = detail.causes?.[0]?.trim();
    return cause ? t('errors.invalidPattern', { cause }) : t('errors.invalidPatternNoCause');
  }
  if (detail.room) return formatRoom(detail.room, t);
  if (detail.range) return formatRange(detail.range, t);
  if (reason === 'pdf_page_tree_limit' && limit !== undefined) {
    const stage = code === 'archive_failed' ? 'errors.archiveFailedWithCause'
      : code === 'impose_failed' ? 'errors.imposeFailed' : 'errors.pdfImportFailed';
    return t(stage, { cause: t('errors.pdfPageTreeLimit', { limit }) });
  }
  if (reason === 'pdf_page_content_limit' && limit !== undefined && page !== undefined) {
    return t('errors.imposeFailed', {
      cause: t('errors.pdfPageContentLimit', { page, mib: limit / (1024 * 1024) }),
    });
  }
  const archiveCause = reason && ARCHIVE_CAUSES[reason];
  if (code === 'archive_failed') {
    // Both opening and saving an archive can hit the same bound.
    if (reason === 'archive_size_limit') return t('errors.archiveCauseSizeLimit');
    return archiveCause
      ? t('errors.archiveFailedWithCause', { cause: t(archiveCause) })
      : t('errors.archiveFailed');
  }
  if (code === 'invalid_input' && reason === 'archive_size_limit') return t('errors.editArchiveLimit');
  // The import sniffer rejects a mislabeled container as `invalid_input`; the reason still
  // names a manuscript that could not be read.
  const importCause = reason && IMPORT_CAUSES[reason];
  if (importCause) {
    return t('errors.importFailed', { cause: t(importCause) });
  }
  const sentenceKey = reason && REASON_MESSAGES[reason];
  if (sentenceKey) return t(sentenceKey);
  const stageCause = reason && STAGE_CAUSES[reason];
  if (stageCause) return t(stageCause[0], { cause: t(stageCause[1]) });
  if (limit !== undefined) {
    if (reason === 'split_title_too_long') return t('errors.splitTitleTooLong', { limit: limit.toLocaleString() });
    if (reason === 'docx_relationship_limit') {
      return t('errors.docxRelationshipLimit', { limit: limit.toLocaleString() });
    }
    if (reason === 'too_many_selected_pages') return t('warn.pageRangeTooManyPages', { limit });
    if (reason === 'image_pixel_limit') return t('errors.imagePixelLimit', { max: limit / 1_000_000 });
    if (reason === 'combine_too_many_files') return t('errors.combineTooManyFiles', { max: limit });
    const size = formatByteLimit(limit, t);
    if (reason === 'combine_too_large') return t('errors.combineTooLarge', { size });
    if (reason === 'image_too_large') return t('errors.imageTooLarge', { size });
    if (reason === 'pattern_too_complex') return t('errors.patternTooComplex', { size });
    if (code === 'project_archive_full') return t('errors.projectArchiveFull', { size });
    if (code === 'payload_too_large') return t('errors.requestTooLarge', { size });
  }
  if (id !== undefined && code === 'volume_not_found') return t('errors.volumeNotFound', { id });
  if (id !== undefined && code === 'empty_volume') return t('errors.emptyVolume', { id });
  // Every import failure the core leaves without a reason is a damaged file or an import limit.
  if (code === 'import_failed') {
    return t('errors.importFailed', { cause: t('errors.importCauseUnreadable') });
  }
  const stage = code && STAGE_FALLBACKS[code];
  if (stage) {
    return {
      kind: 'generic',
      raw: err.message,
      localized: true,
      rawIsCause: true,
      message: t(stage, { cause: t('errors.causeInEngineMessage') }),
    };
  }
  const plain = code && CODE_MESSAGES[code];
  return plain ? t(plain) : null;
}

/**
 * Turns an engine or transport error into bindery-language guidance for the Studio UI from its
 * `QuireError` code and typed detail. The raw text stays in `raw` for Settings -> Diagnostics.
 */
export function humanizeError(errOrRaw: unknown, t: Translate): HumanError {
  const raw = errOrRaw instanceof Error ? errOrRaw.message : String(errOrRaw);
  const out = errOrRaw instanceof QuireError ? localize(errOrRaw, t) : null;
  if (out && typeof out === 'object') return out;
  if (out) return { kind: 'generic', raw, localized: true, message: out };
  const fallback = sentence(raw);
  return fallback
    ? { kind: 'generic', raw, localized: false, message: fallback }
    : { kind: 'generic', raw, localized: true, message: t('errors.unknown') };
}

/** I18n capabilities needed to format structured core warnings with locale numbers and plurals. */
export type WarningI18n = Pick<I18nContextValue, 't' | 'tp'> &
  Partial<Pick<I18nContextValue, 'formatNumber'>>;

/** The same nonzero scale must appear in the canvas badge and the print warning. */
export function formatPrintScalePercent(percent: number, fmt: I18nContextValue['formatNumber']): string {
  return percent > 0 && percent < 0.1 ? `<${fmt(0.1, 1, 1)}` : fmt(percent, 1, 1);
}

export function formatImpositionFormatName(format: ImpositionFormat, t: Translate): string {
  switch (format) {
    case 'folio':
      return t('impose.formatFolioShort');
    case 'quarto':
      return t('impose.formatQuartoShort');
    case 'octavo':
      return t('impose.formatOctavoShort');
    case 'sextodecimo':
      return t('impose.formatSextodecimoShort');
  }
}

function layoutAssetRoleLabel(role: ImageRole, t: Translate): string {
  switch (role) {
    case 'title_page':
      return t('images.roleTitlePage');
    case 'divider_page':
      return t('images.roleDividerPage');
    case 'end_page':
      return t('images.roleEndPage');
    case 'added_page':
      return t('images.roleAddedPage');
    case 'chapter_heading_ornament':
      return t('images.roleChapterHeadingOrnament');
    case 'title_page_ornament':
      return t('images.roleTitlePageOrnament');
    case 'divider_ornament':
      return t('images.roleDividerOrnament');
    case 'end_page_ornament':
      return t('images.roleEndPageOrnament');
    case 'scene_break':
      return t('images.roleSceneBreak');
    case 'drop_cap':
      return t('images.roleDropCap');
    case 'illustration':
      return t('images.actions');
  }
}

/** Localized display name for a detected manuscript source format. */
export function formatSourceFormatLabel(format: SourceFormat, t: Translate): string {
  switch (format) {
    case 'epub':
      return t('import.format.epub');
    case 'docx':
      return t('import.format.docx');
    case 'markdown':
      return t('import.format.markdown');
    case 'plain_text':
      return t('import.format.plain_text');
    case 'html':
      return t('import.format.html');
    case 'combined':
      return t('import.format.combined');
  }
  const _exhaustive: never = format;
  return String(_exhaustive);
}

/** The label of each kind of added page, as Book Pages and the warnings about a page show it. */
export const ADDED_KIND_LABEL_KEYS = {
  half_title: 'pageDesign.kind.half_title',
  dedication: 'pageDesign.kind.dedication',
  epigraph: 'pageDesign.kind.epigraph',
  credits: 'pageDesign.kind.colophon',
  blank_leaf: 'pageDesign.kind.blank_leaf',
} as const satisfies Record<AddedPageKind, MessageKey>;

/** The label of each chosen import heading policy, as the import pickers and reports show it. */
export const STRUCTURE_POLICY_KEYS = {
  h1_parts_h2_chapters: 'import.structurePolicy.h1_parts_h2_chapters',
  h1_chapters: 'import.structurePolicy.h1_chapters',
  h2_chapters: 'import.structurePolicy.h2_chapters',
  single_chapter: 'import.structurePolicy.single_chapter',
} as const satisfies Record<Exclude<StructurePolicy, 'auto'>, MessageKey>;

export function formatImportSplitRule(rule: ImportSplitRule, t: Translate): string {
  switch (rule) {
    case 'single_chapter':
      return t('import.splitRule.single_chapter');
    case 'markdown_parts_and_chapters':
      return t('import.splitRule.markdown_parts_and_chapters');
    case 'markdown_h1_chapters':
      return t('import.splitRule.markdown_h1_chapters');
    case 'markdown_h2_chapters':
      return t('import.splitRule.markdown_h2_chapters');
    case 'plain_text_hash_headings':
      return t('import.splitRule.plain_text_hash_headings');
    case 'html_headings':
      return t('import.splitRule.html_headings');
    case 'docx_quire_styles':
      return t('import.splitRule.docx_quire_styles');
    case 'docx_parts_and_chapters':
      return t('import.splitRule.docx_parts_and_chapters');
    case 'docx_h1_chapters':
      return t('import.splitRule.docx_h1_chapters');
    case 'docx_h2_chapters':
      return t('import.splitRule.docx_h2_chapters');
    case 'epub_toc_parts_and_chapters':
      return t('import.splitRule.epub_toc_parts_and_chapters');
    case 'epub_toc_chapters':
      return t('import.splitRule.epub_toc_chapters');
    case 'epub_spine_files':
      return t('import.splitRule.epub_spine_files');
  }
  const _exhaustive: never = rule;
  return String(_exhaustive);
}

function printSelectionNotice(
  book: string,
  range: boolean,
  signatures: boolean,
  { t }: WarningI18n,
): string {
  if (!range) return t('warn.resetSignatures', { book });
  if (!signatures) return t('warn.resetRange', { book });
  return t('warn.resetRangeAndSignatures', { book });
}

function signatureNumbers(first: number, rest: number[]): string {
  const sample = [first, ...rest.slice(0, 3)].join(', ');
  return rest.length > 3 ? sample + ', …' : sample;
}

/** A margin in mm. One that only rounds up to the minimum is marked as below it. */
export function formatNarrowMargin(
  value: number,
  minimum: number,
  formatNumber: I18nContextValue['formatNumber'],
): string {
  const shown = formatNumber(value, 3, 1);
  return value < minimum && shown === formatNumber(minimum, 3, 1) ? '<' + shown : shown;
}

/**
 * Which margins a Fit page holds back to keep its text block, as Page & Paper and the Craft
 * Inspector both say it.
 */
export function marginsHeldText(
  held: { horizontal: boolean; vertical: boolean; text_mm: number },
  { t, formatNumber }: Pick<WarningI18n, 't' | 'formatNumber'>,
): string {
  const text = (formatNumber ?? defaultTranslator.formatNumber)(held.text_mm, 1);
  if (held.horizontal && held.vertical) return t('pagePaper.marginsHeldAll', { text });
  return t(held.horizontal ? 'pagePaper.marginsHeldSides' : 'pagePaper.marginsHeldEnds', { text });
}

const CLIP_SIDE_KEYS = {
  front: 'warn.clipSide.front',
  back: 'warn.clipSide.back',
  both: 'warn.clipSide.both',
} as const satisfies Record<ClipSide, MessageKey>;

/**
 * The advice for a print shift clip: move the fields the core names toward 0. A report from
 * before the core named them gets `undefined`, so the caller keeps its older wording.
 */
function shiftFix(fields: readonly ImpositionShiftField[] | undefined, t: Translate): string | undefined {
  if (!fields?.length) return undefined;
  return t('warn.shiftFixFields', { fields: fields.map((field) => t(FIELD_LABELS[field])).join(' / ') });
}

function formatWarningDetail(detail: WarningDetail, i18n: WarningI18n): string {
  const { t, tp } = i18n;
  const fmt = i18n.formatNumber ?? defaultTranslator.formatNumber;
  const f1 = (n: number) => (Number.isFinite(n) ? fmt(n, 1, 1) : String(n));
  const fi = (n: number) => (Number.isFinite(n) ? fmt(n, 0) : String(n));

  switch (detail.kind) {
    case 'trim_marks_suppressed':
      return t('warn.trimMarksOmitted');
    case 'mixed_size_marks_suppressed':
      if (detail.spine && detail.trim) return t('warn.cutGuidesOmitted');
      return detail.spine ? t('warn.cutSpineOmitted') : t('warn.cutTrimOmitted');
    case 'back_page_clipped': {
      const axis = [detail.horizontal && 'ΔX', detail.vertical && 'ΔY'].filter(Boolean).join(' / ');
      const fix = shiftFix(detail.fields, t) ?? t('warn.shiftFixAxis', { axis });
      const side = t(CLIP_SIDE_KEYS[detail.side]);
      return t(detail.hidden_signatures.length ? 'warn.shiftHidesPage' : 'warn.shiftClipsPage', { fix, side });
    }
    case 'creep_clips_page':
      return detail.hidden_signatures.length ? t('warn.creepHidesPage') : t('warn.creepClipsPage', { loss: fmt(detail.loss_mm, 4) });
    case 'creep_limited':
      return t('warn.creepLimited', { required: fmt(detail.required_mm, 2), applied: fmt(detail.applied_mm, 2) });
    case 'sewing_tape_ignored':
      return t('warn.sewingTapeIgnored');
    case 'page_sides_swapped':
      return t('warn.pageSidesSwapped');
    case 'back_marks_clipped': {
      const marks = [
        detail.fold && t('impose.foldMarks'),
        detail.trim && t('impose.trimMarks'),
        detail.sewing && t('impose.sewingMarks'),
        detail.spine_bounds && t('impose.spineTicks'),
        detail.collation && t('impose.collationMarks'),
      ].filter(Boolean);
      const fix = shiftFix(detail.fields, t) ?? t('warn.shiftFixAny');
      return t('warn.shiftClipsMarks', { marks: marks.join(', '), side: t(CLIP_SIDE_KEYS[detail.side]), fix });
    }
    case 'spine_bounds_suppressed':
      if (detail.head && detail.tail) return t('impose.spineBoundsSuppressed');
      return detail.head ? t('warn.spineHeadOmitted') : t('warn.spineTailOmitted');
    case 'sewing_marks_suppressed':
      return t('warn.sewingMarksOmitted');
    case 'pages_scaled_down': {
      const page = `${f1(detail.page_w_mm)}×${f1(detail.page_h_mm)} mm`;
      const cellDim = `${f1(detail.cell_w_mm)}×${f1(detail.cell_h_mm)} mm`;
      let cell = cellDim;
      if (detail.format) {
        const fmtLabel = formatImpositionFormatName(detail.format, t);
        // Collapse double parentheticals like "Folio (2-up) (148.5×210.0 mm)" into one.
        cell = /\([^)]+\)$/.test(fmtLabel)
          ? `${fmtLabel.slice(0, -1)}, ${cellDim})`
          : `${fmtLabel} (${cellDim})`;
      }
      return detail.scale_percent != null
        ? t('warn.pagesScaledTo', { page, cell, pct: formatPrintScalePercent(detail.scale_percent, fmt) })
        : t('warn.pagesWillScale', { page, cell });
    }
    case 'printed_gutter_narrow':
    case 'inner_gutter_narrow':
      return t(detail.kind === 'printed_gutter_narrow' ? 'warn.printedGutterNarrow' : 'warn.innerGutterNarrow', {
        inner: f1(detail.inner_mm),
        spine: f1(detail.spine_mm),
        recommended: f1(detail.recommended_mm),
      });
    case 'narrow_text_column':
      return t('warn.narrowTextColumn', { letters: fi(detail.letters), size: fmt(detail.font_size_pt, 2) });
    case 'margins_held_for_text':
      return marginsHeldText(detail, i18n);
    case 'calibration_sheet_turned':
      return t(detail.calibrated_portrait ? 'warn.calibrationTurnedLandscape' : 'warn.calibrationTurnedPortrait');
    case 'printer_not_checked':
      return t('warn.printerNotChecked');
    case 'outer_margins_narrow': {
      const edge = (value: number) => formatNarrowMargin(value, detail.min_mm, fmt);
      return t('warn.outerMarginsNarrow', {
        outer: edge(detail.outer_mm),
        top: edge(detail.top_mm),
        bottom: edge(detail.bottom_mm),
        min: fmt(detail.min_mm, 3, 1),
      });
    }
    case 'missing_glyphs':
      return detail.samples
        ? tp('warn.missingGlyphs', detail.distinct_count, {
            count: fi(detail.distinct_count),
            samples: detail.samples,
          })
        : tp('warn.missingGlyphsGeneric', detail.distinct_count, {
            count: fi(detail.distinct_count),
          });
    case 'fallback_font_used': {
      // Private-use glyphs have no shared meaning between the printed font and the UI font.
      const sample = detail.sample.replace(/\p{Co}+/gu, (run) =>
        Array.from(run, (char) => `U+${char.codePointAt(0)!.toString(16).toUpperCase()}`).join(' '),
      );
      return t('warn.fallbackFontUsed', { font: detail.family, sample });
    }
    case 'font_fallback':
      return t('warn.fontFallback', {
        font: detail.requested_font,
        loaded: detail.loaded_fonts,
      });
    case 'body_font_no_coverage':
      return t('warn.bodyFontNoCoverage', { font: detail.font_family });
    case 'chapter_heading_font_fallback':
      return t('warn.chapterHeadingFontFallback', { font: detail.requested_font });
    case 'chapter_heading_font_missing_glyphs':
      return detail.samples
        ? tp('warn.chapterHeadingFontMissingGlyphs', detail.count, {
            font: detail.font_family,
            count: fi(detail.count),
            samples: detail.samples,
          })
        : tp('warn.chapterHeadingFontMissingGlyphsGeneric', detail.count, {
            font: detail.font_family,
            count: fi(detail.count),
          });
    case 'drop_cap_font_fallback':
      return t('warn.dropCapFontFallback', { font: detail.requested_font });
    case 'monospace_font_fallback':
      return t('warn.monospaceFontFallback', { font: detail.requested_font });
    case 'monospace_font_missing_glyphs':
      return detail.samples
        ? tp('warn.monospaceFontMissingGlyphs', detail.count, {
            font: detail.font_family,
            count: fi(detail.count),
            samples: detail.samples,
          })
        : tp('warn.monospaceFontMissingGlyphsGeneric', detail.count, {
            font: detail.font_family,
            count: fi(detail.count),
          });
    case 'monospace_font_not_fixed_pitch':
      return t('warn.monospaceFontNotFixedPitch', { font: detail.font_family });
    case 'drop_cap_skipped':
      return t('warn.dropCapSkipped', { asset: detail.asset_id });
    case 'drop_cap_cursive_skipped':
      return t('warn.dropCapCursiveSkipped');
    case 'preformatted_without_monospace_font':
      return t('warn.preformattedWithoutMonospaceFont');
    case 'preformatted_lines_exceed_measure': {
      const message = tp('warn.preformattedLinesExceedMeasure', detail.count, {
        count: fi(detail.count),
        widest: f1(detail.widest_mm),
        measure: f1(detail.measure_mm),
      });
      return detail.sample
        ? `${message} ${t('warn.widestCodeLine', { sample: detail.sample })}`
        : message;
    }
    case 'running_head_truncated':
      return tp('warn.runningHeadTruncated', detail.count, {
        count: fi(detail.count),
        sample: detail.sample,
      });
    case 'drawn_small_caps':
      return t('warn.drawnSmallCaps', { font: detail.font_family });
    case 'chapter_title_exceeds_sink':
      return tp('warn.chapterTitleExceedsSink', detail.count, {
        count: fi(detail.count),
        sample: detail.sample_title,
        titleHeight: f1(detail.title_height_mm),
        sink: f1(detail.sink_mm),
      });
    case 'heading_ornament_not_faded':
      return t('warn.headingOrnamentNotFaded', { asset: detail.asset_id });
    case 'preset_unknown_enum_value':
      return t('warn.presetUnknownEnumValue', { field: detail.field, value: detail.value });
    case 'verse_paragraphs_set':
      return tp('warn.verseParagraphsSet', detail.count, { count: fi(detail.count) });
    case 'font_missing_style_face':
      return detail.italic
        ? t('warn.fontMissingItalic', { font: detail.font_family })
        : t('warn.fontMissingBold', { font: detail.font_family });
    case 'unreadable_layout_asset':
      if (detail.role === 'drop_cap' && detail.letter) {
        return t('warn.unreadableWoodcutInitial', {
          asset: detail.asset_id,
          letter: detail.letter,
        });
      }
      return t('warn.unreadableLayoutAsset', {
        role: layoutAssetRoleLabel(detail.role, t),
        asset: detail.asset_id,
      });
    case 'creep_excessive':
      return t('warn.creepExcessive', {
        creep: f1(detail.creep_mm),
        margin: f1(detail.margin_inner_mm),
      });
    case 'caliper_preview_only':
      return t('warn.caliperPreviewOnly', {
        mm: fmt(detail.caliper_mm, 3, 2),
        min: fmt(detail.min_mm, 2, 2),
        max: fmt(detail.max_mm, 2, 2),
      });
    case 'page_range_selection':
      if (detail.only_blank) return t('warn.pageRangeBlank');
      return t(detail.reordered ? 'warn.pageRangeReordered' : 'warn.pageRangeSelected', {
        selected: fi(detail.selected_pages),
        total: fi(detail.total_pages),
      });
    case 'page_range_duplicates':
      return detail.sample_pages.length > 0
        ? tp('warn.pageRangeDuplicates', detail.duplicate_count, {
            count: fi(detail.duplicate_count),
            pages: detail.sample_pages.map(String).join(', '),
          })
        : tp('warn.pageRangeDuplicatesGeneric', detail.duplicate_count, {
            count: fi(detail.duplicate_count),
          });
    case 'page_range_invalid':
      switch (detail.reason) {
        case 'out_of_bounds': {
          const limit = detail.limit ?? 0;
          return tp('warn.pageRangeOutOfBounds', limit, { count: fi(limit) });
        }
        case 'too_many_pages':
          return t('warn.pageRangeTooManyPages', { limit: fi(detail.limit ?? 0) });
        case 'invalid':
          return t('warn.pageRangeInvalid');
        case 'empty':
          return t('warn.pageRangeEmpty');
      }
      break;
    case 'empty_signature_pass': {
      const mode = t(detail.backs_only ? 'impose.duplexBacks' : 'impose.duplexFronts');
      return detail.additional_signatures?.length
        ? t('warn.emptyPassGroup', { mode, signatures: signatureNumbers(detail.signature, detail.additional_signatures) })
        : t('warn.emptyPass', { mode, signature: detail.signature });
    }
    case 'blank_signature_selection': {
      const [first, ...rest] = detail.signatures;
      return rest.length
        ? t('warn.blankSignatureGroup', { signatures: signatureNumbers(first, rest) })
        : t('warn.blankSignature', { signature: first });
    }
    case 'uniform_signature_padding':
      return tp('warn.uniformPadding', detail.extra_sheets, {
        count: fi(detail.extra_sheets),
        blanks: fi(detail.extra_blank_pages),
      });
    case 'custom_signatures_short':
      return tp('warn.customSignaturesShort', detail.requested_sheets, {
        count: fi(detail.requested_sheets),
        needed: fi(detail.needed_sheets),
      });
    case 'custom_signatures_extra':
      return tp('warn.customSignaturesExtra', detail.extra_sheets, {
        count: fi(detail.extra_sheets),
        requested: fi(detail.requested_sheets),
        blanks: fi(detail.extra_blank_pages),
        needed: fi(detail.needed_sheets),
      });
    case 'sheet_orientation_mismatch':
      return t('warn.sheetOrientationMismatch', {
        format: formatImpositionFormatName(detail.format, t),
        sheet: `${f1(detail.sheet_w_mm)}×${f1(detail.sheet_h_mm)} mm`,
        page: `${f1(detail.page_w_mm)}×${f1(detail.page_h_mm)} mm`,
      });
    case 'printed_spine_thick':
    case 'spine_thick':
      return detail.is_pdf
        ? t('warn.spineThickPdf', {
            spine: f1(detail.spine_mm),
            limit: f1(detail.limit_mm),
          })
        : t(detail.kind === 'printed_spine_thick' ? 'warn.printedSpineThick' : 'warn.spineThickEpub', {
            spine: f1(detail.spine_mm),
            limit: f1(detail.limit_mm),
          });
    case 'collation_marks_obscured': {
      const [first, ...rest] = detail.signatures;
      return tp('warn.collationMarksObscured', detail.signatures.length, {
        signatures: signatureNumbers(first, rest),
      });
    }
    case 'collation_marks_dense':
      return t('warn.collationMarksDense', {
        count: fi(detail.signatures),
        threshold: fi(detail.threshold),
      });
    case 'vertical_writing_fallback':
      return detail.right_bound
        ? t('warn.verticalWritingFallbackRtl')
        : t('warn.verticalWritingFallback');
    case 'long_word':
      return t('warn.longWord', { sample: detail.sample });
    case 'missing_space':
      return t('warn.missingSpace', { sample: detail.sample });
    case 'static_index_pages':
      return t('warn.staticIndexPages', { title: detail.title });
    case 'chapter_leading_limited':
      return t('warn.chapterLeadingLimited', {
        requested: fmt(detail.requested_pt, 3),
        effective: fmt(detail.effective_pt, 3),
      });
    case 'text_outside_trim':
      return t('warn.textOutsideTrim', { sample: detail.sample });
    case 'chapter_folio_overlap':
      return t('warn.chapterFolioOverlap', { sample: detail.sample });
    case 'added_page_text_overflow':
      return t('warn.addedPageTextOverflow', { page: t(ADDED_KIND_LABEL_KEYS[detail.page_kind]) });
    case 'line_overflow': {
      const margin = detail.side === 'left' ? t('warn.marginLeft') : t('warn.marginRight');
      return detail.clipped
        ? t('warn.lineOverflowClipped', {
            page: String(detail.page),
            margin,
            mm: f1(detail.overflow_mm),
            snippet: detail.snippet,
          })
        : t('warn.lineOverflow', {
            page: String(detail.page),
            margin,
            mm: f1(detail.overflow_mm),
            snippet: detail.snippet,
          });
    }
    case 'line_overflow_summary':
      return tp('warn.lineOverflowMore', detail.additional_pages, {
        count: fi(detail.additional_pages),
      });
    case 'source_pdf_damaged':
      if (detail.page != null) {
        return t('warn.sourcePdfMissingPageContent', { page: String(detail.page) });
      }
      if (detail.missing_pages != null) {
        return tp('warn.sourcePdfDamagedMissingPages', detail.missing_pages, {
          count: fi(detail.missing_pages),
        });
      }
      return t('warn.sourcePdfDamaged');
    case 'source_pdf_form_appearance':
      return tp('warn.sourcePdfFormAppearance', detail.count, {
        page: String(detail.page),
        count: fi(detail.count),
      });
    case 'source_pdf_unflattened_annotations':
      return tp('warn.sourcePdfUnflattenedAnnotations', detail.count, {
        page: String(detail.page),
        count: fi(detail.count),
      });
    case 'source_pdf_unknown_filter':
      return t('warn.sourcePdfUnknownFilter', { page: String(detail.page) });
    case 'source_pdf_recovered_streams':
      return t('warn.sourcePdfRecoveredStreams', { page: String(detail.page) });
    case 'source_pdf_undecodable_streams':
      return tp('warn.sourcePdfUndecodableStreams', detail.count, {
        page: String(detail.page),
        count: fi(detail.count),
      });
    case 'mixed_page_sizes':
      return t('warn.mixedPageSizes', {
        minW: f1(detail.min_w_mm),
        maxW: f1(detail.max_w_mm),
        minH: f1(detail.min_h_mm),
        maxH: f1(detail.max_h_mm),
      });
    case 'dropped_content':
      return t('warn.droppedContent', { detail: detail.detail });
    case 'epub_drm_detected':
      return t('warn.epubDrmDetected');
    case 'archive_duplicate_entry':
      return t('warn.archiveDuplicateEntry', { entry: detail.entry });
    case 'epub_legacy_encoding':
      return t('warn.epubLegacyEncoding', { path: detail.path });
    case 'epub_duplicate_spine_item':
      return t('warn.epubDuplicateSpineItem', { idref: detail.idref });
    case 'epub_missing_spine_file':
      return t('warn.epubMissingSpineFile', { path: detail.path });
    case 'epub_unknown_spine_idref':
      return t('warn.epubUnknownSpineIdref', { idref: detail.idref });
    case 'epub_language_mismatch':
      return t('warn.epubLanguageMismatch', {
        opf: detail.opf_lang,
        xhtml: detail.xhtml_lang,
      });
    case 'epub_rtl_direction_conflict':
      return t('warn.epubRtlDirectionConflict');
    case 'epub_structure_policy_ignored':
      return t('warn.epubStructurePolicyIgnored');
    case 'epub_structure_policy_without_toc':
      return t('warn.epubStructurePolicyWithoutToc');
    case 'html_structure_policy_ignored':
      return t('warn.htmlStructurePolicyIgnored');
    case 'epub_navigation_lists_skipped':
      return t('warn.epubNavigationListsSkipped');
    case 'epub_title_truncated':
      return t('warn.epubTitleTruncated', {
        original: fi(detail.original_len),
        max: fi(detail.max_len),
      });
    case 'epub_unrecognized_direction':
      return t('warn.epubUnrecognizedDirection', { value: detail.value });
    case 'epub_unrecognized_writing_mode':
      return t('warn.epubUnrecognizedWritingMode', { value: detail.value });
    case 'epub_malformed_data_image':
      return t('warn.epubMalformedDataImage', { path: detail.path });
    case 'import_text_hidden_by_unclosed_tag':
      return tp('warn.importTextHiddenByUnclosedTag', detail.words, {
        count: fi(detail.words),
        path: detail.path,
        element: detail.element,
      });
    case 'import_remote_image_omitted':
      return t('warn.epubRemoteImageOmitted', { path: detail.path, url: detail.url });
    case 'import_missing_image':
      return t('warn.epubMissingImage', { path: detail.path, image: detail.image_path });
    case 'markdown_local_image_omitted':
      return t('warn.markdownLocalImageOmitted', { path: detail.path });
    case 'markdown_links_stripped':
      return tp('warn.markdownLinksStripped', detail.count, { count: fi(detail.count) });
    case 'markdown_nested_lists_flattened':
      return tp('warn.markdownNestedListsFlattened', detail.count, { count: fi(detail.count) });
    case 'markdown_code_blocks_flattened':
      return tp('warn.markdownCodeBlocksFlattened', detail.count, { count: fi(detail.count) });
    case 'import_inline_images_moved':
      return tp('warn.importInlineImagesMoved', detail.count, { count: fi(detail.count) });
    case 'import_notes_inferred':
      return tp('warn.importNotesInferred', detail.count, { count: fi(detail.count) });
    case 'import_emptied_notes_removed':
      return tp('warn.importEmptiedNotesRemoved', detail.count, { count: fi(detail.count) });
    case 'import_rich_notes_kept':
      return tp('warn.importRichNotesKept', detail.count, { count: fi(detail.count) });
    case 'import_preformatted_blocks_flattened':
      return tp('warn.importPreformattedBlocksFlattened', detail.count, { count: fi(detail.count) });
    case 'markdown_strikethrough_flattened':
      return tp('warn.markdownStrikethroughFlattened', detail.count, { count: fi(detail.count) });
    case 'markdown_unresolved_footnote':
      return t('warn.markdownUnresolvedFootnote', { label: detail.label });
    case 'markdown_malformed_frontmatter':
      return t('warn.markdownMalformedFrontmatter');
    case 'markdown_complex_table_truncated':
      return t('warn.markdownComplexTableTruncated', {
        original: fi(detail.original_columns),
        max: fi(detail.max_columns),
      });
    case 'docx_unresolved_note':
      if (detail.id == null) {
        return t(detail.endnote ? 'warn.docxUnresolvedEndnoteNoId' : 'warn.docxUnresolvedFootnoteNoId');
      }
      return t(detail.endnote ? 'warn.docxUnresolvedEndnote' : 'warn.docxUnresolvedFootnote', {
        id: detail.id,
      });
    case 'docx_track_changes_resolved':
      return t('warn.docxTrackChangesResolved', {
        insertions: fi(detail.insertions),
        deletions: fi(detail.deletions),
      });
    case 'docx_comments_omitted':
      return tp('warn.docxCommentsOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_headers_footers_omitted':
      return tp('warn.docxHeadersFootersOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_fields_omitted':
      return tp('warn.docxFieldsOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_fields_flattened':
      return tp('warn.docxFieldsFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_links_stripped':
      return tp('warn.docxLinksStripped', detail.count, { count: fi(detail.count) });
    case 'docx_hidden_text_omitted':
      return tp('warn.docxHiddenTextOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_drop_caps_flattened':
      return tp('warn.docxDropCapsFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_bidi_overrides_flattened':
      return tp('warn.docxBidiOverridesFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_text_casing_flattened':
      return tp('warn.docxTextCasingFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_symbols_omitted':
      return tp('warn.docxSymbolsOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_text_boxes_dropped':
      return tp('warn.docxTextBoxesDropped', detail.count, { count: fi(detail.count) });
    case 'docx_shapes_omitted':
      return tp('warn.docxShapesOmitted', detail.count, { count: fi(detail.count) });
    case 'docx_equations_flattened':
      return tp('warn.docxEquationsFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_floating_images_inlined':
      return tp('warn.docxFloatingImagesInlined', detail.count, { count: fi(detail.count) });
    case 'docx_unsupported_media':
      return tp('warn.docxUnsupportedMedia', detail.count, {
        count: fi(detail.count),
        formats: detail.formats,
      });
    case 'docx_complex_tables_simplified':
      return tp('warn.docxComplexTablesSimplified', detail.count, { count: fi(detail.count) });
    case 'docx_nested_lists_flattened':
      return tp('warn.docxNestedListsFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_strikethrough_flattened':
      return tp('warn.docxStrikethroughFlattened', detail.count, { count: fi(detail.count) });
    case 'docx_macros_ignored':
      return t('warn.docxMacrosIgnored');
    case 'docx_export_svg_compatibility':
      return tp('warn.docxExportSvgCompatibility', detail.count, { count: fi(detail.count) });
    case 'docx_export_page_number_parity':
      return t('warn.docxExportPageNumberParity', { first: fi(detail.first) });
    case 'export_hidden_images_omitted':
      return tp('warn.exportHiddenImagesOmitted', detail.count, { count: fi(detail.count) });
    case 'export_image_omitted':
      return t('warn.exportImageOmitted', { asset: detail.asset_id });
    case 'export_webp_transcoded_to_png':
      return tp('warn.exportWebpTranscodedToPng', detail.count, { count: fi(detail.count) });
    case 'export_markdown_preformatted_flattened':
      return tp('warn.exportMarkdownPreformattedFlattened', detail.count, {
        count: fi(detail.count),
      });
    case 'export_markdown_containers_flattened':
      return tp('warn.exportMarkdownContainersFlattened', detail.count, {
        count: fi(detail.count),
      });
    case 'export_markdown_images_omitted':
      return tp('warn.exportMarkdownImagesOmitted', detail.count, { count: fi(detail.count) });
    case 'export_markdown_alignment_dropped':
      return tp('warn.exportMarkdownAlignmentDropped', detail.count, { count: fi(detail.count) });
    case 'export_markdown_list_numbering_dropped':
      return tp('warn.exportMarkdownListNumberingDropped', detail.count, {
        count: fi(detail.count),
      });
    case 'export_markdown_table_header_added':
      return tp('warn.exportMarkdownTableHeaderAdded', detail.count, { count: fi(detail.count) });
    case 'typst_bundle_font_skipped':
      if (detail.reason === 'license_not_editable') {
        return t('warn.typstBundleFontSkippedLicense', { font: detail.family });
      }
      if (detail.reason === 'system_fonts_excluded') {
        return t('warn.typstBundleFontSkippedSystem', { font: detail.family });
      }
      return t('warn.typstBundleFontSkippedTooLarge', { font: detail.family });
    case 'preset_asset_not_loaded':
      return t('warn.presetAssetNotLoaded', { asset: detail.asset_id, role: detail.role });
    case 'preset_asset_hash_mismatch':
      return t('warn.presetAssetHashMismatch', { asset: detail.asset_id, role: detail.role });
    case 'preset_asset_shadowed_by_book':
      return t('warn.presetAssetShadowedByBook', { asset: detail.asset_id, role: detail.role });
    case 'preset_font_not_loaded':
      return t('warn.presetFontNotLoaded', { font: detail.font_family });
    case 'preset_newer_version':
      return t('warn.presetNewerVersion', {
        version: fi(detail.schema_version),
        supported: fi(detail.supported_version),
      });
    case 'preset_pdf_typography_skipped':
      return t('warn.presetPdfTypographySkipped');
    case 'preset_warnings_omitted':
      return tp('warn.presetWarningsOmitted', detail.count, { count: fi(detail.count) });
    case 'combine_language_mismatch':
      return t('warn.combineLanguageMismatch', {
        primary: detail.primary_lang,
        other: detail.other_lang,
      });
    case 'combine_direction_mismatch':
      return t('warn.combineDirectionMismatch');
    case 'undo_budget_exceeded':
      return t('warn.undoBudgetExceeded');
    case 'archive_newer_version':
      return t('warn.archiveNewerVersion', { found: detail.found, supported: detail.supported });
    case 'import_title_paragraph_removed':
      return t('warn.importTitleParagraphRemoved', { title: detail.title });
    case 'import_no_headings_single_chapter':
      return t('warn.importNoHeadingsSingleChapter', { format: formatSourceFormatLabel(detail.format, t) });
    case 'import_structure_summary': {
      const format = formatSourceFormatLabel(detail.format, t);
      const chapters = tp('warn.importChaptersCount', detail.chapter_count, {
        count: fi(detail.chapter_count),
      });
      const rule = formatImportSplitRule(detail.split_rule, t);
      if (detail.part_count > 0) {
        const parts = tp('warn.importPartsCount', detail.part_count, {
          count: fi(detail.part_count),
        });
        return t('warn.importStructurePartsAndChapters', { format, parts, chapters, rule });
      }
      return t('warn.importStructureChapters', { format, chapters, rule });
    }
    case 'import_policy_levels_missing': {
      const policy = detail.policy === 'auto'
        ? t('import.structurePolicyAuto')
        : t(STRUCTURE_POLICY_KEYS[detail.policy]);
      const levels = detail.present_levels.map((level) => fi(level)).join(', ');
      const key = detail.format === 'epub'
        ? 'warn.importPolicyLevelsMissingEpub'
        : 'warn.importPolicyLevelsMissing';
      return tp(key, detail.present_levels.length, { policy, levels });
    }
    case 'import_untitled_headings': {
      const { untitled_chapters: chapterCount, untitled_parts: partCount } = detail;
      if (partCount > 0 && chapterCount > 0) {
        return t('warn.importUntitledPartsAndChapters', {
          parts: tp('warn.importPartsCount', partCount, { count: fi(partCount) }),
          chapters: tp('warn.importChaptersCount', chapterCount, { count: fi(chapterCount) }),
        });
      }
      if (partCount > 0) {
        return tp('warn.importUntitledParts', partCount, { count: fi(partCount) });
      }
      return tp('warn.importUntitledChapters', chapterCount, { count: fi(chapterCount) });
    }
    case 'epub_remote_spine_item_omitted':
      return t('warn.epubRemoteSpineItemOmitted', { idref: detail.idref, url: detail.url });
    case 'epub_complex_css_budget_reached':
      return t('warn.epubComplexCssBudgetReached', { path: detail.path });
    case 'epub_css_rule_limit_reached':
      return t('warn.epubCssRuleLimitReached', { path: detail.path });
    case 'epub_warnings_omitted':
      return tp('warn.epubWarningsOmitted', detail.count, { count: fi(detail.count) });
    case 'book_rtl_direction_mismatch': {
      const key = detail.text_rtl ? 'warn.bookRtlPageOnly'
        : detail.page_rtl ? 'warn.bookRtlTextOnly'
        : 'warn.bookRtlDirectionMismatch';
      return t(key, { lang: detail.lang, id: String(detail.volume_id) });
    }
    case 'book_rtl_text_direction_mismatch':
      return t('warn.bookRtlTextDirectionMismatch', { lang: detail.lang });
    case 'body_script_direction_mismatch':
      return detail.rtl_text
        ? t('warn.bodyScriptRtlInLtr', {
            rtl: fi(detail.rtl_letters),
            ltr: fi(detail.ltr_letters),
          })
        : t('warn.bodyScriptLtrInRtl', {
            ltr: fi(detail.ltr_letters),
            rtl: fi(detail.rtl_letters),
          });
    case 'text_page_direction_mismatch':
      return detail.rtl_text ? t('warn.textRtlPageLtr') : t('warn.textLtrPageRtl');
    case 'book_cjk_default_ltr':
      return t('warn.bookCjkDefaultLtr', { lang: detail.lang });
    case 'plate_caption_long':
      return t('warn.plateCaptionLong', { asset: detail.asset_id });
    case 'unreadable_image':
      return t('warn.unreadableImage', {
        asset: detail.asset_id,
        chapter: detail.chapter_title,
      });
    case 'svg_ignores_raster_settings':
      return t('warn.svgIgnoresRasterSettings', { asset: detail.asset_id });
    case 'unassigned_chapters':
      return tp('warn.unassignedChapters', detail.count, { count: fi(detail.count) });
    case 'nudge_same_page_skipped':
      return tp('warn.nudgeSamePageSkipped', detail.after_count, {
        before: fi(detail.before_count),
        after: fi(detail.after_count),
      });
    case 'fallback_fonts_not_embedded':
      return t('warn.fallbackFontsNotEmbedded');
    case 'system_font_not_embedded':
      return detail.reason === 'restricted_license'
        ? t('warn.systemFontNotEmbeddedRestricted', { font: detail.family })
        : t('warn.systemFontNotEmbeddedTooLarge', { font: detail.family });
    case 'split_container_exceeded':
      return t('warn.splitContainerExceeded', {
        container: detail.container_title,
        pages: fi(detail.estimated_pages),
        target: fi(detail.target_pages),
        books: fi(detail.volume_count),
      });
    case 'split_added_pages_changed':
      return [
        detail.removed ? tp('warn.splitInsertsRemoved', detail.removed) : '',
        detail.added ? tp('warn.splitInsertsAdded', detail.added) : '',
      ].filter(Boolean).join(' ');
    case 'book_print_selection_reset': {
      const book = t('structure.splitBookSubtitle', { n: fi(detail.volume_id) });
      return printSelectionNotice(book, detail.page_range, detail.custom_signatures, i18n);
    }
    case 'page_number_start_reset':
      return t('warn.pageNumberStartReset', {
        volume: fi(detail.volume_id),
        chapter: detail.chapter_title,
      });
    case 'page_number_anchor_removed':
      return t('warn.pageNumberAnchorRemoved', {
        volume: fi(detail.volume_id),
        chapter: detail.chapter_title,
      });
    case 'split_volume_overshoot':
      return t('warn.splitVolumeOvershoot', {
        id: fi(detail.volume_id),
        pages: fi(detail.estimated_pages),
        target: fi(detail.target_pages),
      });
    case 'edit_fallback_plain':
      return t('warn.editFallbackPlain');
    case 'edit_lost_ruby':
      return tp('warn.editLostRuby', detail.count, { count: fi(detail.count) });
    case 'edit_lost_footnotes':
      return tp('warn.editLostFootnotes', detail.count, { count: fi(detail.count) });
    case 'edit_lost_formatting':
      return tp('warn.editLostFormatting', detail.count, { count: fi(detail.count) });
    case 'edit_caption_masked':
      return t('warn.editMaskedCaption', { id: detail.asset_id });
    case 'edit_caption_hidden':
      return t('warn.editHiddenImageCaption', { id: detail.asset_id });
    case 'split_compile_limit_exceeded':
      return t('warn.splitCompileLimitExceeded', {
        id: fi(detail.volume_id),
        pages: fi(detail.estimated_pages),
        words: fi(detail.words),
        maxPages: fi(detail.max_pages),
        maxWords: fi(detail.max_words),
      });
  }
  const _exhaustive: never = detail;
  return String(_exhaustive);
}

/**
 * Formats a `StructuredWarning` in the active UI locale using its core-typed `detail` payload,
 * locale number formatting, and plural rules; falls back to the English `message` when a warning
 * has no structured detail.
 */
export function formatStructuredWarning(
  warn: Pick<StructuredWarning, 'code' | 'message' | 'detail' | 'source_file'>,
  i18n: WarningI18n = defaultTranslator,
): string {
  const body = warn.detail ? formatWarningDetail(warn.detail, i18n) : sentence(warn.message);
  if (warn.source_file) {
    return i18n.t('warn.withSourceFile', { file: warn.source_file, message: body });
  }
  return body;
}

/**
 * The toast for a book that opened: `loaded`, followed by the warning when a later release saved
 * the book, since saving it here drops what that release added.
 */
export function openedBookToast(
  warnings: readonly StructuredWarning[] | undefined,
  loaded: string,
  i18n: WarningI18n,
): { tone: 'ok' | 'warn'; message: string } {
  const newer = warnings?.find((w) => w.detail?.kind === 'archive_newer_version');
  return newer
    ? { tone: 'warn', message: `${loaded} ${formatStructuredWarning(newer, i18n)}` }
    : { tone: 'ok', message: loaded };
}

/** Keep a split footer or toast short even when many books lose a selection. */
export function formatBookChanges(warnings: readonly StructuredWarning[], i18n: WarningI18n): string {
  const resets = warnings.map((w) => w.detail).filter((d) => d?.kind === 'book_print_selection_reset');
  const notices = warnings
    .filter((w) => w.detail?.kind === 'split_added_pages_changed' || w.detail?.kind === 'undo_budget_exceeded')
    .map((w) => formatStructuredWarning(w, i18n));
  if (resets.length > 1) {
    notices.push(printSelectionNotice(
      i18n.tp('structure.booksCount', resets.length),
      resets.some((d) => d.page_range),
      resets.some((d) => d.custom_signatures),
      i18n,
    ));
  } else if (resets[0]) {
    notices.push(formatWarningDetail(resets[0], i18n));
  }
  return notices.join(' ');
}

/** Print reports need a source-page locator when the message does not already give one. */
export function formatStructuredWarningAtPage(
  warn: Pick<StructuredWarning, 'code' | 'message' | 'detail' | 'source_file' | 'page'>,
  i18n: WarningI18n = defaultTranslator,
): string {
  const text = formatStructuredWarning(warn, i18n);
  if (!warn.page || (warn.detail && 'page' in warn.detail && warn.detail.page != null)) return text;
  return `${i18n.t('canvas.pageNum', { page: warn.page })} · ${text}`;
}

/** The typed warnings when the core sent them, else the plain strings as `general` warnings. */
export function toStructuredList(
  structured: StructuredWarning[] | undefined,
  fallbackStrings: string[] | undefined,
): StructuredWarning[] {
  if (structured && structured.length > 0) {
    return structured;
  }
  return (fallbackStrings ?? []).map((message) => ({
    code: 'general',
    message,
    informational: false,
  }));
}

/**
 * True for a notice the core flags `informational`: it only records what an import or export
 * did and asks nothing of the user. Such notices stay listed in the Craft Inspector, but no
 * surface counts them as warnings: not a warning count or tip, not the export gate, and not the
 * choice of Inspector section to open. A warning the Studio makes itself is never one.
 */
export function isInformationalWarning(warn: { informational?: boolean }): boolean {
  return warn.informational === true;
}

/**
 * How many warnings a report raises. Informational notes never count; a report without
 * structured warnings counts its plain messages.
 */
export function countReportWarnings(report: {
  warnings: readonly string[];
  structured_warnings: readonly { informational?: boolean }[];
}): number {
  return report.structured_warnings.length > 0
    ? report.structured_warnings.filter((w) => !isInformationalWarning(w)).length
    : report.warnings.length;
}

/**
 * Localizes typed canonical inline markup validation errors returned by `quire-core` so inline
 * block alerts follow the active UI language across all shipped locales with zero regexes.
 */
export function humanizeMarkupError(
  detail: MarkupErrorDetail,
  t: Translate = defaultTranslator.t,
): string {
  switch (detail.kind) {
    case 'unsupported_alias':
      return t('errors.markupUnsupportedAlias', { tag: detail.tag, canonical: detail.canonical });
    case 'unsupported_tag':
      return t('errors.markupUnsupportedTag', { tag: detail.tag });
    case 'tag_attributes':
      return t('errors.markupTagAttributes', { tag: detail.tag });
    case 'mismatched_close':
      return t('errors.markupMismatchedClose', {
        found: detail.found,
        expected: detail.expected,
      });
    case 'closing_br':
      return t('errors.markupBrClose');
    case 'unexpected_close':
      return t('errors.markupUnexpectedClose', { tag: detail.tag });
    case 'self_closing':
      return t('errors.markupSelfClosing', { tag: detail.tag });
    case 'unclosed_tag':
      return t('errors.markupUnclosed', { tag: detail.tag, expected: detail.expected });
    case 'nested_footnote':
      return t('errors.markupNestedFootnote');
    case 'empty_tag':
      return t('errors.markupEmptyTag', { tag: detail.tag });
    case 'nested_in_plain_tag':
      return t('errors.markupNoNestedInTag', { tag: detail.tag });
    case 'rt_outside_ruby':
      return t('errors.markupRtOutsideRuby');
    case 'ruby_format':
      return t('errors.markupRubyFormat');
    case 'unescaped_lt':
      return t('errors.markupUnescapedLt');
    case 'malformed_close':
      return t('errors.markupMalformedClose', { tag: detail.tag });
    case 'invalid_entity':
      return t('errors.markupInvalidEntity', { entity: detail.entity });
    case 'nesting_too_deep':
      return t('errors.markupTooDeep', { max: String(detail.max) });
    case 'too_large':
    case 'nul_byte':
      return t('errors.markupTooLarge');
  }
  const _exhaustive: never = detail;
  return String(_exhaustive);
}
