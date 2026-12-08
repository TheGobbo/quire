import {
  QuireError,
  type ImageRole,
  type ImportSplitRule,
  type ImpositionFormat,
  type MemoryProfile,
  type SourceFormat,
  type StructuredWarning,
  type WarningDetail,
} from '@/client/types';
import { defaultTranslator, type I18nContextValue, type Translate } from '@/i18n';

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
  /trim[_ ]width|trim[_ ]height|margin_|horizontal margins|vertical margins|font_size|leading_pt|indent_em|chapter_break|chapter_top|chapter_heading_font|chapter_heading_ornament|scene_break|paper_caliper|sheet_width|sheet_height|sheet_margin|creep|page_range|custom_signatures|sheets_per_signature|sewing_marks|toc\.depth|page dimensions|page_count|must be between|must be finite/i;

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
    .replace(/\bchapter_heading_font\b/g, t('bookOpt.headingFont'))
    .replace(/\bchapter_heading_ornament_height_mm\b/g, t('bookOpt.headingOrnamentHeight'))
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

function classifyUnsupportedImportFormat(raw: string, t: Translate): string | null {
  if (/named \.quire|is a \.quire project archive|cannot be imported as a source book/i.test(raw)) {
    return t('errors.quireAsSource');
  }
  if (/macro-enabled \.docm/i.test(raw)) {
    return t('errors.importDocmUnsupported');
  }
  if (/legacy binary \.doc/i.test(raw)) {
    return t('errors.importDocLegacyUnsupported');
  }
  if (/OpenDocument \(\.odt\)/i.test(raw)) {
    return t('errors.importOdtUnsupported');
  }
  if (/Word \(\.docx\) import is not enabled/i.test(raw)) {
    return t('errors.importDocxNotEnabled');
  }
  if (/named \.docx but is an EPUB/i.test(raw)) {
    return t('errors.importDocxIsEpub');
  }
  if (/named \.docx but is not a valid Word/i.test(raw)) {
    return t('errors.importInvalidDocx');
  }
  if (/not valid UTF-8 or UTF-16 text|must be valid UTF-8 or UTF-16/i.test(raw)) {
    return t('errors.importInvalidTextEncoding');
  }
  if (
    /HTML5 tag soup|misnested or unclosed HTML5|no valid XHTML\/HTML markup|HTML nesting exceeds maximum depth/i.test(
      raw,
    )
  ) {
    return t('errors.importHtmlTagSoup');
  }
  if (/cannot combine more than (\d+) manuscript files/i.test(raw)) {
    const m = /cannot combine more than (\d+) manuscript files/i.exec(raw);
    return t('errors.combineTooManyFiles', { max: m ? m[1] : '200' });
  }
  if (/combined input exceeds maximum (\d+)\s*MiB/i.test(raw)) {
    const m = /combined input exceeds maximum (\d+)\s*MiB/i.exec(raw);
    const maxMib = m ? Number(m[1]) : 256;
    return t('errors.combineTooLarge', { size: formatByteLimit(maxMib * 1024 * 1024, t) });
  }
  if (/PDF and \.quire files cannot be combined/i.test(raw)) {
    return t('errors.combineUnsupportedPdfOrQuire');
  }
  if (/PDF and \.quire files cannot be appended/i.test(raw)) {
    return t('errors.appendUnsupportedPdfOrQuire');
  }
  if (/unsupported source format/i.test(raw)) {
    return t('errors.unsupportedFormat');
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
  if (/no readable (?:XHTML )?(?:chapters|text|content)|empty spine/i.test(raw)) {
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
    case 'payload_too_large': {
      const m = /request body exceeds (\d+) byte limit/i.exec(raw);
      if (m) return generic(t('errors.requestTooLarge', { size: formatByteLimit(Number(m[1]), t) }));
      return generic(t('errors.payloadTooLarge'));
    }
    case 'forbidden':
      return generic(t('errors.requestBlocked'));
    case 'session_expired':
      return generic(t('errors.sessionExpired'));
    case 'server_busy':
      if (/concurrent|memory limit|storage budget|too many concurrent/i.test(raw)) {
        return generic(t('errors.tooManyConnections'));
      }
      return generic(t('errors.serverBusy'));
    case 'request_timeout':
      return generic(t('errors.requestTimeout'));
    case 'wasm_panic':
      return generic(t('errors.engineCrashed'));
    case 'wasm_oom':
      return generic(t('errors.outOfMemory'));
    case 'network_error':
      return generic(t('errors.serverUnreachable'));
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
    case 'plain_newline_unsupported':
      return generic(t('errors.plainNewlineUnsupported'));
    case 'project_archive_full': {
      const capMatch = /(\d+)\s*MiB/i.exec(raw);
      const capMib = capMatch ? Number(capMatch[1]) : 256;
      return generic(
        t('errors.projectArchiveFull', { size: formatByteLimit(capMib * 1024 * 1024, t) }),
      );
    }
    case 'stale_preview':
      return generic(t('errors.stalePreview'));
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
      const formatErr = classifyUnsupportedImportFormat(raw, t);
      if (formatErr) return generic(formatErr);
      if (/empty upload body|0 bytes/i.test(raw) && !/decompressed size limit/i.test(raw)) {
        return generic(t('errors.emptyFile'));
      }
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
      return generic(t('errors.imposeFailed', { cause: t('errors.inspectDetails') }));
    }
    case 'invalid_input': {
      if (/signature_index\s+must\s+be\s*>=\s*1/i.test(raw)) {
        return generic(t('errors.signatureIndexMin'));
      }
      const formatErr = classifyUnsupportedImportFormat(raw, t);
      if (formatErr) return generic(formatErr);
      return null;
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
  if (/request timed out/i.test(raw)) {
    return generic(t('errors.requestTimeout'));
  }
  if (/no project loaded/i.test(raw)) return generic(t('errors.noProject'));
  let m = /physical volume (\d+) not found/i.exec(raw);
  if (m) return generic(t('errors.volumeNotFound', { id: m[1] }));
  if (/literary node \d+ not found/i.test(raw)) return generic(t('errors.nodeNotFound'));
  m = /volume (\d+) has no chapters to preview/i.exec(raw);
  if (m) return generic(t('errors.emptyVolume', { id: m[1] }));
  if (/nothing to undo/i.test(raw)) return generic(t('errors.nothingToUndo'));
  if (/nothing to redo/i.test(raw)) return generic(t('errors.nothingToRedo'));
  if (/only available for (?:EPUB|manuscript) projects/i.test(raw)) {
    return generic(t('errors.epubOnly'));
  }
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
  if (/empty upload body|0 bytes/i.test(raw) && !/decompressed size limit/i.test(raw)) {
    return generic(t('errors.emptyFile'));
  }
  const formatErr = classifyUnsupportedImportFormat(raw, t);
  if (formatErr) return generic(formatErr);
  if (/source PDF contains no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
  if (/book contains no illustrations to export/i.test(raw)) {
    return generic(t('errors.noIllustrations'));
  }
  if (/asset ['"][^'"]+['"] not found/i.test(raw)) {
    return generic(t('errors.assetNotFound'));
  }
  if (/image file exceeds maximum size/i.test(raw)) {
    const capMatch = /(\d+)\s*(?:MiB|MB|bytes)/i.exec(raw);
    const size =
      capMatch && /bytes/i.test(capMatch[0])
        ? formatByteLimit(Number(capMatch[1]), t)
        : formatByteLimit((capMatch ? Number(capMatch[1]) : 64) * 1024 * 1024, t);
    return generic(t('errors.imageTooLarge', { size }));
  }
  m =
    /(?:caption_override(?:\s+on image '.+?')?|(?:\bimage\s+)?caption(?:\s+on image '.+?')?)(?:['"]:)?\s+exceeds maximum length of (\d+) characters \(got (\d+)\)/i.exec(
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
  const maskedCaption = /masked by an active caption_override on image '(.+?)';/i.exec(raw);
  if (maskedCaption) {
    return t('warn.editMaskedCaption', { id: maskedCaption[1] });
  }
  const hiddenCaption = /belongs to hidden image '(.+?)';/i.exec(raw);
  if (hiddenCaption) {
    return t('warn.editHiddenImageCaption', { id: hiddenCaption[1] });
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
      ? t('warn.pagesScaledTo', { page: pageDim, cell: cellLabel, pct: pct.replace(/%$/, '') })
      : t('warn.pagesWillScale', { page: pageDim, cell: cellLabel });
  }
  const cleaned = stripToolHints(raw, t)
    .replace(/\bcollation_marks\b/g, t('impose.collationMarks'))
    .trim();
  return sentence(cleaned);
}

/** I18n capabilities needed to format structured core warnings with locale numbers and plurals. */
export type WarningI18n = Pick<I18nContextValue, 't' | 'tp'> &
  Partial<Pick<I18nContextValue, 'formatNumber'>>;

function formatImpositionFormatName(format: ImpositionFormat, t: Translate): string {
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
  }
  const _exhaustive: never = rule;
  return String(_exhaustive);
}

function formatWarningDetail(detail: WarningDetail, i18n: WarningI18n): string {
  const { t, tp } = i18n;
  const fmt = i18n.formatNumber ?? defaultTranslator.formatNumber;
  const f1 = (n: number) => (Number.isFinite(n) ? fmt(n, 1, 1) : String(n));
  const fi = (n: number) => (Number.isFinite(n) ? fmt(n, 0) : String(n));

  switch (detail.kind) {
    case 'trim_marks_suppressed':
      return t('warn.trimMarksOmitted');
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
        ? t('warn.pagesScaledTo', { page, cell, pct: f1(detail.scale_percent) })
        : t('warn.pagesWillScale', { page, cell });
    }
    case 'inner_gutter_narrow':
      return t('warn.innerGutterNarrow', {
        inner: f1(detail.inner_mm),
        spine: f1(detail.spine_mm),
        recommended: f1(detail.recommended_mm),
      });
    case 'outer_margins_narrow':
      return t('warn.outerMarginsNarrow', {
        outer: f1(detail.outer_mm),
        top: f1(detail.top_mm),
        bottom: f1(detail.bottom_mm),
        min: f1(detail.min_mm),
      });
    case 'missing_glyphs':
      return detail.samples
        ? tp('warn.missingGlyphs', detail.distinct_count, {
            count: fi(detail.distinct_count),
            samples: detail.samples,
          })
        : tp('warn.missingGlyphsGeneric', detail.distinct_count, {
            count: fi(detail.distinct_count),
          });
    case 'font_fallback':
      return t('warn.fontFallback', {
        font: detail.requested_font,
        loaded: detail.loaded_fonts,
      });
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
    case 'drop_cap_cursive_skipped':
      return t('warn.dropCapCursiveSkipped');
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
      }
      break;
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
    case 'leading_blanks_verso_start':
      return tp('warn.leadingBlanksVersoStart', detail.leading_blank_pages, {
        count: fi(detail.leading_blank_pages),
      });
    case 'sheet_orientation_mismatch':
      return t('warn.sheetOrientationMismatch', {
        format: formatImpositionFormatName(detail.format, t),
        sheet: `${f1(detail.sheet_w_mm)}×${f1(detail.sheet_h_mm)} mm`,
        page: `${f1(detail.page_w_mm)}×${f1(detail.page_h_mm)} mm`,
      });
    case 'spine_thick':
      return detail.is_pdf
        ? t('warn.spineThickPdf', {
            spine: f1(detail.spine_mm),
            limit: f1(detail.limit_mm),
          })
        : t('warn.spineThickEpub', {
            spine: f1(detail.spine_mm),
            limit: f1(detail.limit_mm),
          });
    case 'collation_marks_dense':
      return t('warn.collationMarksDense', {
        count: fi(detail.signatures),
        threshold: fi(detail.threshold),
      });
    case 'vertical_writing_fallback':
      return detail.right_bound
        ? t('warn.verticalWritingFallbackRtl')
        : t('warn.verticalWritingFallback');
    case 'static_index_pages':
      return t('warn.staticIndexPages', { title: detail.title });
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
    case 'source_pdf_unflattened_annotations':
      return tp('warn.sourcePdfUnflattenedAnnotations', detail.count, {
        page: String(detail.page),
        count: fi(detail.count),
      });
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
    case 'epub_language_mismatch':
      return t('warn.epubLanguageMismatch', {
        opf: detail.opf_lang,
        xhtml: detail.xhtml_lang,
      });
    case 'epub_rtl_direction_conflict':
      return t('warn.epubRtlDirectionConflict');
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
    case 'export_hidden_images_omitted':
      return tp('warn.exportHiddenImagesOmitted', detail.count, { count: fi(detail.count) });
    case 'export_image_omitted':
      return t('warn.exportImageOmitted', { asset: detail.asset_id });
    case 'export_webp_transcoded_to_png':
      return tp('warn.exportWebpTranscodedToPng', detail.count, { count: fi(detail.count) });
    case 'export_markdown_containers_flattened':
      return tp('warn.exportMarkdownContainersFlattened', detail.count, {
        count: fi(detail.count),
      });
    case 'export_markdown_images_omitted':
      return tp('warn.exportMarkdownImagesOmitted', detail.count, { count: fi(detail.count) });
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
    case 'import_no_headings_single_chapter': {
      const format = formatSourceFormatLabel(detail.format, t);
      if (detail.format === 'html') {
        return t('warn.importNoHeadingsSingleChapterHtml', { format });
      }
      if (detail.format === 'docx') {
        return t('warn.importNoHeadingsSingleChapterDocx', { format });
      }
      return t('warn.importNoHeadingsSingleChapter', { format });
    }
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
    case 'book_rtl_direction_mismatch':
      return t('warn.bookRtlDirectionMismatch', { lang: detail.lang, id: String(detail.volume_id) });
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
    case 'split_volume_overshoot':
      return t('warn.splitVolumeOvershoot', {
        id: fi(detail.volume_id),
        pages: fi(detail.estimated_pages),
        target: fi(detail.target_pages),
      });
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
 * locale number formatting, and plural rules; falls back to `humanizeWarningText` when a warning
 * has no structured detail (e.g. an older host or an unclassified message).
 */
export function formatStructuredWarning(
  warn: Pick<StructuredWarning, 'code' | 'message' | 'detail' | 'source_file'>,
  i18n: WarningI18n = defaultTranslator,
): string {
  const body = warn.detail
    ? formatWarningDetail(warn.detail, i18n)
    : humanizeWarningText(warn.message, i18n.t);
  if (warn.source_file) {
    return i18n.t('warn.withSourceFile', { file: warn.source_file, message: body });
  }
  return body;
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
