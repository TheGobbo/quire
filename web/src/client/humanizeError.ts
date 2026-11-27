import type { MemoryProfile } from '@/client/types';
import type { MessageKey, TemplateParams } from '@/i18n';

type Translate = (key: MessageKey, params?: TemplateParams) => string;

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
  oversize?: OversizeDetails;
}

/** Mirrors `MAX_COMPILE_WORDS` / `MAX_COMPILE_EST_PAGES` in `crates/quire-core/src/session.rs` & `MemoryProfile`. */
export const SINGLE_VOLUME_LIMITS = { maxWords: 450_000, maxPages: 1_500 } as const;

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

/** Text after the first `": "`, i.e. the root cause in a `format_error_chain` message. */
function causeOf(raw: string, head: string): string {
  const idx = raw.indexOf(head);
  const rest = idx >= 0 ? raw.slice(idx + head.length) : '';
  return rest.replace(/^:\s*/, '').trim();
}

/** Drops engine hints such as `; run set_physical_splits (...) first` and humanizes snake_case field names. */
function stripToolHints(raw: string): string {
  return raw
    .replace(/;\s*(?:run|call)\s+[a-z]+_[a-z_]+[^;]*$/i, '')
    .replace(/\bleading_pt\b/g, 'Leading')
    .replace(/\bfont_size_pt\b/g, 'Font size')
    .replace(/\bindent_em\b/g, 'Paragraph indent')
    .replace(/\bmargin_inner_mm\b/g, 'Inner margin')
    .replace(/\bmargin_outer_mm\b/g, 'Outer margin')
    .replace(/\bmargin_top_mm\b/g, 'Top margin')
    .replace(/\bmargin_bottom_mm\b/g, 'Bottom margin')
    .replace(/\btrim_width_mm\b/g, 'Trim width')
    .replace(/\btrim_height_mm\b/g, 'Trim height')
    .replace(/\bsheet_width_mm\b/g, 'Sheet width')
    .replace(/\bsheet_height_mm\b/g, 'Sheet height')
    .replace(/\bback_offset_x_mm\b/g, 'Back X offset')
    .replace(/\bback_offset_y_mm\b/g, 'Back Y offset')
    .replace(/\bpage_range\b/g, 'Page range')
    .replace(/\bcustom_signatures\b/g, 'Custom signatures')
    .replace(/\bsheet_margin_mm\b/g, 'Sheet margin')
    .replace(/\bsewing_marks\.stations\b/g, 'Sewing stations')
    .replace(/\bsewing_marks\.margin_mm\b/g, 'Sewing kettle inset')
    .replace(/\bsewing_marks\.tape_width_mm\b/g, 'Sewing tape width')
    .replace(/\bsignature_index\b/g, 'Signature number')
    .trim();
}

function sentence(text: string): string {
  const trimmed = text.trim();
  if (!trimmed) return trimmed;
  const capped = trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
  return /[.!?…]$/.test(capped) ? capped : `${capped}.`;
}

/**
 * Turns a raw engine or transport error into bindery-language guidance for the Studio UI.
 * The raw text stays available in `raw` for the Craft Inspector → Traces tab.
 */
export function humanizeError(raw: string, t: Translate): HumanError {
  const oversize = parseOversizeError(raw);
  if (oversize) {
    return {
      kind: 'oversize',
      raw,
      oversize,
      message: t('errors.oversize', {
        id: oversize.volumeId,
        pages: oversize.estimatedPages.toLocaleString(),
        maxPages: oversize.maxPages.toLocaleString(),
      }),
    };
  }

  const generic = (message: string): HumanError => ({ kind: 'generic', raw, message });

  if (/no project loaded/i.test(raw)) return generic(t('errors.noProject'));
  let m = /physical volume (\d+) not found/i.exec(raw);
  if (m) return generic(t('errors.volumeNotFound', { id: m[1] }));
  if (/literary node \d+ not found/i.test(raw)) return generic(t('errors.nodeNotFound'));
  m = /volume (\d+) has no chapters to preview/i.exec(raw);
  if (m) return generic(t('errors.emptyVolume', { id: m[1] }));
  if (/nothing to undo/i.test(raw)) return generic(t('errors.nothingToUndo'));
  if (/nothing to redo/i.test(raw)) return generic(t('errors.nothingToRedo'));
  if (/only available for EPUB projects/i.test(raw)) return generic(t('errors.epubOnly'));
  if (/encrypted or password-protected/i.test(raw)) return generic(t('errors.pdfEncrypted'));
  if (/not a valid PDF document|failed to parse source PDF/i.test(raw)) {
    return generic(t('errors.pdfInvalid'));
  }
  if (/empty upload body|0 bytes/i.test(raw)) return generic(t('errors.emptyFile'));
  if (/unsupported source format/i.test(raw)) return generic(t('errors.unsupportedFormat'));
  if (/source PDF contains no pages/i.test(raw)) return generic(t('errors.pdfEmpty'));
  if (/PDF import failed/i.test(raw)) {
    const cause = causeOf(raw, 'PDF import failed');
    return generic(t('errors.pdfImportFailed', { cause: cause ? sentence(cause) : '' }).trim());
  }
  if (/source import failed/i.test(raw)) {
    const cause = causeOf(raw, 'source import failed');
    return generic(t('errors.importFailed', { cause: cause ? sentence(cause) : '' }).trim());
  }
  if (/not a valid ZIP\/EPUB archive/i.test(raw)) {
    return generic(t('errors.importFailed', { cause: sentence(stripToolHints(raw)) }).trim());
  }
  if (/session expired|unknown or expired Mcp-Session-Id/i.test(raw)) {
    return generic(t('errors.sessionExpired'));
  }
  if (/project archive failed/i.test(raw)) return generic(t('errors.archiveFailed'));
  if (/typesetting failed/i.test(raw)) {
    const cause = causeOf(raw, 'typesetting failed');
    return generic(t('errors.typesetFailed', { cause: cause ? sentence(cause) : '' }).trim());
  }
  if (/imposition failed/i.test(raw)) {
    const cause = causeOf(raw, 'imposition failed');
    return generic(t('errors.imposeFailed', { cause: cause ? sentence(cause) : '' }).trim());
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
  return generic(sentence(stripToolHints(raw)) || t('errors.unknown'));
}

/**
 * Turns raw engine warnings (e.g. `page_range selects ...`, `custom_signatures sums to ...`,
 * `trim_marks is enabled ...`) into consistent plain-language bindery notes.
 */
export function humanizeWarningText(raw: string): string {
  if (/trim_marks is enabled/i.test(raw)) {
    return 'Corner trim marks omitted — pages fill the sheet cell with no trim margin.';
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
      ? `Pages (${pageDim}) exceed ${cellLabel} and were scaled down to ${pct}.`
      : `Pages (${pageDim}) exceed ${cellLabel} and will be scaled down to fit.`;
  }
  const cleaned = stripToolHints(raw)
    .replace(/\bwidth_percent\b/g, 'Width %')
    .replace(/\bcollation_marks\b/g, 'Collation marks')
    .replace(/\bcreep_mm\b/g, 'Creep')
    .trim();
  return sentence(cleaned);
}
