import {
  ADDED_KIND_LABEL_KEYS,
  formatImportSplitRule,
  formatSourceFormatLabel,
  formatStructuredWarning,
  isInformationalWarning,
  STRUCTURE_POLICY_KEYS,
  toStructuredList,
  type WarningI18n,
} from '@/client/humanizeError';
import type {
  BookDiagnostics,
  ChapterPreview,
  DpiSeverity,
  ImageDiagnostic,
  ImageHeldBy,
  ImageRole,
  ImposedOutput,
  ImpositionShiftField,
  NudgeReport,
  PrintExport,
  PreambleDecision,
  SourceFormat,
  StructureDecision,
  StructurePolicy,
  StructureReport,
  StructuredWarning,
  VolumeSettingsView,
  WarningCode,
  WarningDetail,
} from '@/client/types';
import { signatureRowTestId } from '@/features/signatures/signaturesModel';
import type { I18nContextValue, MessageKey } from '@/i18n';
import { chapterLocation, nodeDisplayTitle } from '@/state/structureTree';
import type { ExportPreflightDelivery, InspectorPrintReport, PageDesignTarget } from '@/state/store/types';
import type { RibbonTabId } from '@/state/studioStore';

export type GuidedWarningAction = {
  label: string;
  tab: RibbonTabId;
  selector: string;
  beaconLabel: string;
} & (
  | { dialog?: 'imposeOptions' | 'bookOptions' | 'pagePaper' | 'assets' | 'signatures' | 'replaceSource' }
  /** Book Pages opens on `bookPage`. */
  | { dialog: 'bookPages'; bookPage: PageDesignTarget }
);

export interface ParsedWarning {
  text: string;
  actions: GuidedWarningAction[];
  switchToVolume?: number;
}

export interface InspectorWarning {
  code: WarningCode;
  message: string;
  detail?: WarningDetail | null;
  source_file?: string | null;
  source_block?: StructuredWarning['source_block'];
  page?: number | null;
  /** The core's `StructuredWarning.informational`; absent on warnings the Studio makes. */
  informational?: boolean;
  uiKind?: 'oversize' | 'excluded' | 'preview';
  printTarget?: InspectorPrintReport['target'];
}

/** Chapter overrides can address both typesetting limits and rejected opening artwork. */
export function overrideWarningNode({ detail }: InspectorWarning): number | null {
  return detail?.kind === 'chapter_leading_limited' || detail?.kind === 'drop_cap_skipped'
    ? detail.node_id
    : null;
}

export function warningChapter(w: InspectorWarning): number | null {
  if (w.source_block) return w.source_block.node_id;
  return w.detail?.kind === 'static_index_pages' ? w.detail.node_id : overrideWarningNode(w);
}

const MARGIN_EDGES = ['outer_mm', 'top_mm', 'bottom_mm'] as const;

/** The edges below the minimum. Older reports may round a narrow edge up to it, so then all three. */
export function narrowMarginEdges(
  detail: Extract<WarningDetail, { kind: 'outer_margins_narrow' }>,
): readonly (typeof MARGIN_EDGES)[number][] {
  const narrow = MARGIN_EDGES.filter((edge) => detail[edge] < detail.min_mm);
  return narrow.length ? narrow : MARGIN_EDGES;
}

const SHIFT_FIELDS = {
  print_offset_x_mm: ['impose.printOffsetX', 'input-print-offset-x'],
  print_offset_y_mm: ['impose.printOffsetY', 'input-print-offset-y'],
  back_offset_x_mm: ['impose.offsetX', 'input-offset-x'],
  back_offset_y_mm: ['impose.offsetY', 'input-offset-y'],
} as const satisfies Record<ImpositionShiftField, readonly [MessageKey, string]>;

/**
 * The offset fields the core names for a clip. A report from before it named them described a
 * back moved by its own offset, on the clipped axes when it says which.
 */
function shiftFixes(
  fields: readonly ImpositionShiftField[] | undefined,
  axes: { x: boolean; y: boolean } = { x: true, y: true },
): (typeof SHIFT_FIELDS)[ImpositionShiftField][] {
  const named = fields?.length
    ? fields
    : ([axes.x && 'back_offset_x_mm', axes.y && 'back_offset_y_mm'] as const).filter((f) => f !== false);
  return named.map((field) => SHIFT_FIELDS[field]);
}

