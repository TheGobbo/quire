import { QuireError, type MemoryProfile } from '@/client/types';
import { defaultTranslator, type Translate } from '@/i18n';

export { QuireError };

/** Parsed numbers from the engine's single-volume size guard (`SessionError::VolumeTooLarge`). */
export interface OversizeDetails {
  volumeId: number;
  words: number;
  estimatedPages: number;
  maxWords: number;
  maxPages: number;
}

export interface HumanError {
  /** `oversize` lets the UI offer the split actions instead of only a message. */
  kind: 'oversize' | 'generic';
  /** Plain-language one-liner for toasts. Never contains engine tool names. */
  message: string;
  /** The unmodified engine/transport message, kept for the Craft Inspector. */
  raw: string;
  /** True when `message` is already a complete, localized user-facing sentence. */
  localized?: boolean;
  oversize?: OversizeDetails;
}

// mirrors crates/quire-core/src/typeset/mod.rs (MAX_COMPILE_WORDS, MAX_COMPILE_EST_PAGES, MemoryProfile)
export const MEMORY_PROFILE_LIMITS: Record<
  MemoryProfile,
  { maxWords: number; maxPages: number; previewPages: number; maxCanvasDpr: number }
> = {
  low_memory: { maxWords: 150_000, maxPages: 500, previewPages: 2, maxCanvasDpr: 1 },
  balanced: { maxWords: 450_000, maxPages: 1_500, previewPages: 6, maxCanvasDpr: 2 },
  fast: { maxWords: 450_000, maxPages: 1_500, previewPages: 6, maxCanvasDpr: 2 },
};

const OVERSIZE_RE =
  /volume (\d+) is too large for a single compile \((\d+) words, ~(\d+) est\. pages; limit (\d+) words \/ (\d+) pages\)/;

const ARCHIVE_ERROR_RE =
  /project archive failed|unsupported or invalid project archive version|missing project\.json/i;

const STRUCTURE_VALIDATION_RE =
  /duplicate node_id|unknown node_id|duplicate physical volume|at least one physical volume|empty node_ids|zero content nodes|chapter_overrides|divider_page_assets|keep_with_next_blocks|must not reference literary|already assigned/i;

const SETTINGS_VALIDATION_RE =
  /trim[_ ]width|trim[_ ]height|margin_|horizontal margins|vertical margins|font_size|leading_pt|indent_em|chapter_break|chapter_top|scene_break|paper_caliper|sheet_width|sheet_height|sheet_margin|creep|page_range|custom_signatures|sheets_per_signature|sewing_marks|toc\.depth|page dimensions|page_count|must be between|must be finite/i;

export function parseOversizeError(raw: string): OversizeDetails | null {
  const m = OVERSIZE_RE.exec(raw);
  if (!m) return null;
  return {
    volumeId: Number(m[1]),
    words: Number(m[2]),
    estimatedPages: Number(m[3]),
    maxWords: Number(m[4]),
    maxPages: Number(m[5]),
  };
}

