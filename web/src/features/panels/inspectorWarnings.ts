import {
  formatSourceFormatLabel,
  formatStructuredWarning,
  type WarningI18n,
} from '@/client/humanizeError';
import type {
  BookDiagnostics,
  ChapterView,
  DpiSeverity,
  ImageDiagnostic,
  ImageRole,
  ImposedOutput,
  StructureReport,
  StructuredWarning,
  VolumeSettingsView,
  WarningCode,
  WarningDetail,
} from '@/client/types';
import type { I18nContextValue } from '@/i18n';
import type { RibbonTabId } from '@/state/studioStore';

export interface GuidedWarningAction {
  label: string;
  tab: RibbonTabId;
  selector: string;
  beaconLabel: string;
  openImposeOptions?: boolean;
  openAssets?: boolean;
}

export interface ParsedWarning {
  text: string;
  actions: GuidedWarningAction[];
}

export interface InspectorWarning {
  code: WarningCode;
  message: string;
  detail?: WarningDetail | null;
  source_file?: string | null;
  uiKind?: 'oversize' | 'excluded';
}

export function warningActionsFor(
  warn: InspectorWarning,
  i18n: WarningI18n,
  opts: { creepAuto?: boolean } = {},
): ParsedWarning {
  const { t } = i18n;
  switch (warn.code) {
    case 'trim_marks_suppressed':
      return {
        text: t('inspector.warnTrimSuppressed'),
        actions: [
          {
            label: t('inspector.actTrimMarks'),
            tab: 'impose',
            selector: '[data-testid="switch-trim-marks"]',
            beaconLabel: t('inspector.beaconTrimMarks'),
          },
          {
            label: t('inspector.actTrimSize'),
            tab: 'typeset',
            selector: '[data-testid="select-trim-preset"]',
            beaconLabel: t('inspector.beaconSmallerTrim'),
          },
        ],
      };
    case 'pages_scaled_down':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actTrimSize'),
            tab: 'typeset',
            selector: '[data-testid="select-trim-preset"]',
            beaconLabel: t('inspector.beaconAdjustTrim'),
          },
          {
            label: t('inspector.actSheetSize'),
            tab: 'impose',
            selector: '[data-testid="select-sheet-preset"]',
            beaconLabel: t('inspector.beaconLargerSheet'),
          },
          {
            label: t('inspector.actImposeOptions'),
            tab: 'impose',
            selector: '[data-testid="select-scaling-mode"]',
            beaconLabel: t('inspector.beaconScalingMode'),
            openImposeOptions: true,
          },
        ],
      };
    case 'inner_gutter_narrow':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actInnerMargin'),
            tab: 'typeset',
            selector: '[data-testid="input-margin-inner"]',
            beaconLabel: t('inspector.beaconInnerMargin'),
          },
        ],
      };
    case 'missing_glyphs':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actFontsOrnaments'),
            tab: 'file',
            selector: '[data-testid="assets-upload-font"]',
            beaconLabel: t('inspector.beaconAddFont'),
            openAssets: true,
          },
        ],
      };
    case 'creep_excessive':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actAdjustCreep'),
            tab: 'impose',
            // Auto mode makes the mm input read-only; the mode control is what changes it.
            selector: opts.creepAuto
              ? '[data-testid="creep-mode-control"]'
              : '[data-testid="input-creep-mm"]',
            beaconLabel: t('inspector.beaconReduceCreep'),
            openImposeOptions: true,
          },
        ],
      };
    case 'page_range_applied':
    case 'page_range_invalid':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actImposeOptions'),
            tab: 'impose',
            selector: '[data-testid="input-page-range"]',
            beaconLabel: t('inspector.beaconPageRange'),
            openImposeOptions: true,
          },
        ],
      };
    case 'custom_signatures_mismatch':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('inspector.actImposeOptions'),
            tab: 'impose',
            selector: '[data-testid="input-custom-signatures"]',
            beaconLabel: t('inspector.beaconCustomSigs'),
            openImposeOptions: true,
          },
        ],
      };
    case 'leading_blanks_verso_start':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('impose.signaturesMap'),
            tab: 'impose',
            selector: '[data-testid="ribbon-signatures-map"]',
            beaconLabel: t('inspector.beaconBlankPlacement'),
          },
        ],
      };
    case 'sheet_orientation_mismatch':
      return {
        text: formatStructuredWarning(warn, i18n),
        actions: [
          {
            label: t('impose.orientation'),
            tab: 'impose',
            selector: '[data-testid="sheet-orientation-control"]',
            beaconLabel: t('inspector.beaconPortraitSheet'),
          },
        ],
      };
    default:
      return { text: formatStructuredWarning(warn, i18n), actions: [] };
  }
}

export function toStructuredList(
  structured: StructuredWarning[] | undefined,
  fallbackStrings: string[] | undefined,
): InspectorWarning[] {
  if (structured && structured.length > 0) {
    return structured;
  }
  return (fallbackStrings ?? []).map((message) => ({ code: 'general', message }));
}