export function warningActionsFor(
  warn: InspectorWarning,
  i18n: WarningI18n,
  opts: {
    creepAuto?: boolean;
    customSignatures?: boolean;
    activeVolumeId?: number;
  } = {},
): ParsedWarning {
  const { t } = i18n;
  function imposeOption(label: string, testId: string, beaconLabel = label): GuidedWarningAction {
    return { label, tab: 'print', selector: `[data-testid="${testId}"]`, beaconLabel, dialog: 'imposeOptions' };
  }
  function signaturesOption(label: string, testId: string, beaconLabel = label): GuidedWarningAction {
    return { label, tab: 'print', selector: `[data-testid="${testId}"]`, beaconLabel, dialog: 'signatures' };
  }
  function designControl(label: string, testId: string): GuidedWarningAction {
    return { label, tab: 'design', selector: `[data-testid="${testId}"]`, beaconLabel: label };
  }
  function bookOption(label: string, testId: string): GuidedWarningAction {
    return { ...designControl(label, testId), dialog: 'bookOptions' };
  }
  function pagePaper(label: string, testId: string, beaconLabel = label): GuidedWarningAction {
    return { ...designControl(label, testId), beaconLabel, dialog: 'pagePaper' };
  }
  /** A Page & Paper field that a PDF has too, so the action opens it from Print. */
  function paperFit(label: string, testId: string, beaconLabel = label): GuidedWarningAction {
    return { ...pagePaper(label, testId, beaconLabel), tab: 'print' };
  }
  function guided(...actions: GuidedWarningAction[]): ParsedWarning {
    return { text: formatStructuredWarning(warn, i18n), actions };
  }
  const pageDirection = () => pagePaper(t('typeset.direction'), 'select-page-direction');
  const textDirection = () => pagePaper(t('palette.cmd.textDirection.beacon'), 'select-text-direction');
  const bookLanguage = () => bookOption(t('bookOpt.language'), 'select-book-language');
  const codeFont = () => bookOption(t('bookOpt.monospaceFont'), 'select-code-font');

  switch (warn.code) {
    case 'outer_margins_narrow': {
      const fields = {
        outer_mm: ['palette.cmd.marginOuter.beacon', 'input-margin-outer-dialog'],
        top_mm: ['palette.cmd.marginTop.beacon', 'input-margin-top-dialog'],
        bottom_mm: ['palette.cmd.marginBottom.beacon', 'input-margin-bottom-dialog'],
      } as const;
      const edges = warn.detail?.kind === 'outer_margins_narrow' ? narrowMarginEdges(warn.detail) : MARGIN_EDGES;
      return guided(...edges.map((edge) => pagePaper(t(fields[edge][0]), fields[edge][1])));
    }
    case 'narrow_text_column':
      return guided(
        designControl(t('errors.field.fontSize'), 'input-font-size'),
        pagePaper(t('pagePaper.margins'), 'input-margin-inner-dialog'),
      );
    case 'margins_held_for_text': {
      const held = warn.detail?.kind === 'margins_held_for_text' ? warn.detail : null;
      return guided(pagePaper(
        t('pagePaper.margins'),
        held && !held.horizontal ? 'input-margin-top-dialog' : 'input-margin-inner-dialog',
      ));
    }
    case 'calibration_sheet_turned':
      return guided(imposeOption(t('inspector.actCheckSheet'), 'impose-options-calibration'));
    case 'printer_not_checked':
      return guided(imposeOption(t('impose.checkPrinter'), 'input-print-offset-x', t('impose.printOffsetX')));
    case 'mixed_page_sizes':
      return guided(paperFit(t('impose.scalingMode'), 'select-scaling-mode'));
    case 'vertical_writing_fallback':
      return guided(pageDirection());
    case 'line_overflow':
      if (warn.detail?.kind === 'added_page_text_overflow') {
        const label = t(ADDED_KIND_LABEL_KEYS[warn.detail.page_kind]);
        return guided({
          label, tab: 'design', selector: '[data-testid="page-design-added-text"]', beaconLabel: label,
          dialog: 'bookPages', bookPage: { kind: 'added_page', id: warn.detail.added_page_id },
        });
      }
      return guided();
    case 'chapter_folio_overlap':
      return guided(
        bookOption(t('errors.field.chapterTitleSize'), 'input-chapter-title-size'),
        bookOption(t('palette.cmd.chapterSpacing.beacon'), 'input-chapter-top-space'),
      );
    case 'mixed_size_marks_suppressed': {
      const marks = warn.detail?.kind === 'mixed_size_marks_suppressed' ? warn.detail : null;
      const actions: GuidedWarningAction[] = [];
      if (!marks || marks.trim) actions.push(imposeOption(t('inspector.actTrimMarks'), 'switch-trim-marks-dialog'));
      if (!marks || marks.spine) actions.push(imposeOption(t('impose.spineBoundsLabel'), 'switch-spine-bounds'));
      return { text: formatStructuredWarning(warn, i18n), actions };
    }
    case 'trim_marks_suppressed':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          paperFit(t('impose.sheetMargin'), 'input-sheet-margin'),
          imposeOption(t('inspector.actTrimMarks'), 'switch-trim-marks-dialog', t('inspector.beaconTrimMarks')),
        ],
      };
    case 'back_page_clipped': {
      const clip = warn.detail?.kind === 'back_page_clipped' ? warn.detail : null;
      const axes = clip ? { x: clip.horizontal, y: clip.vertical } : undefined;
      return guided(...shiftFixes(clip?.fields, axes).map(([key, testId]) => imposeOption(t(key), testId)));
    }
    case 'back_marks_clipped': {
      const clip = warn.detail?.kind === 'back_marks_clipped' ? warn.detail : null;
      return guided(...shiftFixes(clip?.fields).map(([key, testId]) => imposeOption(t(key), testId)));
    }
    case 'spine_bounds_suppressed':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [paperFit(t('impose.sheetMargin'), 'input-sheet-margin')],
      };
    case 'collation_marks_obscured':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          imposeOption(t('impose.sewingMarks'), 'select-sewing-mode'),
          imposeOption(t('impose.collationMarks'), 'switch-collation-marks-dialog'),
        ],
      };
    case 'collation_marks_dense':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [imposeOption(t('impose.collationMarks'), 'switch-collation-marks-dialog')],
      };
    case 'pages_scaled_down':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          pagePaper(t('pagePaper.pageSize'), 'select-trim-preset-dialog', t('pagePaper.adjustPageSize')),
          {
            label: t('inspector.actSheetSize'),
            tab: 'print',
            selector: '[data-testid="select-sheet-preset"]',
            beaconLabel: t('inspector.beaconLargerSheet'),
          },
          paperFit(t('impose.scalingMode'), 'select-scaling-mode', t('inspector.beaconScalingMode')),
        ],
      };
    case 'inner_gutter_narrow': {
      const printed = warn.detail?.kind === 'printed_gutter_narrow' ? warn.detail : null;
      const outer = printed?.signature_margins.find(
        (m) => m.page === warn.page && m.inner_mm === printed.inner_mm,
      )?.uses_outer;
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          outer
            ? pagePaper(t('palette.cmd.marginOuter.beacon'), 'input-margin-outer-dialog')
            : pagePaper(t('inspector.actInnerMargin'), 'input-margin-inner-dialog', t('inspector.beaconInnerMargin')),
          ...(printed
            ? [paperFit(t('impose.scalingMode'), 'select-scaling-mode')]
            : []),
        ],
      };
    }
    case 'spine_thick':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: warn.detail?.kind === 'printed_spine_thick'
          ? [signaturesOption(t('impose.pageRange'), 'input-page-range')]
          : [],
      };
    case 'general':
    case 'missing_glyphs': {
      // The core also reports a named but unavailable family or style as a general warning.
      const kind = warn.detail?.kind;
      switch (warn.detail?.kind) {
        case 'body_font_no_coverage':
          return guided(designControl(t('tip.fontFamily'), 'select-font-family'));
        case 'chapter_heading_font_missing_glyphs':
          return guided(bookOption(t('bookOpt.headingFont'), 'select-heading-font'));
        case 'monospace_font_missing_glyphs':
        case 'monospace_font_not_fixed_pitch':
          return guided(codeFont());
        case 'preformatted_lines_exceed_measure':
          return guided(codeFont(), designControl(t('errors.field.fontSize'), 'input-font-size'));
        case 'running_head_truncated':
          return guided(bookOption(t('errors.field.runningHeadSize'), 'input-running-head-size'));
        case 'chapter_title_exceeds_sink':
          return guided(
            bookOption(t('palette.cmd.chapterSpacing.beacon'), 'input-chapter-top-space'),
            bookOption(t('errors.field.chapterTitleSize'), 'input-chapter-title-size'),
          );
        case 'drop_cap_cursive_skipped':
          return guided(bookOption(t('typeset.dropCap'), 'select-drop-cap'));
        case 'body_script_direction_mismatch':
        case 'book_rtl_text_direction_mismatch':
          return guided(textDirection());
        case 'epub_unrecognized_direction':
        case 'book_cjk_default_ltr':
          return guided(pageDirection());
        case 'book_rtl_direction_mismatch':
          // The structure report includes warnings for other volumes too.
          if (warn.detail.volume_id !== opts.activeVolumeId) {
            return { ...guided(), switchToVolume: warn.detail.volume_id };
          }
          if (warn.detail.text_rtl) return guided(pageDirection());
          if (warn.detail.page_rtl) return guided(textDirection());
          return guided(textDirection(), pageDirection());
        case 'epub_language_mismatch':
        case 'combine_language_mismatch':
          return guided(bookLanguage());
        case 'epub_rtl_direction_conflict':
        case 'combine_direction_mismatch':
        case 'text_page_direction_mismatch':
          return guided(textDirection(), pageDirection());
        case 'import_policy_levels_missing': {
          // The policy is chosen when the file is read, so it changes by reading the file again.
          const label = t('import.structurePolicyLabel');
          return guided({
            label, tab: 'file', selector: '[data-testid="replace-opt-structure-policy"]', beaconLabel: label,
            dialog: 'replaceSource',
          });
        }
      }
      const text = formatStructuredWarning(warn, i18n);
      if (
        warn.code !== 'missing_glyphs' &&
        kind !== 'font_fallback' &&
        kind !== 'chapter_heading_font_fallback' &&
        kind !== 'drop_cap_font_fallback' &&
        kind !== 'monospace_font_fallback' &&
        kind !== 'font_missing_style_face'
      ) {
        return { text, actions: [] };
      }
      return {
        text,
        actions: [
          {
            label: t('glyphBanner.addFont'),
            tab: 'file',
            selector: '[data-testid="assets-upload-font"]',
            beaconLabel: t(
              warn.code === 'missing_glyphs' ? 'inspector.beaconAddFont' : 'glyphBanner.addFont',
            ),
            dialog: 'assets',
          },
        ],
      };
    }
    case 'sewing_tape_ignored':
    case 'sewing_marks_suppressed':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [imposeOption(t('impose.sewingMarks'), 'input-sewing-stations')],
      };
    case 'creep_limited':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [opts.customSignatures
          ? signaturesOption(t('impose.customSigs'), 'input-custom-signatures')
          : signaturesOption(t('impose.sheetsPerSig'), 'input-sheets-per-sig')],
      };
    case 'creep_clips_page':
    case 'creep_excessive':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          imposeOption(
            t('impose.creep'),
            // Auto mode makes the manual input read-only.
            opts.creepAuto ? 'creep-mode-control' : 'input-creep-mm',
            t('inspector.beaconReduceCreep'),
          ),
        ],
      };
    case 'page_sides_swapped':
    case 'page_range_applied':
    case 'page_range_invalid':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [signaturesOption(t('impose.pageRange'), 'input-page-range', t('inspector.beaconPageRange'))],
      };
    case 'empty_signature_pass':
      if (warn.detail?.kind === 'blank_signature_selection') {
        const label = t('impose.signaturesMap');
        return {
          text: formatStructuredWarning(warn, i18n),
          actions: [{
            label, tab: 'print', dialog: 'signatures', beaconLabel: label,
            selector: `[data-testid="${signatureRowTestId(warn.detail.signatures[0])}"]`,
          }],
        };
      }
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [imposeOption(t('impose.duplexMode'), 'select-duplex-mode-dialog')],
      };
    case 'uniform_signature_padding':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [signaturesOption(t('sig.uniform'), 'sig-dialog-uniform-sigs')],
      };
    case 'custom_signatures_mismatch':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          signaturesOption(t('impose.customSigs'), 'input-custom-signatures', t('inspector.beaconCustomSigs')),
        ],
      };
    case 'sheet_orientation_mismatch':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('impose.orientation'),
            tab: 'print',
            selector: '[data-testid="sheet-orientation-control"]',
            beaconLabel: t('inspector.beaconPortraitSheet'),
          },
        ],
      };
    default:
      return { text: formatStructuredWarning(warn, i18n), actions: [] };
  }
}