/** A byte limit in whole KB below 1 MiB, else in MB with at most one decimal. */
function formatByteLimit(bytes: number, t: Translate): string {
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

/** Drops engine hints such as `; run set_physical_splits (...) first` and localizes snake_case field names. */
function stripToolHints(raw: string, t: Translate): string {
  return raw
    .replace(/;\s*(?:run|call)\s+[a-z]+_[a-z_]+[^;]*$/i, '')
    .replace(/\bimage\s+width_percent\b/gi, t('images.widthPercent'))
    .replace(/\bwidth_percent\b/g, t('images.widthPercent'))
    .replace(/\bvolume title\b/gi, t('errors.field.volumeTitle'))
    .replace(/\btarget_pages\b/g, t('errors.field.targetPages'))
    .replace(/\bleading_pt\b/g, t('errors.field.leading'))
    .replace(/\bmax_leading_delta_pt\b/g, t('inspector.maxLeading'))
    .replace(/\bmax_tracking_em\b/g, t('inspector.maxTracking'))
    .replace(/\bfont_size_pt\b/g, t('errors.field.fontSize'))
    .replace(/\bindent_em\b/g, t('errors.field.indent'))
    .replace(/\bchapter_top_space_mm\b/g, t('typeset.chapterTopSpace'))
    .replace(/\bpaper_caliper_mm\b/g, t('impose.caliper'))
    .replace(/\bcreep_mm\b/g, t('impose.creep'))
    // `creep_excessive` names the effective creep, which is not always `creep_mm`.
    .replace(/^creep(?= \(\d)/, t('impose.creep'))
    .replace(/\bsheets_per_signature\b/g, t('impose.sheetsPerSig'))
    .replace(/\bmargin_inner_mm\b/g, t('inspector.actInnerMargin'))
    .replace(/\bmargin_outer_mm\b/g, t('errors.field.marginOuter'))
    .replace(/\bmargin_top_mm\b/g, t('errors.field.marginTop'))
    .replace(/\bmargin_bottom_mm\b/g, t('errors.field.marginBottom'))
    .replace(/\btrim_width_mm\b/g, t('errors.field.trimWidth'))
    .replace(/\btrim_height_mm\b/g, t('errors.field.trimHeight'))
    .replace(/\bsheet_width_mm\b/g, t('impose.sheetWidth'))
    .replace(/\bsheet_height_mm\b/g, t('impose.sheetHeight'))
    .replace(/\bback_offset_x_mm\b/g, t('impose.offsetX'))
    .replace(/\bback_offset_y_mm\b/g, t('impose.offsetY'))
    .replace(/\bpage_range\b/g, t('impose.pageRange'))
    .replace(/\bcustom_signatures\b/g, t('impose.customSigs'))
    .replace(/\bsheet_margin_mm\b/g, t('impose.sheetMargin'))
    .replace(/\bsewing_marks\.stations\b/g, t('impose.sewingStations'))
    .replace(/\bsewing_marks\.margin_mm\b/g, t('impose.sewingMargin'))
    .replace(/\bsewing_marks\.tape_width_mm\b/g, t('impose.sewingTape'))
    .replace(/\bsignature_index\b/g, t('errors.field.signatureIndex'))
    .trim();
}

const VALUE_BETWEEN_RE =
  /^(.+?)\s+must be between\s+([^\s]+)\s+and\s+([^\s(]+)(?:\s+(mm|pt|em|%|characters|pages|sheets|lines|px|stations))?(?:\s*\(got [^)]+\))?\.?$/i;

function localizeRangeUnit(unit: string, t: Translate): string {
  switch (unit.toLowerCase()) {
    case 'characters':
      return t('errors.field.characters');
    case 'pages':
      return t('errors.field.pages');
    case 'sheets':
      return t('errors.field.sheets');
    case 'lines':
      return t('errors.field.lines');
    case 'stations':
      return t('errors.field.stations');
    default:
      return unit;
  }
}

const MCP_INVALID_ARG_RE =
  /^invalid argument '(?:(?:patch|spec)\.)?(?:(?:toc|drop_cap|sewing_marks|chapter_overrides\.\d+)\.)?([^']+)':\s*(.+)$/i;

function formatRangeValidation(raw: string, t: Translate): string | null {
  const trimmed = raw.trim();
  const unwrapped = MCP_INVALID_ARG_RE.exec(trimmed);
  const candidate = unwrapped ? `${unwrapped[1]} ${unwrapped[2]}` : trimmed;
  const m = VALUE_BETWEEN_RE.exec(candidate);
  if (!m) return null;
  const field = stripToolHints(m[1], t);
  if (!field) return null;
  const min = m[2];
  const max = m[4] ? `${m[3]} ${localizeRangeUnit(m[4], t)}` : m[3];
  const cappedField = field.charAt(0).toUpperCase() + field.slice(1);
  return t('errors.valueBetween', { field: cappedField, min, max });
}