export interface EngineWarningSources {
  structure?: Pick<
    StructureReport,
    'import_warnings' | 'structured_import_warnings' | 'warnings' | 'structured_warnings'
  > | null;
  volumeSettings?: Pick<VolumeSettingsView, 'warnings' | 'structured_warnings'> | null;
  diagnostics?: Pick<BookDiagnostics, 'warnings' | 'structured_warnings'> | null;
  imposedOutput?: Pick<ImposedOutput, 'warnings' | 'structured_warnings'> | null;
  extra?: InspectorWarning[];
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
  const imposedWarnings = toStructuredList(
    sources.imposedOutput?.structured_warnings,
    sources.imposedOutput?.warnings,
  );
  const imposedScaleWarn = imposedWarnings.some((w) => w.code === 'pages_scaled_down');
  const diagWarnings = toStructuredList(
    sources.diagnostics?.structured_warnings,
    sources.diagnostics?.warnings,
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
  const rawWarnings: InspectorWarning[] = [
    ...(sources.extra ?? []),
    ...structureImportWarnings,
    ...structureWarnings,
    ...volumeWarnings,
    ...diagWarnings.filter((w) => !(imposedScaleWarn && w.code === 'pages_scaled_down')),
    ...imposedWarnings,
  ];
  const seen = new Set<string>();
  return rawWarnings.filter((w) => {
    const formatted = formatStructuredWarning(w, i18n);
    const key =
      w.detail?.kind === 'static_index_pages'
        ? `${w.code}:${w.detail.node_id}:${formatted}`
        : formatted;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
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
    '',
    t('inspector.importReportNotes', { count: fmt(importWarns.length, 0) }),
    ...importWarns.map((w) => `- ${formatStructuredWarning(w, i18n)}`),
  ];
  return `${lines.join('\n')}\n`;
}

export function inferInitialLetter(id: string): string | null {
  const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
  return match ? match[1].toUpperCase() : null;
}

export function extractOpeningLetter(ch: ChapterView | null): string | null {
  if (!ch) return null;
  for (const blk of ch.blocks) {
    if (
      blk.kind === 'heading' ||
      blk.kind === 'image' ||
      blk.kind === 'scene_break' ||
      blk.align != null
    ) {
      continue;
    }
    const m = /\p{L}/u.exec(blk.text);
    if (m) return m[0].toUpperCase();
  }
  return null;
}

/** Filter `inspect_images` results to images referenced by `volumeNodeIds` (or unreferenced). */
export function filterImagesForVolume(
  images: ImageDiagnostic[],
  volumeNodeIds?: ReadonlySet<number> | null,
): ImageDiagnostic[] {
  if (!volumeNodeIds || volumeNodeIds.size === 0) return images;
  return images.filter(
    (i) =>
      !i.used_in_node_ids ||
      i.used_in_node_ids.length === 0 ||
      i.used_in_node_ids.some((nid) => volumeNodeIds.has(nid)),
  );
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
  const scopedImages = filterImagesForVolume(images, volumeNodeIds);
  return [
    ...scopedImages.filter((i) => i.severity !== 'ok' && i.placement !== 'hidden'),
    ...(artworkDiagnostics ?? []).filter((i) => i.severity !== 'ok'),
  ];
}

const IMAGE_ROLE_KEYS = {
  title_page: 'images.roleTitlePage',
  divider_page: 'images.roleDividerPage',
  end_page: 'images.roleEndPage',
  added_page: 'images.roleAddedPage',
  chapter_heading_ornament: 'images.roleChapterHeadingOrnament',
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
  opts?: { widthPercent?: number },
): string | null {
  if (img.severity === 'ok' || img.placement === 'hidden') return null;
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
      return t('assets.ornamentDpiTip', { dpi });
    case 'drop_cap':
      return t('assets.initialDpiTip', { dpi });
    default:
      break;
  }
  if (img.placement !== 'inline') {
    return framedHint();
  }
  if (img.severity === 'critical') {
    if (img.cap_to_natural_size && !isZoomed && img.width_px != null && img.width_px < 60) {
      return t('images.dpiHintCriticalTiny');
    }
    if (isZoomed) {
      return t('images.dpiHintCriticalInlineZoom');
    }
    return t('images.dpiHintCritical');
  }
  if (isZoomed) {
    return t('images.dpiHintLowInlineZoom');
  }
  const requestedWidth = opts?.widthPercent ?? img.width_percent;
  const effectivePct = img.effective_width_percent ?? null;
  if (img.cap_to_natural_size && effectivePct != null && effectivePct < requestedWidth - 0.5) {
    return t('images.dpiHintBorderlineCapped', {
      pct: Math.floor(effectivePct),
      dpi,
    });
  }
  return img.cap_to_natural_size ? t('images.dpiHintBorderline') : t('images.dpiHintLow');
}
