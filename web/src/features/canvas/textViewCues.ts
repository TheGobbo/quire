import type {
  ChapterView,
  Inline,
  PlainInlineSpan,
  RuntimeMode,
  StructuredWarning,
} from '@/client/types';

export interface RichInlineCounts {
  footnote: number;
  ruby: number;
  lineBreak: number;
}

/** Walks an `Inline[]` AST recursively and counts structures hidden or collapsed in Plain mode. */
export function findRichInlineKinds(inlines?: readonly Inline[] | null): RichInlineCounts {
  const counts: RichInlineCounts = { footnote: 0, ruby: 0, lineBreak: 0 };
  if (!inlines || inlines.length === 0) return counts;
  const walk = (nodes: readonly Inline[]) => {
    for (const node of nodes) {
      if (node.type === 'footnote') {
        counts.footnote += 1;
        walk(node.data);
      } else if (node.type === 'ruby') {
        counts.ruby += 1;
      } else if (node.type === 'line_break') {
        counts.lineBreak += 1;
      } else if (node.type === 'strong' || node.type === 'emphasis') {
        walk(node.data);
      }
    }
  };
  walk(inlines);
  return counts;
}

/**
 * Compares `baseline` and `draft` via common prefix/suffix (UTF-16 code units) and returns
 * any `ED-7` `PlainInlineSpan` overlapped by the changed range.
 */
export function findTouchedPlainSpans(
  baseline: string,
  draft: string,
  plainSpans?: readonly PlainInlineSpan[] | null,
): PlainInlineSpan[] {
  if (!plainSpans || plainSpans.length === 0 || baseline === draft) return [];
  const baseLen = baseline.length;
  const draftLen = draft.length;
  let prefix = 0;
  const minLen = Math.min(baseLen, draftLen);
  while (prefix < minLen && baseline.charCodeAt(prefix) === draft.charCodeAt(prefix)) {
    prefix += 1;
  }
  let suffix = 0;
  while (
    suffix < minLen - prefix &&
    baseline.charCodeAt(baseLen - 1 - suffix) === draft.charCodeAt(draftLen - 1 - suffix)
  ) {
    suffix += 1;
  }
  const editStart = prefix;
  const editEnd = baseLen - suffix;
  return plainSpans.filter((span) => {
    // Point spans (e.g. zero-length footnote anchor) are touched when strictly inside the replaced range,
    // or at the exact insertion point if text was inserted/deleted at that anchor.
    if (span.start === span.end) {
      return editStart <= span.start && span.start <= editEnd && (editStart < editEnd || span.start === editStart);
    }
    // Non-empty spans (e.g. ruby base text or line-break space) are touched on any overlap.
    return editStart < span.end && editEnd > span.start;
  });
}

/** Matches Han ideographs (BMP + Ext-A + Compatibility + Ext-B..F), Kana, and Hangul syllables. */
const CJK_SCRIPT_RE =
  /[\u3040-\u30FF\u3400-\u4DBF\u4E00-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF\u{20000}-\u{2FA1F}]/u;

// mirrors crates/quire-core/src/typeset/fonts.rs (MissingGlyphTracker::check_char)
export const MISSING_GLYPH_SAMPLE_CAP = 6;

/** True when a chapter's title or any loaded block contains CJK characters (Han, Kana, or Hangul). */
export function chapterHasCjk(
  chapter: Pick<ChapterView, 'title' | 'blocks'> | null | undefined,
): boolean {
  if (!chapter) return false;
  if (CJK_SCRIPT_RE.test(chapter.title)) return true;
  for (const block of chapter.blocks) {
    if (CJK_SCRIPT_RE.test(block.text)) return true;
    if (block.markup && CJK_SCRIPT_RE.test(block.markup)) return true;
  }
  return false;
}

/**
 * True when any typed `missing_glyphs` warning reports a CJK character in `detail.samples` (or
 * exceeds the 6-sample cap so CJK characters in a mixed-script book may have been truncated from
 * the sample list). Falls back to `message` only when `detail` is omitted.
 */
export function hasCjkMissingGlyphWarning(
  warnings: readonly StructuredWarning[] | null | undefined,
): boolean {
  if (!warnings || warnings.length === 0) return false;
  return warnings.some((w) => {
    if (w.code !== 'missing_glyphs') return false;
    if (w.detail?.kind === 'missing_glyphs') {
      return (
        CJK_SCRIPT_RE.test(w.detail.samples) ||
        w.detail.distinct_count > MISSING_GLYPH_SAMPLE_CAP
      );
    }
    return CJK_SCRIPT_RE.test(w.message);
  });
}

/**
 * True in Browser WASM Text view when the active chapter contains CJK text AND the engine's
 * loaded font set has reported missing CJK glyphs:
 * 1. Prefer this chapter's own `chapterPreview` when present (authoritative for this chapter).
 * 2. Else prefer whole-book `compiledWarnings` (covers every chapter in the volume).
 * 3. Else check the latest `volumePreviewWarnings` from another chapter of the same volume (font
 *    coverage is volume-wide, so switching CJK chapter A -> B in Text view keeps the signal).
 */
export function shouldShowBrowserCjkHint(opts: {
  runtimeMode: RuntimeMode | null | undefined;
  canTypeset: boolean;
  chapterHasCjk: boolean;
  chapterPreviewWarnings: readonly StructuredWarning[] | null | undefined;
  compiledWarnings: readonly StructuredWarning[] | null | undefined;
  volumePreviewWarnings?: readonly StructuredWarning[] | null | undefined;
}): boolean {
  if (opts.runtimeMode !== 'browser_wasm' || !opts.canTypeset) return false;
  if (!opts.chapterHasCjk) return false;
  if (opts.chapterPreviewWarnings != null) {
    return hasCjkMissingGlyphWarning(opts.chapterPreviewWarnings);
  }
  if (opts.compiledWarnings != null) {
    return hasCjkMissingGlyphWarning(opts.compiledWarnings);
  }
  return hasCjkMissingGlyphWarning(opts.volumePreviewWarnings);
}