function sentence(text: string): string {
  const trimmed = text.trim();
  if (!trimmed) return trimmed;
  const capped = trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
  return /[.!?…]$/.test(capped) ? capped : `${capped}.`;
}

function archiveCause(raw: string, t: Translate): string | null {
  if (/missing project\.json/i.test(raw)) return t('errors.archiveCauseMissingManifest');
  if (/unsupported or invalid project archive version/i.test(raw)) {
    return t('errors.archiveCauseUnsupportedVersion');
  }
  if (
    /missing asset|missing source\.pdf|missing pdf_source|missing source PDF|unknown asset|not found in project/i.test(
      raw,
    )
  ) {
    return t('errors.archiveCauseMissingAsset');
  }
  if (/size limit/i.test(raw)) return t('errors.archiveCauseSizeLimit');
  if (/unsafe or disallowed archive entry path/i.test(raw)) {
    return t('errors.archiveCauseUnsafePath');
  }
  if (/invalid embedded PDF|not a valid PDF|encrypted or password-protected/i.test(raw)) {
    return t('errors.archiveCauseCorruptPdf');
  }
  if (STRUCTURE_VALIDATION_RE.test(raw)) {
    return t('errors.archiveCauseInvalidStructure');
  }
  if (SETTINGS_VALIDATION_RE.test(raw)) {
    return t('errors.archiveCauseInvalidSettings');
  }
  if (/manifest serialization error|serde|json/i.test(raw)) {
    return t('errors.archiveCauseBadManifest');
  }
  if (/zip archive error|invalid zip|central directory|eocd|corrupt/i.test(raw)) {
    return t('errors.archiveCauseCorruptZip');
  }
  return null;
}

function importCause(raw: string, t: Translate): string {
  if (/DRM-protected|encryption\.xml/i.test(raw)) return t('errors.importCauseDrm');
  if (/exceeds import content limit/i.test(raw)) return t('errors.importCauseContentLimit');
  if (/decompressed size limit|size limit/i.test(raw)) return t('errors.importCauseSizeLimit');
  if (/not a valid ZIP\/EPUB|invalid Zip archive|central directory/i.test(raw)) {
    return t('errors.importCauseNotZip');
  }
  if (/container\.xml|OPF|rootfile/i.test(raw)) return t('errors.importCauseMissingPackage');
  if (/no readable (?:XHTML )?chapters|empty spine/i.test(raw)) {
    return t('errors.importCauseNoChapters');
  }
  if (/xml\/html parse error|malformed|roxmltree|quick-xml/i.test(raw)) {
    return t('errors.importCauseMalformedXml');
  }
  if (/corrupt or unreadable container/i.test(raw)) {
    return t('errors.importCauseCorruptContainer');
  }
  return t('errors.inspectDetails');
}

function extractVolumeIdFromText(raw: string): string {
  const m = /(?:physical\s+)?volume\s+(\d+)/i.exec(raw) ?? /\b(\d+)\b/.exec(raw);
  return m ? m[1] : '?';
}

