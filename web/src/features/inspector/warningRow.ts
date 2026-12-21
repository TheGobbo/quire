import {
  ADDED_KIND_LABEL_KEYS,
  formatNarrowMargin,
  formatStructuredWarning,
  type WarningI18n,
} from '@/client/humanizeError';
import { defaultTranslator } from '@/i18n';
import {
  type GuidedWarningAction,
  imageRoleLabel,
  type InspectorWarning,
  narrowMarginEdges,
} from '@/features/panels/inspectorWarnings';

export interface WarningRowText {
  /** What to change, or what the warning is about. Without either, the sentence stands alone. */
  title?: string;
  /** The measurement or state in a few words. Rarer warnings keep their full sentence. */
  brief?: string;
  /** Text from the affected place, so the row can be recognised on the page. */
  quote?: string;
  /** The full sentence, with the reason and the remedy. */
  text: string;
}

/** Kinds that only the manuscript importers report. */
const IMPORT_KIND = /^(archive|docx(?!_export)|epub|html|import|markdown)_/;

/** The subject of a warning that no single setting names. */
function warningTopic(warn: InspectorWarning, { t }: WarningI18n): string | undefined {
  if (warn.uiKind === 'excluded') return t('canvas.reincludeChapter');
  if (warn.uiKind === 'oversize') return t('structure.editSplits');
  if (warn.code === 'missing_glyphs') return t('inspector.topicCharacters');
  if (warn.code === 'spine_thick') return t('inspector.topicSpine');
  const { detail } = warn;
  switch (detail?.kind) {
    case undefined:
      return undefined;
    case 'font_fallback':
    case 'font_missing_style_face':
    case 'body_font_no_coverage':
      return t('tip.fontFamily');
    case 'chapter_heading_font_fallback':
    case 'chapter_heading_font_missing_glyphs':
      return t('bookOpt.headingFont');
    case 'drop_cap_font_fallback':
      return t('typeset.dropCap');
    case 'monospace_font_fallback':
    case 'monospace_font_missing_glyphs':
    case 'monospace_font_not_fixed_pitch':
    case 'preformatted_without_monospace_font':
      return t('bookOpt.monospaceFont');
    case 'drop_cap_skipped':
      return t('inspector.overrideDropCap');
    case 'chapter_leading_limited':
      return t('inspector.tab.overrides');
    case 'long_word':
      return t('inspector.longWord');
    case 'missing_space':
      return t('inspector.missingSpace');
    case 'static_index_pages':
      return detail.title;
    case 'added_page_text_overflow':
      return t(ADDED_KIND_LABEL_KEYS[detail.page_kind]);
    case 'line_overflow':
    case 'line_overflow_summary':
    case 'text_outside_trim':
      return t('inspector.topicOverflow');
    case 'source_pdf_damaged':
    case 'source_pdf_form_appearance':
    case 'source_pdf_unflattened_annotations':
    case 'source_pdf_unknown_filter':
    case 'source_pdf_recovered_streams':
    case 'source_pdf_undecodable_streams':
      return t('inspector.topicSourcePdf');
    case 'heading_ornament_not_faded':
      return imageRoleLabel('chapter_heading_ornament', t) ?? undefined;
    case 'unreadable_layout_asset':
      return imageRoleLabel(detail.role, t) ?? t('images.openGallery');
    case 'unreadable_image':
    case 'svg_ignores_raster_settings':
    case 'plate_caption_long':
      return t('images.openGallery');
    case 'book_rtl_direction_mismatch':
      return t('palette.cmd.textDirection.beacon');
    case 'split_container_exceeded':
    case 'split_volume_overshoot':
    case 'split_compile_limit_exceeded':
    case 'unassigned_chapters':
      return t('structure.editSplits');
    default:
      return IMPORT_KIND.test(detail?.kind ?? '') ? t('inspector.topicImport') : undefined;
  }
}