export interface EngineWarningSources {
  structure?: Pick<
    StructureReport,
    'import_warnings' | 'structured_import_warnings' | 'warnings' | 'structured_warnings'
  > | null;
  volumeSettings?: Pick<VolumeSettingsView, 'warnings' | 'structured_warnings'> | null;
  diagnostics?: (Pick<BookDiagnostics, 'warnings' | 'structured_warnings'> &
    Partial<Pick<BookDiagnostics, 'image_warnings'>>) | null;
  chapterPreview?: Pick<ChapterPreview, 'structured_warnings'> | null;
  imposedOutput?: Pick<ImposedOutput, 'warnings' | 'structured_warnings'> | null;
  /** A reprint or archive can include a different set of pages from the canvas. */
  prepared?: Pick<PrintExport, 'structured_warnings'>;
  printReport?: InspectorPrintReport | null;
  /** The Inspector shows both outputs. An export only checks the file being saved. */
  output?: 'reading' | 'imposed';
  extra?: InspectorWarning[];
  imageWarnings?: ImageDiagnostic[];
}

/** A full compile supersedes the chapter preview, including when the book is clean. */
export function activeTypesetWarnings({
  diagnostics,
  chapterPreview,
}: Pick<EngineWarningSources, 'diagnostics' | 'chapterPreview'>): InspectorWarning[] {
  if (diagnostics) {
    const warnings = toStructuredList(diagnostics.structured_warnings, diagnostics.warnings);
    // The Images row already identifies the file, its dimensions and how to resolve it.
    const oversized = new Set(diagnostics.image_warnings?.filter(isOversizedImage).map((i) => i.asset_id));
    return oversized.size === 0 ? warnings : warnings.filter(
      (w) => w.detail?.kind !== 'unreadable_image' || !oversized.has(w.detail.asset_id),
    );
  }
  // Only surface classified preview findings. Raw engine messages include preview-window limits.
  return (chapterPreview?.structured_warnings ?? [])
    .filter((w) => w.code !== 'general' || w.detail)
    .map((w) => ({ ...w, uiKind: 'preview' }));
}