function classifyByQuireCode(
  err: QuireError,
  raw: string,
  t: Translate,
  generic: (message: string, localized?: boolean) => HumanError,
): HumanError | null {
  switch (err.code) {
    case 'volume_too_large': {
      const oversize: OversizeDetails | null = err.oversize
        ? {
            volumeId: err.oversize.volume_id,
            words: err.oversize.words,
            estimatedPages: err.oversize.estimated_pages,
            maxWords: err.oversize.max_words,
            maxPages: err.oversize.max_pages,
          }
        : parseOversizeError(raw);
      if (oversize) {
        return {
          kind: 'oversize',
          raw,
          localized: true,
          oversize,
          message: t('errors.oversize', {
            id: oversize.volumeId,
            pages: oversize.estimatedPages.toLocaleString(),
            maxPages: oversize.maxPages.toLocaleString(),
          }),
        };
      }
      return null;
    }
    case 'no_project':
      return generic(t('errors.noProject'));
    case 'volume_not_found':
      return generic(t('errors.volumeNotFound', { id: extractVolumeIdFromText(raw) }));
    case 'node_not_found':
      return generic(t('errors.nodeNotFound'));
    case 'asset_not_found':
      return generic(t('errors.assetNotFound'));
    case 'empty_volume':
      return generic(t('errors.emptyVolume', { id: extractVolumeIdFromText(raw) }));
    case 'nothing_to_undo':
      return generic(t('errors.nothingToUndo'));
    case 'nothing_to_redo':
      return generic(t('errors.nothingToRedo'));
    case 'unsupported_for_pdf':
      return generic(t('errors.epubOnly'));
    case 'archive_failed': {
      const cause = archiveCause(raw, t);
      return generic(
        cause ? t('errors.archiveFailedWithCause', { cause }) : t('errors.archiveFailed'),
      );
    }
    case 'pdf_import_failed': {
      if (/encrypted or password-protected/i.test(raw)) return generic(t('errors.pdfEncrypted'));
      if (/source PDF contains no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
      if (/exceeds|size limit|too large|maximum.*pages/i.test(raw)) {
        return generic(t('errors.pdfImportFailed', { cause: t('errors.pdfCauseTooLarge') }));
      }
      if (
        /not a valid PDF document|failed to parse source PDF|invalid PDF structure|missing PDF catalog|MediaBox|corrupt|parse/i.test(
          raw,
        )
      ) {
        return generic(t('errors.pdfInvalid'));
      }
      return generic(t('errors.pdfImportFailed', { cause: t('errors.inspectDetails') }));
    }
    case 'import_failed': {
      if (/named \.quire|cannot be imported as a source book/i.test(raw)) {
        return generic(t('errors.quireAsSource'));
      }
      if (/unsupported source format/i.test(raw)) return generic(t('errors.unsupportedFormat'));
      if (/empty upload body|0 bytes/i.test(raw)) return generic(t('errors.emptyFile'));
      return generic(t('errors.importFailed', { cause: importCause(raw, t) }));
    }
    case 'typeset_failed': {
      const cause = /no fonts loaded/i.test(raw)
        ? t('errors.typesetCauseNoFonts')
        : t('errors.inspectDetails');
      return generic(t('errors.typesetFailed', { cause }));
    }
    case 'impose_failed': {
      if (/empty|no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
      if (/encrypted/i.test(raw)) return generic(t('errors.pdfEncrypted'));
      const cause =
        /invalid imposition option|page_range|custom_signatures|sheet_width|sheet_height|sheets_per_signature|creep|signature_index/i.test(
          raw,
        )
          ? t('errors.imposeCauseInvalidOption')
          : t('errors.inspectDetails');
      return generic(t('errors.imposeFailed', { cause }));
    }
    default:
      return null;
  }
}

/**
 * Turns a raw engine or transport error into bindery-language guidance for the Studio UI.
 * Prefers structured `QuireError` codes/details over prose matching; the raw text stays available
 * in `raw` for Settings -> Diagnostics.
 */
export function humanizeError(errOrRaw: unknown, t: Translate): HumanError {
  const raw = errOrRaw instanceof Error ? errOrRaw.message : String(errOrRaw);

  const generic = (message: string, localized = true): HumanError => ({
    kind: 'generic',
    raw,
    localized,
    message,
  });

  if (errOrRaw instanceof QuireError && errOrRaw.code) {
    const structured = classifyByQuireCode(errOrRaw, raw, t, generic);
    if (structured) return structured;
  }

  const oversize = parseOversizeError(raw);
  if (oversize) {
    return {
      kind: 'oversize',
      raw,
      localized: true,
      oversize,
      message: t('errors.oversize', {
        id: oversize.volumeId,
        pages: oversize.estimatedPages.toLocaleString(),
        maxPages: oversize.maxPages.toLocaleString(),
      }),
    };
  }

  if (/too many concurrent connections/i.test(raw)) {
    return generic(t('errors.tooManyConnections'));
  }
  if (/maximum active MCP sessions|too many active|server busy/i.test(raw)) {
    return generic(t('errors.serverBusy'));
  }
  if (/HTTP 503/i.test(raw)) {
    return generic(t('errors.tooManyConnections'));
  }
  if (/no project loaded/i.test(raw)) return generic(t('errors.noProject'));
  let m = /physical volume (\d+) not found/i.exec(raw);
  if (m) return generic(t('errors.volumeNotFound', { id: m[1] }));
  if (/literary node \d+ not found/i.test(raw)) return generic(t('errors.nodeNotFound'));
  m = /volume (\d+) has no chapters to preview/i.exec(raw);
  if (m) return generic(t('errors.emptyVolume', { id: m[1] }));
  if (/nothing to undo/i.test(raw)) return generic(t('errors.nothingToUndo'));
  if (/nothing to redo/i.test(raw)) return generic(t('errors.nothingToRedo'));
  if (/only available for EPUB projects/i.test(raw)) return generic(t('errors.epubOnly'));
  if (ARCHIVE_ERROR_RE.test(raw)) {
    const cause = archiveCause(raw, t);
    return generic(
      cause ? t('errors.archiveFailedWithCause', { cause }) : t('errors.archiveFailed'),
    );
  }
  if (/encrypted or password-protected/i.test(raw)) return generic(t('errors.pdfEncrypted'));
  if (/not a valid PDF document|failed to parse source PDF/i.test(raw)) {
    return generic(t('errors.pdfInvalid'));
  }
  m = /request body exceeds (\d+) byte limit/i.exec(raw);
  if (m) return generic(t('errors.requestTooLarge', { size: formatByteLimit(Number(m[1]), t) }));
  if (/empty upload body|0 bytes/i.test(raw)) return generic(t('errors.emptyFile'));
  if (/named \.quire|cannot be imported as a source book/i.test(raw)) {
    return generic(t('errors.quireAsSource'));
  }
  if (/unsupported source format/i.test(raw)) return generic(t('errors.unsupportedFormat'));
  if (/source PDF contains no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
  if (/book contains no illustrations to export/i.test(raw)) {
    return generic(t('errors.noIllustrations'));
  }
  if (/asset ['"][^'"]+['"] not found/i.test(raw)) {
    return generic(t('errors.assetNotFound'));
  }
  if (/image file exceeds maximum size/i.test(raw)) {
    return generic(t('errors.imageTooLarge'));
  }
  m =
    /(?:caption_override|(?:\bimage\s+)?caption)(?:['"]:)?\s+exceeds maximum length of (\d+) characters \(got (\d+)\)/i.exec(
      raw,
    );
  if (m) {
    return generic(t('err.captionTooLong', { max: m[1], got: m[2] }));
  }
  if (
    /failed to decode raster image|raster image has zero width or height|invalid SVG image|SVG asset is not valid|SVG asset is missing|unsupported (?:raster )?image (?:format|MIME type)/i.test(
      raw,
    )
  ) {
    return generic(t('errors.invalidImage'));
  }
  if (/PDF import failed/i.test(raw)) {
    if (/exceeds|size limit|too large|maximum.*pages/i.test(raw)) {
      return generic(t('errors.pdfImportFailed', { cause: t('errors.pdfCauseTooLarge') }));
    }
    if (/invalid PDF structure|missing PDF catalog|MediaBox|corrupt|parse/i.test(raw)) {
      return generic(t('errors.pdfInvalid'));
    }
    return generic(t('errors.pdfImportFailed', { cause: t('errors.inspectDetails') }));
  }
  if (/source import failed|not a valid ZIP\/EPUB archive/i.test(raw)) {
    return generic(t('errors.importFailed', { cause: importCause(raw, t) }));
  }
  if (/session expired|unknown or expired Mcp-Session-Id/i.test(raw)) {
    return generic(t('errors.sessionExpired'));
  }
  if (/typesetting failed/i.test(raw)) {
    const cause = /no fonts loaded/i.test(raw)
      ? t('errors.typesetCauseNoFonts')
      : t('errors.inspectDetails');
    return generic(t('errors.typesetFailed', { cause }));
  }
  if (/imposition failed/i.test(raw)) {
    if (/empty|no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
    if (/encrypted/i.test(raw)) return generic(t('errors.pdfEncrypted'));
    const cause =
      /invalid imposition option|page_range|custom_signatures|sheet_width|sheet_height|sheets_per_signature|creep|signature_index/i.test(
        raw,
      )
        ? t('errors.imposeCauseInvalidOption')
        : t('errors.inspectDetails');
    return generic(t('errors.imposeFailed', { cause }));
  }
  if (/WASM panic:/i.test(raw)) {
    return generic(t('errors.engineCrashed'));
  }
  if (
    /WASM out of memory|out of memory|memory access out of bounds|WebAssembly\.Memory|allocation failed/i.test(
      raw,
    )
  ) {
    return generic(t('errors.outOfMemory'));
  }
  if (
    /WASM worker crashed|RuntimeError:\s*unreachable|^unreachable$|recursive use of an object/i.test(
      raw,
    )
  ) {
    return generic(t('errors.engineCrashed'));
  }
  if (/Failed to reach Local Native server|Failed to fetch|NetworkError/i.test(raw)) {
    return generic(t('errors.serverUnreachable'));
  }
  const rangeMessage = formatRangeValidation(raw, t);
  if (rangeMessage) {
    return generic(rangeMessage);
  }
  if (STRUCTURE_VALIDATION_RE.test(raw)) {
    return generic(t('errors.invalidStructure'));
  }
  if (SETTINGS_VALIDATION_RE.test(raw)) {
    return generic(t('errors.invalidSettings'));
  }
  const fallback = sentence(stripToolHints(raw, t));
  return fallback ? generic(fallback, false) : generic(t('errors.unknown'), true);
}

/**
 * Turns raw engine warnings (e.g. `page_range selects ...`, `custom_signatures sums to ...`,
 * `trim_marks is enabled ...`) into consistent plain-language bindery notes. Without `t` the
 * notes are English.
 */
export function humanizeWarningText(raw: string, t: Translate = defaultTranslator.t): string {
  if (/trim_marks is enabled/i.test(raw)) {
    return t('warn.trimMarksOmitted');
  }
  const fmtLoss = /edited span crossed (\d+) inline formatting span/i.exec(raw);
  if (fmtLoss) {
    return t('warn.editLostFormatting', { count: fmtLoss[1] });
  }
  const rubyLoss = /edited span overlapped (\d+) ruby\/furigana annotation/i.exec(raw);
  if (rubyLoss) {
    return t('warn.editLostRuby', { count: rubyLoss[1] });
  }
  const fnLoss = /edited span overlapped (\d+) inline footnote/i.exec(raw);
  if (fnLoss) {
    return t('warn.editLostFootnotes', { count: fnLoss[1] });
  }
  if (/block structure could not be partially spliced/i.test(raw)) {
    return t('warn.editFallbackPlain');
  }
  const scaleMatch =
    /(?:source pages|trim size|PDF page size) \(([^)]+mm)\)\s+exceeds?\s+(.+?)\s*\(([^)]+mm)\)(?:.*?scaled down to ([\d.]+%))?/i.exec(
      raw,
    );
  if (scaleMatch) {
    const [, pageDim, cellName, cellDim, pct] = scaleMatch;
    const cleanCell = cellName.replace(/\bthe configured\s+/i, '').trim();
    // Collapse double parentheticals like "the sheet cell (Quarto 2×2) (148.5×105.0 mm)"
    const cellLabel = /\([^)]+\)$/.test(cleanCell)
      ? `${cleanCell.slice(0, -1)}, ${cellDim})`
      : `${cleanCell} (${cellDim})`;
    return pct
      ? t('warn.pagesScaledTo', { page: pageDim, cell: cellLabel, pct })
      : t('warn.pagesWillScale', { page: pageDim, cell: cellLabel });
  }
  const cleaned = stripToolHints(raw, t)
    .replace(/\bcollation_marks\b/g, t('impose.collationMarks'))
    .trim();
  return sentence(cleaned);
}

/**
 * Localizes canonical inline markup validation errors returned by `quire-core` so inline
 * block alerts follow the active UI language across all shipped locales.
 */
export function humanizeMarkupError(raw: string, t: Translate = defaultTranslator.t): string {
  let m = /unsupported tag '([^']+)' at byte \d+; use canonical '([^']+)'/i.exec(raw);
  if (m) return t('errors.markupUnsupportedAlias', { tag: m[1], canonical: m[2] });

  m = /unsupported tag '([^']+)' at byte \d+/i.exec(raw);
  if (m) return t('errors.markupUnsupportedTag', { tag: m[1] });

  m = /(?:malformed or attributed tag|tag) '([^']+)' at byte \d+.*no attributes/i.exec(raw);
  if (m) return t('errors.markupTagAttributes', { tag: m[1] });

  m = /mismatched closing tag '([^']+)' inside <ruby> at byte \d+; expected/i.exec(raw);
  if (m) return t('errors.markupRubyFormat');

  m = /mismatched closing tag '([^']+)' at byte \d+; expected '([^']+)'/i.exec(raw);
  if (m) return t('errors.markupMismatchedClose', { found: m[1], expected: m[2] });

  if (/'<\/br>' at byte \d+ is invalid/i.test(raw)) {
    return t('errors.markupBrClose');
  }

  m = /unexpected closing tag '([^']+)' at byte \d+/i.exec(raw);
  if (m) return t('errors.markupUnexpectedClose', { tag: m[1] });

  m = /tag '([^']+)' at byte \d+ cannot be self-closing/i.exec(raw);
  if (m) return t('errors.markupSelfClosing', { tag: m[1] });

  m = /unclosed '([^']+)' tag(?: starting at byte \d+)?; expected '([^']+)'/i.exec(raw);
  if (m) return t('errors.markupUnclosed', { tag: m[1], expected: m[2] });

  if (/nested <fn> tag at byte \d+ is not allowed/i.test(raw)) {
    return t('errors.markupNestedFootnote');
  }

  if (/<fn> footnote at byte \d+ must not be empty/i.test(raw)) {
    return t('errors.markupEmptyTag', { tag: '<fn>' });
  }

  m = /(<[a-z]+>) at byte \d+ must not be empty/i.exec(raw);
  if (m) return t('errors.markupEmptyTag', { tag: m[1] });

  m = /(<[a-z]+>) cannot contain nested tags/i.exec(raw);
  if (m) return t('errors.markupNoNestedInTag', { tag: m[1] });

  if (/<rt> at byte \d+ is only allowed inside <ruby>/i.test(raw)) {
    return t('errors.markupRtOutsideRuby');
  }

  if (/<ruby>.*(?:<rt>|inside <ruby>)/i.test(raw)) {
    return t('errors.markupRubyFormat');
  }

  if (/unescaped '<'|empty tag '<>'/i.test(raw)) {
    return t('errors.markupUnescapedLt');
  }

  m = /malformed closing tag '([^']+)' at byte \d+/i.exec(raw);
  if (m) return t('errors.markupMalformedClose', { tag: m[1] });

  m =
    /(?:unsupported entity|invalid numeric character reference|invalid Unicode scalar value in character reference|empty numeric character reference) '([^']+)'/i.exec(
      raw,
    );
  if (m) return t('errors.markupInvalidEntity', { entity: m[1] });

  m = /markup nesting exceeds maximum depth of (\d+)/i.exec(raw);
  if (m) return t('errors.markupTooDeep', { max: m[1] });

  if (
    /markup exceeds (?:maximum size|\d+\s*KiB block limit)|block text exceeds maximum size|must not contain NUL bytes/i.test(
      raw,
    )
  ) {
    return t('errors.markupTooLarge');
  }

  return t('errors.markupInvalid');
}
