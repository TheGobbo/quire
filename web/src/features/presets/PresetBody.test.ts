import { describe, expect, it } from 'vitest';
import type { PresetApplied } from '@/client/types';
import { createTranslator, type LocaleMessages } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import {
  buildApplyPresetOptions,
  buildExportPresetArgs,
  formatPresetReportText,
  localizePresetReportLines,
  MAX_PRESET_JSON_BYTES,
  parsePresetPreview,
} from './PresetBody';
import { exportTextDiffers } from './PresetDialog';

const CATALOGS: Record<'en' | 'pt-BR' | 'es' | 'fr' | 'de', LocaleMessages | null> = {
  en: null,
  'pt-BR': ptBrMessages as LocaleMessages,
  es: esMessages as LocaleMessages,
  fr: frMessages as LocaleMessages,
  de: deMessages as LocaleMessages,
};

describe('PresetBody helpers', () => {
  it('parses valid and forward-compatible presets while rejecting invalid or versionless JSON', () => {
    expect(parsePresetPreview('{}')).toEqual({ ok: false, reason: 'missing_version' });
    expect(parsePresetPreview('{"schema_version": 0}')).toEqual({
      ok: false,
      reason: 'missing_version',
    });
    expect(parsePresetPreview('not-json')).toEqual({ ok: false, reason: 'invalid_json' });
    expect(parsePresetPreview('[]')).toEqual({ ok: false, reason: 'invalid_json' });
    expect(parsePresetPreview('a'.repeat(MAX_PRESET_JSON_BYTES + 1))).toEqual({
      ok: false,
      reason: 'too_large',
    });
    expect(parsePresetPreview('{"schema_version":1,"name":"Custom"}', 10)).toEqual({
      ok: false,
      reason: 'too_large',
    });

    const parsed = parsePresetPreview(
      JSON.stringify({
        schema_version: 2,
        name: 'Trade Octavo',
        description: 'House style',
        unknown_future_field: { enabled: true },
        layout: {
          trim_width_mm: 140,
          trim_height_mm: 210,
          font_family: 'EB Garamond',
          font_size_pt: 11,
        },
        imposition: {
          format: 'quarto',
          sheets_per_signature: 4,
          sheet_width_mm: 297,
          sheet_height_mm: 210,
        },
        direction: {
          text_direction: 'rtl',
          page_direction: 'rtl',
        },
      }),
    );
    expect(parsed).toEqual({
      ok: true,
      summary: {
        schemaVersion: 2,
        name: 'Trade Octavo',
        description: 'House style',
        trimWidthMm: 140,
        trimHeightMm: 210,
        fontFamily: 'EB Garamond',
        fontSizePt: 11,
        imposeFormat: 'quarto',
        sheetsPerSignature: 4,
        sheetWidthMm: 297,
        sheetHeightMm: 210,
        hasDirection: true,
        textDirection: 'rtl',
        pageDirection: 'rtl',
      },
    });
  });

  it('builds export and apply payloads respecting direction opt-in and multi-volume scope', () => {
    expect(
      buildExportPresetArgs({
        name: '  House Style  ',
        description: '   ',
        volumeId: 2,
        includeDirection: false,
      }),
    ).toEqual({
      volume_id: 2,
      name: 'House Style',
      description: null,
      include_direction: false,
    });

    expect(
      buildApplyPresetOptions(
        {
          filename: 'house.quire-preset.json',
          rawJson: '{}',
          scope: 'volume',
          volumeId: 2,
          applyDirection: true,
        },
        true,
        false,
      ),
    ).toEqual({
      volumeId: 2,
      applyDirection: false,
    });

    expect(
      buildApplyPresetOptions(
        {
          filename: 'house.quire-preset.json',
          rawJson: '{}',
          scope: 'all',
          volumeId: 2,
          applyDirection: true,
        },
        true,
        true,
      ),
    ).toEqual({
      volumeId: null,
      applyDirection: true,
    });
  });

  it('tracks volume selection and reading direction in the export dirty guard', () => {
    const initial = { name: 'Book', description: '', volumeId: 1, includeDirection: false };
    expect(exportTextDiffers({ ...initial }, initial)).toBe(false);
    expect(exportTextDiffers({ ...initial, name: 'Book 2' }, initial)).toBe(true);
    expect(exportTextDiffers({ ...initial, description: 'Notes' }, initial)).toBe(true);
    expect(exportTextDiffers({ ...initial, volumeId: 2 }, initial)).toBe(true);
    expect(exportTextDiffers({ ...initial, includeDirection: true }, initial)).toBe(true);
  });

  it('localizes every preset warning variant cleanly across all 5 locales', () => {
    const applied: PresetApplied = {
      preset_name: 'Press Style',
      volumes_updated: [1],
      direction_applied: false,
      pdf_imposition_only: false,
      state_version: 3,
      warnings: [],
      structured_warnings: [
        {
          code: 'general',
          message: 'raw asset not loaded',
          informational: false,
          detail: {
            kind: 'preset_asset_not_loaded',
            asset_id: 'ornaments/fleuron.svg',
            role: 'scene_break_asset',
          },
        },
        {
          code: 'general',
          message: 'raw hash mismatch',
          informational: false,
          detail: {
            kind: 'preset_asset_hash_mismatch',
            asset_id: 'initials/A.svg',
            role: 'drop_cap',
          },
        },
        {
          code: 'general',
          message: 'raw shadowed by book',
          informational: false,
          detail: {
            kind: 'preset_asset_shadowed_by_book',
            asset_id: 'ornaments/shadow.svg',
            role: 'scene_break',
          },
        },
        {
          code: 'general',
          message: 'raw missing font',
          informational: false,
          detail: { kind: 'preset_font_not_loaded', font_family: 'Cormorant Garamond' },
        },
        {
          code: 'general',
          message: 'raw newer version',
          informational: false,
          detail: { kind: 'preset_newer_version', schema_version: 3, supported_version: 1 },
        },
        {
          code: 'general',
          message: 'raw pdf skipped',
          informational: false,
          detail: { kind: 'preset_pdf_typography_skipped' },
        },
        {
          code: 'general',
          message: 'raw warnings omitted',
          informational: false,
          detail: { kind: 'preset_warnings_omitted', count: 4 },
        },
      ],
    };

    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      const i18n = createTranslator(locale, CATALOGS[locale]);
      const lines = localizePresetReportLines(applied, i18n);
      expect(lines).toHaveLength(7);
      for (const line of lines) {
        expect(line).not.toContain('warn.');
        expect(line).not.toContain('—');
      }
      const reportText = formatPresetReportText(applied, i18n);
      expect(reportText).toContain('Press Style');
      expect(reportText).toContain('ornaments/fleuron.svg');
      expect(reportText).toContain('ornaments/shadow.svg');
      expect(reportText).toContain('Cormorant Garamond');
    }
  });
});
