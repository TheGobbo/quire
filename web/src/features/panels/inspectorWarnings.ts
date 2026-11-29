import { humanizeWarningText } from '@/client/humanizeError';
import type { ChapterView, StructuredWarning, WarningCode } from '@/client/types';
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
  uiKind?: 'oversize' | 'excluded';
}

export function warningActionsFor(
  warn: InspectorWarning,
  t: I18nContextValue['t'],
): ParsedWarning {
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
        text: humanizeWarningText(warn.message, t),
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
        text: warn.message,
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
        text: warn.message,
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
        text: humanizeWarningText(warn.message, t),
        actions: [
          {
            label: t('inspector.actAdjustCreep'),
            tab: 'impose',
            selector: '[data-testid="input-creep-mm"]',
            beaconLabel: t('inspector.beaconReduceCreep'),
            openImposeOptions: true,
          },
        ],
      };
    case 'page_range_applied':
    case 'page_range_invalid':
      return {
        text: humanizeWarningText(warn.message, t),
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
        text: humanizeWarningText(warn.message, t),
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
    default:
      return { text: humanizeWarningText(warn.message, t), actions: [] };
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

export function inferInitialLetter(id: string): string | null {
  const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
  return match ? match[1].toUpperCase() : null;
}

export function extractOpeningLetter(ch: ChapterView | null): string | null {
  if (!ch) return null;
  for (const blk of ch.blocks) {
    if (blk.kind === 'heading' || blk.kind === 'image' || blk.kind === 'scene_break') {
      continue;
    }
    const m = /\p{L}/u.exec(blk.text);
    if (m) return m[0].toUpperCase();
  }
  return null;
}
