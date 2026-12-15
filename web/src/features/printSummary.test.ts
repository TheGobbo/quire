import { describe, expect, it } from 'vitest';
import { createTranslator, defaultTranslator } from '@/i18n';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from '@/state/store/testFixtures';
import type { ExportPreflightState } from '@/state/store/types';
import { exportDetails, flipInstruction, printMm, printSize, trimClearanceLabels } from './printSummary';

describe('download details describe the requested file', () => {
  const plan = { ...BASE_SIGNATURE_PLAN, total_sheets: 7, sheets_per_sig: [4, 3] };
  const diagnostics = { total_pages: 27, signature_plan: plan };

  it('distinguishes reading order, imposed output, individual signatures and the ZIP', () => {
    const settings = makeTestVolumeSettings();
    const describeDownload = (request: ExportPreflightState) =>
      exportDetails(defaultTranslator, request, diagnostics, settings, 3).filter(Boolean).join(' · ');
    const reading = describeDownload({ kind: 'reading' });
    expect(reading).toContain('Reading PDF · Book 1 of 3 · 27 pp');
    expect(reading).not.toMatch(/sheet|flip/i);
    expect(describeDownload({ kind: 'imposed' })).toContain('Print Sheets PDF · Book 1 of 3 · 7 sheets');
    expect(describeDownload({ kind: 'imposed', delivery: { type: 'all_signatures_zip' } }))
      .toContain('All signatures (ZIP) · Book 1 of 3 · 7 sheets');
    for (const [index, sheets] of plan.sheets_per_sig.entries()) {
      const signatureIndex = index + 1;
      expect(describeDownload({ kind: 'imposed', delivery: { type: 'signature', signatureIndex } }))
        .toContain(`Signature ${signatureIndex} PDF · Book 1 of 3 · ${sheets} sheets`);
    }
  });

  it.each(['duplex', 'fronts_only', 'backs_only', 'manual_duplex'] as const)(
    'only a duplex export uses the two-sided proof instructions (%s)',
    (mode) => {
      const settings = makeTestVolumeSettings();
      for (const edge of ['long_edge', 'short_edge'] as const) {
        settings.imposition.flip_edge = edge;
        settings.imposition.duplex_mode = mode;
        settings.imposition.sheet_height_mm = 215.9;
        const description = exportDetails(defaultTranslator, { kind: 'imposed' }, diagnostics, settings, 1).filter(Boolean).join(' · ');
        const proof = flipInstruction(defaultTranslator.t, settings.imposition);
        expect(proof).toContain(edge === 'long_edge' ? 'long edge' : 'short edge');
        expect(description.includes(proof)).toBe(mode === 'duplex');
        expect(description).toContain('215.9\u00a0mm');
        expect(description).not.toContain('Book 1 of 1');
      }
    },
  );
});

describe.each(['en', 'de', 'es', 'fr', 'pt-BR'])('print measurements in %s', (locale) => {
  const i18n = createTranslator(locale, null);
  const { formatNumber } = i18n;

  it('identifies the printable dimensions at field precision and marks finer settings', () => {
    const { imposition, layout } = makeTestVolumeSettings();
    for (const width of [100, 148.004, 279.4, 300.998, 999.999, 1000]) {
      const height = 209.996;
      const size = `${formatNumber(width, 3)} × ${formatNumber(height, 3)} mm`.replaceAll(' ', '\u00a0');
      expect(printSize(i18n, { ...imposition, sheet_width_mm: width, sheet_height_mm: height })).toBe(size);
      expect(printSize(i18n, { ...layout, trim_width_mm: width, trim_height_mm: height })).toBe(size);
    }
    for (const sign of [-1, 1]) {
      for (const mm of [0.0004, 0.004, 1.235]) {
        expect(printMm(formatNumber, sign * mm)).toBe(formatNumber(sign * mm, 4));
      }
      expect(printMm(formatNumber, sign * 0.000018)).toBe(sign < 0 ? '<0' : '>0');
      expect(printMm(formatNumber, 297 + sign * 0.00004)).toBe('≈297');
    }
  });

  it('never labels a suppressed clearance as sufficient or a positive gap as zero', () => {
    const fine = trimClearanceLabels(formatNumber, {
      trim_clearance_mm: 1.23453, trim_min_margin_mm: 1.23454,
    });
    expect(fine.min).toBe(formatNumber(1.23454, 5));
    expect(fine.gap).toBe(`<${fine.min}`);
    for (const required of [0.5, 2.5, 12.34]) {
      for (const gap of [0, 0.0000003, 0.0004, 0.04, required - 0.04, required - 0.004, required - 0.0004]) {
        const labels = trimClearanceLabels(formatNumber, {
          trim_clearance_mm: gap, trim_min_margin_mm: required,
        });
        expect(labels.min).toBe(formatNumber(required, 3, 1));
        if (gap === 0) expect(labels.gap).toBe(formatNumber(0, 1, 1));
        else if (gap < 0.00005) expect(labels.gap).toBe(`<${formatNumber(0.0001, 4)}`);
        else if (required - gap < 0.0005) expect(labels.gap).toBe(`<${labels.min}`);
        else expect(labels.gap).toBe(formatNumber(gap, 4, 1));
      }
    }
  });
});