export function activeMissingGlyphWarning(
  sources: Pick<EngineWarningSources, 'diagnostics' | 'chapterPreview'>,
) {
  return activeTypesetWarnings(sources).find((w) => w.code === 'missing_glyphs');
}

/**
 * Single source of truth for deduplicating non-image engine warnings across Status Bar, Craft
 * Inspector, and Export Preflight. Deduplicates by localized message and suppresses duplicate
 * `pages_scaled_down` compile warnings once imposition reports its exact scale warning.
 *
 * Surface scopes are intentional:
 * - `StatusBar` passes core book/compile/impose warnings (oversize uses its dedicated banner and
 *   `status-oversize` pill; excluded-chapter notes follow only the active tree selection).
 * - `InspectorBody` adds those contextual UI notes via `extra`.
 * - `ExportPreflightDialog` checks print-export readiness (`diagnostics`, plus `volumeSettings` and
 *   `imposedOutput` only for Imposed Sheets; import-only structure warnings are omitted).
 */
export function collectEngineWarnings(
  sources: EngineWarningSources,
  i18n: WarningI18n,
): InspectorWarning[] {
  const imposedWarnings = sources.prepared?.structured_warnings ?? toStructuredList(
    sources.imposedOutput?.structured_warnings,
    sources.imposedOutput?.warnings,
  );
  const imposedScaleWarn = imposedWarnings.some((w) => w.code === 'pages_scaled_down');
  const diagWarnings = activeTypesetWarnings(sources);
  const oversized = new Set(
    (sources.diagnostics?.image_warnings ?? sources.imageWarnings)?.filter(isOversizedImage).map((img) => img.asset_id),
  );
  const volumeWarnings = toStructuredList(
    sources.volumeSettings?.structured_warnings,
    sources.volumeSettings?.warnings,
  );
  const structureImportWarnings = toStructuredList(
    sources.structure?.structured_import_warnings,
    sources.structure?.import_warnings,
  );
  const structureWarnings = toStructuredList(
    sources.structure?.structured_warnings,
    sources.structure?.warnings,
  );
  const { printReport } = sources;
  const reviewed = printReport?.warnings.map((w) => ({ ...w, printTarget: printReport.target })) ?? [];
  const isSourcePageWarning = (warning: InspectorWarning) =>
    warning.code === 'source_pdf_damaged' || warning.detail?.kind === 'source_pdf_unknown_filter';
  const keepPrediction = (warning: InspectorWarning) => {
    // Import and compile describe the complete PDF. The rendered file knows
    // which source pages reached this range, signature or duplex pass.
    if (sources.output === 'imposed' && (sources.prepared || sources.imposedOutput)
      && isSourcePageWarning(warning)) return false;
    return sources.prepared
      ? !isSheetImpositionOnlyWarning(warning)
      : !(imposedScaleWarn && warning.code === 'pages_scaled_down');
  };
  const rawWarnings: InspectorWarning[] = [
    ...(sources.extra ?? []),
    // Keep the selected source links above the first page of a long import report.
    ...reviewed.filter(isSourcePageWarning),
    // Once available, print diagnostics describe the selected PDF pages, even for a uniform subset.
    ...structureImportWarnings.filter((w) => !sources.diagnostics || w.code !== 'mixed_page_sizes'),
    ...structureWarnings,
    ...volumeWarnings.filter(keepPrediction),
    ...diagWarnings.filter(keepPrediction),
    ...imposedWarnings,
    // A reprint can name a different page than the book's worst case. Retain
    // its source link, but let duplicate findings keep their book-wide label.
    ...reviewed.filter((w) => !isSourcePageWarning(w)),
  ];
  const seen = new Set<string>();
  return rawWarnings.filter((w) => {
    if (sources.output === 'reading' && isSheetImpositionOnlyWarning(w)) return false;
    if (isReadingBindingWarning(w)) {
      if (sources.output === 'imposed') return false;
      if (!sources.output && samePrintedMeasurement(w.detail, rawWarnings)) return false;
    }
    if (w.detail?.kind === 'unreadable_image' && oversized.has(w.detail.asset_id)) return false;
    const formatted = formatStructuredWarning(w, i18n);
    const chapter = warningChapter(w);
    // One picture can sit behind headings and several pages. Only the row's heading tells them apart.
    const role = w.detail?.kind === 'heading_ornament_not_faded' ? w.detail.role : '';
    const key = chapter != null
      ? `${w.code}:${chapter}:${w.source_block?.block_index ?? ''}:${formatted}`
      : `${role}:${w.page || ''}:${formatted}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

/** Book-wide preflight must leave an unaffected reprint available. */
function includesSignature(signatures: number[], delivery?: ExportPreflightDelivery): boolean {
  return delivery?.type === 'signature'
    ? signatures.includes(delivery.signatureIndex)
    : signatures.length > 0;
}

/** Call on preflight warnings for the selected file. */
export function blocksPrint(warning: InspectorWarning, delivery?: ExportPreflightDelivery): boolean {
  if (warning.code === 'text_outside_trim') return true;
  const detail = warning.detail;
  if (detail?.kind !== 'back_page_clipped' && detail?.kind !== 'creep_clips_page') return false;
  return includesSignature(detail.hidden_signatures, delivery);
}

/** Keep original row numbers for source jumps and the phone's return to the list. */
export function groupInspectorWarnings(warnings: InspectorWarning[]) {
  const layout: number[] = [];
  const text: number[] = [];
  warnings.forEach(({ detail }, index) => {
    if (detail?.kind === 'long_word' || detail?.kind === 'missing_space') text.push(index);
    else layout.push(index);
  });
  return { layout, text };
}

/** The warnings that count toward any warning total: `warnings` without informational notices. */
export function countedWarnings(warnings: InspectorWarning[]): InspectorWarning[] {
  // Keep missing content at the top of the Inspector, preserving the engine order within
  // each group.
  const blocked: InspectorWarning[] = [];
  const missing: InspectorWarning[] = [];
  const others: InspectorWarning[] = [];
  for (const warning of warnings) {
    if (isInformationalWarning(warning)) continue;
    if (blocksPrint(warning)) blocked.push(warning);
    else if (
      warning.code === 'missing_glyphs' || warning.code === 'dropped_content' ||
      (warning.code === 'source_pdf_damaged' && warning.detail?.kind !== 'source_pdf_recovered_streams') ||
      warning.code === 'back_page_clipped' || warning.code === 'creep_clips_page'
    ) missing.push(warning);
    else others.push(warning);
  }
  return blocked.concat(missing, others);
}

/**
 * The engine warnings that count: `collectEngineWarnings` without informational notices
 * (`isInformationalWarning`). Every warning count, warning tip, export gate, and Inspector
 * open-or-reveal choice reads this, so they agree; the Craft Inspector still lists the notices.
 */
export function collectCountedEngineWarnings(
  sources: EngineWarningSources,
  i18n: WarningI18n,
): InspectorWarning[] {
  return countedWarnings(collectEngineWarnings(sources, i18n));
}

/**
 * Warnings that apply only to laying pages onto imposed printer sheets. The Reading PDF is never
 * imposed, so its export preflight leaves these out while keeping layout/binding warnings such as
 * `inner_gutter_narrow` and `spine_thick`. Typed exhaustively so any new `WarningCode` forces an
 * explicit decision at compile time.
 */
const SHEET_IMPOSITION_ONLY_WARNING_CODES: Record<WarningCode, boolean> = {
  trim_marks_suppressed: true,
  mixed_size_marks_suppressed: true,
  spine_bounds_suppressed: true,
  sewing_tape_ignored: true,
  page_sides_swapped: true,
  creep_limited: true,
  creep_clips_page: true,
  back_page_clipped: true,
  back_marks_clipped: true,
  sewing_marks_suppressed: true,
  pages_scaled_down: true,
  inner_gutter_narrow: false,
  outer_margins_narrow: false,
  narrow_text_column: false,
  margins_held_for_text: false,
  missing_glyphs: false,
  creep_excessive: true,
  page_range_applied: true,
  page_range_invalid: true,
  custom_signatures_mismatch: true,
  uniform_signature_padding: true,
  empty_signature_pass: true,
  sheet_orientation_mismatch: true,
  calibration_sheet_turned: true,
  printer_not_checked: true,
  spine_thick: false,
  collation_marks_dense: true,
  collation_marks_obscured: true,
  vertical_writing_fallback: false,
  static_index_pages: false,
  line_overflow: false,
  text_outside_trim: false,
  chapter_folio_overlap: false,
  source_pdf_damaged: false,
  mixed_page_sizes: true,
  dropped_content: false,
  general: false,
};

export function isPrintedBindingWarning({ detail }: Pick<InspectorWarning, 'detail'>): boolean {
  return detail?.kind === 'printed_gutter_narrow'
    || detail?.kind === 'printed_spine_thick'
    || (detail?.kind === 'spine_thick' && detail.is_pdf);
}

export function isSheetImpositionOnlyWarning(warning: Pick<InspectorWarning, 'code' | 'detail'>): boolean {
  return SHEET_IMPOSITION_ONLY_WARNING_CODES[warning.code] || isPrintedBindingWarning(warning);
}

function isReadingBindingWarning({ detail }: InspectorWarning): boolean {
  return detail?.kind === 'inner_gutter_narrow'
    || (detail?.kind === 'spine_thick' && !detail.is_pdf);
}

/** When both outputs agree, keep the sheet warning with its link to the tightest page. */
function samePrintedMeasurement(reading: InspectorWarning['detail'], warnings: InspectorWarning[]): boolean {
  return warnings.some(({ detail }) => {
    if (reading?.kind === 'spine_thick' && detail?.kind === 'printed_spine_thick') {
      return detail.spine_mm === reading.spine_mm;
    }
    return reading?.kind === 'inner_gutter_narrow' && detail?.kind === 'printed_gutter_narrow'
      && detail.inner_mm === reading.inner_mm && detail.spine_mm === reading.spine_mm;
  });
}

/** Deliberate exclusions only need a reminder while their text is open. */
export function selectedExclusionWarning(
  structure: StructureReport | null,
  selectedNodeId: number | null,
  { t }: WarningI18n,
): InspectorWarning | null {
  if (!structure || structure.source_kind === 'pdf' || selectedNodeId === null) return null;
  const { summary, volumeId, container } = chapterLocation(structure, selectedNodeId);
  if (container || volumeId !== null || !structure.volumes.some((v) => v.node_ids?.length)) return null;
  const title = (summary && nodeDisplayTitle(summary)) || t('structure.sectionFallback', { id: selectedNodeId });
  // A title page from the source is left out for a reason the user should see: Quire prints its own.
  const titlePage = structure.boilerplate_candidates.some(
    (c) => c.node_id === selectedNodeId && c.skip_in_bulk_exclusion,
  );
  const key = titlePage ? 'inspector.excludedTitlePageWarn' : 'inspector.excludedWarn';
  return { code: 'general', uiKind: 'excluded', message: t(key, { title }) };
}

/**
 * The counted engine warnings an export preflight lists for `kind`. The export gate and the
 * preflight dialog both read this, so a Reading PDF never stops on a warning it does not list.
 */
export function exportPreflightEngineWarnings(
  kind: 'reading' | 'imposed',
  sources: Pick<EngineWarningSources, 'diagnostics' | 'volumeSettings' | 'imposedOutput'> & {
    selection?: { structure: StructureReport | null; selectedNodeId: number | null };
  },
  i18n: WarningI18n,
  delivery?: ExportPreflightDelivery,
): InspectorWarning[] {
  const { selection } = sources;
  const excluded = selection && selectedExclusionWarning(selection.structure, selection.selectedNodeId, i18n);
  const extra = excluded ? [excluded] : [];
  if (kind === 'imposed') {
    const { diagnostics, volumeSettings, imposedOutput } = sources;
    const warnings = collectCountedEngineWarnings({
      diagnostics, volumeSettings, imposedOutput, extra, output: kind, prepared: delivery?.file,
    }, i18n);
    return warnings.flatMap((warning) => imposedWarningForDelivery(warning, delivery));
  }
  return collectCountedEngineWarnings({ diagnostics: sources.diagnostics, extra, output: kind }, i18n);
}

/** Keep the same groups as a full export, narrowing a reprint to its own signature. */
function imposedWarningForDelivery(warning: InspectorWarning, delivery?: ExportPreflightDelivery): InspectorWarning[] {
  const { detail } = warning;
  if (
    detail?.kind === 'text_outside_trim' || detail?.kind === 'chapter_folio_overlap'
    || detail?.kind === 'added_page_text_overflow'
  ) {
    return includesSignature(detail.signatures, delivery) ? [warning] : [];
  }
  if (delivery?.type !== 'signature') return [warning];
  const signature = delivery.signatureIndex;
  if (detail?.kind === 'printed_gutter_narrow') {
    const margin = detail.signature_margins.find((m) => m.signature === signature);
    return margin ? [{
      ...warning,
      page: margin.page,
      detail: { ...detail, inner_mm: margin.inner_mm, signature_margins: [margin] },
    }] : [];
  }
  if (detail?.kind === 'empty_signature_pass') {
    if (detail.signature !== signature && !detail.additional_signatures?.includes(signature)) return [];
    return [{ ...warning, detail: { kind: detail.kind, signature, backs_only: detail.backs_only } }];
  }
  if (detail?.kind === 'blank_signature_selection' || detail?.kind === 'collation_marks_obscured') {
    if (!detail.signatures.includes(signature)) return [];
    return [{ ...warning, detail: { ...detail, signatures: [signature] } }];
  }
  return [warning];
}

export interface StatusWarningTally {
  total: number;
  tip: string | undefined;
  sections: ('warnings' | 'images')[];
  reveal: 'warnings' | 'images';
}

/** The Status Bar warning pill: its total, hover tip, and the Inspector sections it opens. */
export function statusWarningTally(
  engineCount: number,
  imageCount: number,
  tp: WarningI18n['tp'],
): StatusWarningTally {
  const tipParts: string[] = [];
  const sections: ('warnings' | 'images')[] = [];
  if (engineCount > 0) {
    tipParts.push(tp('status.layoutWarnings', engineCount));
    sections.push('warnings');
  }
  if (imageCount > 0) {
    tipParts.push(tp('images.warningCount', imageCount));
    sections.push('images');
  }
  return {
    total: engineCount + imageCount,
    tip: tipParts.length > 0 ? tipParts.join(' · ') : undefined,
    sections,
    reveal: engineCount > 0 ? 'warnings' : 'images',
  };
}

/** How many short pages a tightening run fixed. The core keeps a run only if it leaves fewer of them. */
export function shortPagesFixed(
  report: Pick<NudgeReport, 'before_short_trailing' | 'after_short_trailing'>,
  { tp, formatNumber = (n) => String(n) }: WarningI18n,
): string {
  const { before_short_trailing: total, after_short_trailing: left } = report;
  const fixed = total - left;
  return tp(left === 0 ? 'inspector.nudgeFixedAll' : 'inspector.nudgeFixed', fixed, {
    count: formatNumber(fixed, 0), total: formatNumber(total, 0),
  });
}

export interface StructureDecisionRow {
  label: string;
  value: string;
}

/**
 * Picker options for the import structure policy, `auto` first. The labels are the ones the
 * Craft Inspector shows for the policy a book was imported with, so a choice reads the same in
 * the dialog and in the decision readout.
 */
export function structurePolicyOptions(
  t: WarningI18n['t'],
): { value: StructurePolicy; label: string }[] {
  return [
    { value: 'auto', label: t('import.structurePolicyAuto') },
    ...(Object.keys(STRUCTURE_POLICY_KEYS) as Exclude<StructurePolicy, 'auto'>[]).map((value) => ({
      value,
      label: t(STRUCTURE_POLICY_KEYS[value]),
    })),
  ];
}

const PREAMBLE_KEYS = {
  front_matter: 'structure.kind.front_matter',
  chapter: 'structure.kind.chapter',
} as const satisfies Record<Exclude<PreambleDecision, 'none'>, string>;

/**
 * Label and value rows for the core's import structure decision, shared by the Craft Inspector
 * readout and the copied import report. Rows that carry no information (automatic policy, zero
 * counts, no preamble) are left out. Combined files can each have their own split rule and
 * preamble, and the decision holds only one, so those rows are left out too.
 */
export function structureDecisionRows(
  decision: StructureDecision,
  i18n: WarningI18n,
  sourceFormat?: SourceFormat | null,
): StructureDecisionRow[] {
  const { t } = i18n;
  const fmt = (n: number) => (i18n.formatNumber ? i18n.formatNumber(n, 0) : String(n));
  const combined = sourceFormat === 'combined';
  const rows: StructureDecisionRow[] = [];
  if (!combined) {
    rows.push({ label: t('inspector.structureRule'), value: formatImportSplitRule(decision.split_rule, t) });
  }
  if (decision.policy !== 'auto') {
    rows.push({
      label: t('inspector.structurePolicy'),
      value: t(STRUCTURE_POLICY_KEYS[decision.policy]),
    });
  }
  if (decision.part_count > 0) {
    rows.push({ label: t('inspector.structureParts'), value: fmt(decision.part_count) });
  }
  rows.push({ label: t('inspector.structureChapters'), value: fmt(decision.chapter_count) });
  if (decision.untitled_parts > 0) {
    rows.push({ label: t('inspector.structureUntitledParts'), value: fmt(decision.untitled_parts) });
  }
  if (decision.untitled_chapters > 0) {
    rows.push({
      label: t('inspector.structureUntitledChapters'),
      value: fmt(decision.untitled_chapters),
    });
  }
  if (decision.dropped_empty_subheadings > 0) {
    rows.push({
      label: t('inspector.structureDroppedSubheadings'),
      value: fmt(decision.dropped_empty_subheadings),
    });
  }
  if (decision.dropped_empty_sections > 0) {
    rows.push({
      label: t('inspector.structureDroppedSections'),
      value: fmt(decision.dropped_empty_sections),
    });
  }
  if (!combined && decision.preamble !== 'none') {
    rows.push({ label: t('inspector.structurePreamble'), value: t(PREAMBLE_KEYS[decision.preamble]) });
  }
  const toc = decision.toc;
  if (toc) {
    const tocRows = [
      ['inspector.structureTocInText', toc.in_text_entries],
      ['inspector.structureTocAliases', toc.alias_entries],
      ['inspector.structureTocDangling', toc.dangling_entries],
      ['inspector.structureNavListsSkipped', toc.nav_lists_skipped],
      ['inspector.structureNonLinear', toc.non_linear_items],
      ['inspector.structureTocOverLimit', toc.entries_over_limit],
    ] as const;
    for (const [key, count] of tocRows) {
      if (count > 0) rows.push({ label: t(key), value: fmt(count) });
    }
    if (toc.lone_chapter_unwrapped) {
      rows.push({
        label: t('inspector.structureLoneChapterUnwrapped'),
        value: t('inspector.structureLoneChapterUnwrappedValue'),
      });
    }
  }
  return rows;
}

/** One line on how the manuscript was split, for example "10 chapters, using the table of contents". */
export function structureDecisionSummary(
  decision: StructureDecision,
  i18n: WarningI18n,
  sourceFormat?: SourceFormat | null,
): string {
  const { t, tp } = i18n;
  const fmt = (n: number) => (i18n.formatNumber ? i18n.formatNumber(n, 0) : String(n));
  const chapters = tp('warn.importChaptersCount', decision.chapter_count, { count: fmt(decision.chapter_count) });
  const parts = decision.part_count > 0
    ? tp('warn.importPartsCount', decision.part_count, { count: fmt(decision.part_count) })
    : null;
  // Combined files can each have their own rule. Their notes state it.
  if (sourceFormat === 'combined') return parts ? `${parts} · ${chapters}` : chapters;
  if (decision.split_rule === 'single_chapter') return chapters;
  const rule = formatImportSplitRule(decision.split_rule, t);
  if (!parts) return t('inspector.importSummary', { chapters, rule });
  return t('inspector.importSummaryParts', { parts, chapters, rule });
}

/**
 * Builds a concise plain-text import summary that users can copy directly from Craft Inspector
 * to review how Quire parsed their manuscript and fix their source file.
 */
export function buildImportReport(
  structure: Pick<
    StructureReport,
    | 'title'
    | 'source_format'
    | 'chapter_count'
    | 'total_words'
    | 'asset_count'
    | 'import_warnings'
    | 'structured_import_warnings'
    | 'structure_decision'
  >,
  i18n: WarningI18n,
): string {
  const { t } = i18n;
  const fmt = i18n.formatNumber ?? ((n: number) => String(n));
  const importWarns = toStructuredList(
    structure.structured_import_warnings,
    structure.import_warnings,
  );
  const formatLabel = formatSourceFormatLabel(structure.source_format ?? 'epub', t);
  const lines: string[] = [
    t('inspector.importReportTitle'),
    `${structure.title}`,
    t('inspector.importReportMeta', {
      format: formatLabel,
      chapters: fmt(structure.chapter_count, 0),
      words: fmt(structure.total_words, 0),
      assets: fmt(structure.asset_count, 0),
    }),
    ...(structure.structure_decision
      ? [
          '',
          t('inspector.structureDecision'),
          ...structureDecisionRows(structure.structure_decision, i18n, structure.source_format).map(
            (row) => `- ${t('inspector.structureReportRow', { label: row.label, value: row.value })}`,
          ),
        ]
      : []),
    '',
    t('inspector.importReportNotes', { count: fmt(importWarns.length, 0) }),
    ...importWarns.map((w) => `- ${formatStructuredWarning(w, i18n)}`),
  ];
  return `${lines.join('\n')}\n`;
}

/** The gallery also keeps unused files and a direct target opened from an excluded chapter. */
export function filterImagesForVolume(
  images: ImageDiagnostic[],
  volumeNodeIds?: ReadonlySet<number> | null,
  targetAssetId?: string,
): ImageDiagnostic[] {
  if (!volumeNodeIds || volumeNodeIds.size === 0) return images;
  return images.filter(
    (i) =>
      i.asset_id === targetAssetId ||
      !i.used_in_node_ids ||
      i.used_in_node_ids.length === 0 ||
      i.used_in_node_ids.some((nid) => volumeNodeIds.has(nid)),
  );
}

/** The library can retain files with no placement that prints in this book. */
export function isIllustrationWarning(
  image: ImageDiagnostic,
  volumeNodeIds?: ReadonlySet<number> | null,
): boolean {
  return image.severity !== 'ok' && image.placement !== 'hidden' &&
    Boolean(image.used_in_node_ids?.some((id) => !volumeNodeIds?.size || volumeNodeIds.has(id)));
}

/**
 * The image DPI warnings to show. A compiled book's `image_warnings` already covers chapter
 * illustrations and layout artwork. Before a compile, the same two sources come from
 * `inspect_images` and `VolumeSettingsView.artwork_diagnostics`. When `volumeNodeIds` is provided
 * before a compile, illustrations referenced only by other books in a multi-book split are omitted.
 */
export function activeImageWarnings(
  diagnostics: Pick<BookDiagnostics, 'image_warnings'> | null | undefined,
  images: ImageDiagnostic[],
  artworkDiagnostics: ImageDiagnostic[] | null | undefined,
  isPdfProject: boolean,
  volumeNodeIds?: ReadonlySet<number> | null,
): ImageDiagnostic[] {
  if (isPdfProject) return [];
  if (diagnostics) return diagnostics.image_warnings;
  return [
    ...images.filter((i) => isIllustrationWarning(i, volumeNodeIds)),
    ...(artworkDiagnostics ?? []).filter((i) => i.severity !== 'ok'),
  ];
}

export function isOversizedImage(img: ImageDiagnostic): boolean {
  return img.placement !== 'hidden' && Boolean(img.raster_overflow);
}

const IMAGE_ROLE_KEYS = {
  title_page: 'images.roleTitlePage',
  divider_page: 'images.roleDividerPage',
  end_page: 'images.roleEndPage',
  added_page: 'images.roleAddedPage',
  chapter_heading_ornament: 'images.roleChapterHeadingOrnament',
  title_page_ornament: 'images.roleTitlePageOrnament',
  divider_ornament: 'images.roleDividerOrnament',
  end_page_ornament: 'images.roleEndPageOrnament',
  scene_break: 'images.roleSceneBreak',
  drop_cap: 'images.roleDropCap',
} as const satisfies Record<Exclude<ImageRole, 'illustration'>, string>;

/** A short label for layout artwork, or `null` for a chapter illustration. */
export function imageRoleLabel(
  role: ImageRole | undefined,
  t: I18nContextValue['t'],
): string | null {
  if (!role || role === 'illustration') return null;
  return t(IMAGE_ROLE_KEYS[role]);
}

/** Translated severity label matching core `classify_dpi` thresholds. */
export function dpiSeverityLabel(severity: DpiSeverity, t: I18nContextValue['t']): string {
  if (severity === 'critical') return t('images.dpiCritical');
  if (severity === 'low') return t('images.dpiLow');
  return t('images.dpiOk');
}

/**
 * Single source of truth for translated DPI threshold hints across Craft Inspector, Illustrations
 * Studio, Page Design, and Assets. Thresholds match core `classify_dpi` (< 150 critical,
 * 150-199 borderline, 200+ ok).
 */
export function imageWarningHint(
  img: ImageDiagnostic,
  t: I18nContextValue['t'],
  opts?: {
    widthPercent?: number;
    heldBy?: ImageHeldBy;
    widthMin?: number;
    formatNumber?: I18nContextValue['formatNumber'];
  },
): string | null {
  if (img.placement === 'hidden') return null;
  if (img.raster_overflow) {
    const { width_px, height_px, max_pixels } = img.raster_overflow;
    return t('images.pixelLimitHint', { width: width_px, height: height_px, max: max_pixels / 1_000_000 });
  }
  if (img.severity === 'ok') return null;
  if (img.effective_dpi == null) {
    return img.severity === 'critical' ? t('images.dpiHintUnreadable') : t('images.dpiLow');
  }
  const dpi = Math.floor(img.effective_dpi);
  const isZoomed = (img.zoom ?? 1) > 1.01;
  const isCover = img.plate_fit === 'cover';
  const framedHint = () => {
    if (isCover) {
      return img.severity === 'critical'
        ? t('images.dpiHintCriticalFramed')
        : t('images.dpiHintLowFramed');
    }
    if (isZoomed) {
      return img.severity === 'critical'
        ? t('images.dpiHintCriticalZoom')
        : t('images.dpiHintLowZoom');
    }
    return img.severity === 'critical'
      ? t('images.dpiHintCriticalFixed')
      : t('images.dpiHintLowFixed');
  };
  switch (img.role) {
    case 'title_page':
    case 'divider_page':
    case 'end_page':
      return framedHint();
    case 'scene_break':
    case 'chapter_heading_ornament':
    case 'title_page_ornament':
    case 'divider_ornament':
    case 'end_page_ornament':
      return t('assets.ornamentDpiTip', { dpi });
    case 'drop_cap':
      return t('assets.initialDpiTip', { dpi });
    default:
      break;
  }
  if (img.placement !== 'inline') {
    return framedHint();
  }
  const requestedWidth = opts?.widthPercent ?? img.width_percent;
  const effectivePct = img.effective_width_percent ?? null;
  if (opts?.widthMin != null && (effectivePct ?? requestedWidth) <= opts.widthMin) {
    if (isZoomed) return t(img.severity === 'critical' ? 'images.dpiHintCriticalZoom' : 'images.dpiHintLowZoom');
    return t(img.severity === 'critical' ? 'images.dpiHintCriticalFixed' : 'images.dpiHintLowFixed');
  }
  if (img.severity === 'critical') {
    if (!isZoomed && (opts?.heldBy ?? img.limits?.held_by) === 'minimum_size' && img.limits) {
      return t('images.dpiHintCriticalTiny', { min: img.limits.min_width_mm });
    }
    if (isZoomed) {
      return t('images.dpiHintCriticalInlineZoom');
    }
    return t('images.dpiHintCritical');
  }
  if (isZoomed) {
    return t('images.dpiHintLowInlineZoom');
  }
  if (effectivePct != null && effectivePct < requestedWidth - 0.05) {
    return t('images.dpiHintBorderlineCapped', {
      pct: opts?.formatNumber?.(effectivePct, 1) ?? effectivePct,
      dpi,
    });
  }
  return img.cap_to_natural_size ? t('images.dpiHintBorderline') : t('images.dpiHintLow');
}