/** A short line for the warnings that state a measurement, with the affected text if known. */
function warningBrief(warn: InspectorWarning, i18n: WarningI18n): Pick<WarningRowText, 'brief' | 'quote'> {
  const { t, tp } = i18n;
  const fmt = i18n.formatNumber ?? defaultTranslator.formatNumber;
  const mm = (value: number) => fmt(value, 1, 1);
  const { detail } = warn;
  switch (detail?.kind) {
    case 'printed_gutter_narrow':
    case 'inner_gutter_narrow':
      return {
        brief: t(detail.kind === 'printed_gutter_narrow' ? 'inspector.briefFolded' : 'inspector.briefReading', {
          value: mm(detail.inner_mm), needed: mm(detail.recommended_mm),
        }),
      };
    case 'outer_margins_narrow': {
      const [edge] = narrowMarginEdges(detail);
      // An older report can round a narrow edge up to the minimum, and then no edge shows the problem.
      if (detail[edge] >= detail.min_mm) return {};
      return {
        brief: t('inspector.briefMargin', {
          value: formatNarrowMargin(detail[edge], detail.min_mm, fmt), needed: fmt(detail.min_mm, 3, 1),
        }),
      };
    }
    case 'printed_spine_thick':
    case 'spine_thick':
      return { brief: t('inspector.briefSpine', { value: mm(detail.spine_mm), limit: mm(detail.limit_mm) }) };
    case 'missing_glyphs':
      return { brief: detail.samples || undefined };
    case 'font_fallback':
    case 'chapter_heading_font_fallback':
    case 'drop_cap_font_fallback':
    case 'monospace_font_fallback':
      return { brief: t('inspector.briefFont', { font: detail.requested_font }) };
    case 'preformatted_lines_exceed_measure':
      return {
        brief: tp('inspector.briefWideLines', detail.count, { count: fmt(detail.count, 0) }),
        quote: detail.sample ?? undefined,
      };
    case 'running_head_truncated':
      return {
        brief: tp('inspector.briefRunningHeads', detail.count, { count: fmt(detail.count, 0) }),
        quote: detail.sample,
      };
    case 'chapter_title_exceeds_sink':
      return {
        brief: tp('inspector.briefTallTitles', detail.count, { count: fmt(detail.count, 0) }),
        quote: detail.sample_title,
      };
    case 'line_overflow':
      return {
        brief: t(detail.clipped ? 'inspector.briefOverflowClipped' : 'inspector.briefOverflow', {
          value: mm(detail.overflow_mm),
          margin: t(detail.side === 'left' ? 'warn.marginLeft' : 'warn.marginRight'),
        }),
        quote: detail.snippet,
      };
    case 'text_outside_trim':
      return { brief: t('inspector.briefOutsideTrim'), quote: detail.sample };
    case 'chapter_folio_overlap':
      return { brief: t('inspector.briefFolioOverlap'), quote: detail.sample };
    case 'added_page_text_overflow':
      return { brief: t('inspector.briefAddedPageOverflow'), quote: detail.sample };
    default:
      return {};
  }
}

/**
 * The words of one Inspector warning row. `actions` are the settings this project can change: the
 * first names the row, unless the warning has a subject of its own.
 */
export function warningRowText(
  warn: InspectorWarning,
  actions: readonly GuidedWarningAction[],
  i18n: WarningI18n,
): WarningRowText {
  // Adding a font resolves several roles, so those rows name the role instead.
  const [main] = actions;
  const named = main && main.dialog !== 'assets' && warn.code !== 'spine_thick';
  return {
    title: named ? main.label : warningTopic(warn, i18n),
    ...warningBrief(warn, i18n),
    text: formatStructuredWarning(warn, i18n),
  };
}

/** Whether the remaining settings are part of the same remedy instead of another way to solve it. */
export function needsEveryFix(warn: InspectorWarning): boolean {
  switch (warn.code) {
    case 'outer_margins_narrow':
    case 'mixed_size_marks_suppressed':
    case 'back_page_clipped':
    case 'back_marks_clipped':
      return true;
    default:
      switch (warn.detail?.kind) {
        case 'book_rtl_direction_mismatch':
        case 'epub_rtl_direction_conflict':
        case 'combine_direction_mismatch':
        case 'text_page_direction_mismatch':
          return true;
        default:
          return false;
      }
  }
}
