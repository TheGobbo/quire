import { describe, expect, it } from 'vitest';
import type { PresetApplied } from '@/client/types';
import { testCatalogs } from '@/i18n/testCatalogs';
import {
  buildApplyPresetOptions,
  buildExportPresetArgs,
  formatPresetReportText,
  localizePresetReportLines,
} from './PresetBody';
import { exportTextDiffers } from './PresetDialog';

describe('PresetBody helpers', () => {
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

  it('formats all preset warnings without raw keys or em-dashes in every locale', () => {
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

    for (const { i18n } of testCatalogs) {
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
