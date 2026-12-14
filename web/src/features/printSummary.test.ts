import { describe, expect, it } from 'vitest';
import { defaultTranslator } from '@/i18n';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from '@/state/store/testFixtures';
import type { ExportPreflightState } from '@/state/store/types';
import { exportDetails, flipInstruction } from './printSummary';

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
