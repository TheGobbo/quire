import { describe, expect, it } from 'vitest';
import type { ExportManuscriptFormat, ManuscriptExportReport } from '@/client/types';
import { testCatalogs } from '@/i18n/testCatalogs';
import {
  buildExportPayload,
  EXPORT_CHOICES,
  EXPORT_FORMATS,
  formatExportReportText,
  isChoiceAvailable,
  isManuscriptFormat,
  localizeExportReportLines,
  resolveEffectiveScope,
  type ExportManuscriptFormState,
} from './exportManuscriptModel';

const baseState: ExportManuscriptFormState<ExportManuscriptFormat> = {
  format: 'epub',
  scope: 'work',
  volumeId: 2,
  includeExcluded: true,
  bundleImages: true,
  includeSystemFonts: false,
  includeHiddenImages: true,
  includeBookLayout: true,
};

describe('Export Manuscript model', () => {
  it('offers the .quire file, the Reading PDF, then every manuscript format', () => {
    expect([...EXPORT_CHOICES]).toEqual(['quire', 'reading_pdf', ...EXPORT_FORMATS]);
    expect(EXPORT_CHOICES.filter(isManuscriptFormat)).toEqual([...EXPORT_FORMATS]);
  });

  it('leaves only the .quire file to an imported PDF and every choice to a manuscript', () => {
    expect(EXPORT_CHOICES.filter((c) => isChoiceAvailable(c, false))).toEqual(['quire']);
    expect(EXPORT_CHOICES.filter((c) => isChoiceAvailable(c, true))).toEqual([...EXPORT_CHOICES]);
  });

  it('forces volume scope for typst_bundle while honoring selected scope for manuscript formats', () => {
    expect(resolveEffectiveScope('typst_bundle', 'work')).toBe('volume');
    expect(resolveEffectiveScope('epub', 'work')).toBe('work');
    expect(resolveEffectiveScope('docx', 'volume')).toBe('volume');
  });

  it('builds minimal contract-clean ExportManuscriptInput per format', () => {
    expect(buildExportPayload(baseState)).toEqual({
      format: 'epub',
      scope: 'work',
      include_excluded: true,
      include_hidden_images: true,
    });

    expect(buildExportPayload({ ...baseState, format: 'docx', scope: 'volume' })).toEqual({
      format: 'docx',
      scope: 'volume',
      volume_id: 2,
      include_book_layout: true,
      include_hidden_images: true,
    });

    expect(buildExportPayload({ ...baseState, format: 'markdown', bundleImages: false })).toEqual({
      format: 'markdown',
      scope: 'work',
      include_excluded: true,
      bundle_images: false,
      include_hidden_images: true,
    });

    expect(buildExportPayload({ ...baseState, format: 'typst_bundle' })).toEqual({
      format: 'typst_bundle',
      scope: 'volume',
      volume_id: 2,
      include_system_fonts: false,
    });

    expect(
      buildExportPayload(
        { ...baseState, format: 'typst_bundle', includeSystemFonts: true },
        false,
      ),
    ).toEqual({
      format: 'typst_bundle',
      scope: 'volume',
      volume_id: 2,
      include_system_fonts: false,
    });
  });

  it('formats structured export reports in every shipped locale', () => {
    const report: ManuscriptExportReport = {
      format: 'docx',
      filename_ext: 'docx',
      mime_type: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      bytes: 4096,
      hidden_images_omitted: 2,
      warnings: [],
      structured_warnings: [
        {
          code: 'general',
          message: 'raw hidden',
          informational: false,
          detail: { kind: 'export_hidden_images_omitted', count: 2 },
        },
        {
          code: 'dropped_content',
          message: 'raw missing',
          informational: false,
          detail: { kind: 'export_image_omitted', asset_id: 'fig-missing.png' },
        },
        {
          code: 'general',
          message: 'raw webp',
          informational: true,
          detail: { kind: 'export_webp_transcoded_to_png', count: 1 },
        },
        {
          code: 'general',
          message: 'raw svg',
          informational: false,
          detail: { kind: 'docx_export_svg_compatibility', count: 1 },
        },
        {
          code: 'general',
          message: 'raw md flat',
          informational: false,
          detail: { kind: 'export_markdown_containers_flattened', count: 2 },
        },
        {
          code: 'general',
          message: 'raw md imgs',
          informational: false,
          detail: { kind: 'export_markdown_images_omitted', count: 3 },
        },
        {
          code: 'general',
          message: 'raw font license',
          informational: false,
          detail: {
            kind: 'typst_bundle_font_skipped',
            family: 'Locked Serif',
            reason: 'license_not_editable',
          },
        },
        {
          code: 'general',
          message: 'raw font system',
          informational: false,
          detail: {
            kind: 'typst_bundle_font_skipped',
            family: 'System Sans',
            reason: 'system_fonts_excluded',
          },
        },
        {
          code: 'general',
          message: 'raw font large',
          informational: false,
          detail: {
            kind: 'typst_bundle_font_skipped',
            family: 'Giant CJK',
            reason: 'too_large',
          },
        },
      ],
    };

    for (const { i18n } of testCatalogs) {
      const lines = localizeExportReportLines(report, i18n);
      expect(lines).toHaveLength(9);
      for (const line of lines) {
        expect(line).not.toContain('warn.');
        expect(line).not.toContain('—');
      }
      const copied = formatExportReportText('Proof Book', report, i18n);
      expect(copied).toContain('Proof Book');
      expect(copied).toContain('Locked Serif');
      expect(copied).toContain('fig-missing.png');
    }
  });
});
