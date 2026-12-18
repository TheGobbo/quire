import { describe, expect, it } from 'vitest';
import { createTranslator, defaultTranslator } from '@/i18n';
import { testCatalogs } from '@/i18n/testCatalogs';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from '@/state/store/testFixtures';
import type { ExportPreflightState } from '@/state/store/types';
import {
  exportFileLine, pageFit, pageFitLine, printMm, printPaper, printPrinter, printSides, printSize, trimClearanceLabels,
} from './printSummary';

/** `text` with the spaces inside each ` · ` part made non-breaking, as the summary prints it. */
const nbsp = (text: string) => text.split(' · ').map((part) => part.replaceAll(' ', '\u00a0')).join(' · ');

describe('the check before a download names the requested file and the print choices', () => {
  const plan = { ...BASE_SIGNATURE_PLAN, total_sheets: 7, sheets_per_sig: [4, 3] };
  const diagnostics = { total_pages: 27, signature_plan: plan };

  it('distinguishes reading order, imposed output, individual signatures and the ZIP', () => {
    const settings = makeTestVolumeSettings();
    const line = (request: ExportPreflightState, volumes = 3) =>
      exportFileLine(defaultTranslator, request, diagnostics, settings, volumes);
    expect(line({ kind: 'reading' })).toBe('Reading PDF, Book 1 of 3, 27 pp');
    expect(line({ kind: 'imposed' })).toBe('Print Sheets PDF, Book 1 of 3, 7 sheets');
    expect(line({ kind: 'imposed' }, 1)).toBe('Print Sheets PDF, 7 sheets');
    expect(line({ kind: 'imposed', delivery: { type: 'all_signatures_zip' } }))
      .toBe('All signatures (ZIP), Book 1 of 3, 7 sheets');
    for (const [index, sheets] of plan.sheets_per_sig.entries()) {
      const signatureIndex = index + 1;
      expect(line({ kind: 'imposed', delivery: { type: 'signature', signatureIndex } }))
        .toBe(`Signature ${signatureIndex} PDF, Book 1 of 3, ${sheets} sheets`);
    }
  });

  it('gives every printer pass and flip edge its own words', () => {
    const { imposition } = makeTestVolumeSettings();
    const said = new Set<string>();
    for (const duplex_mode of ['duplex', 'fronts_only', 'backs_only', 'manual_duplex'] as const) {
      for (const flip_edge of ['long_edge', 'short_edge'] as const) {
        said.add(printSides(defaultTranslator.t, { ...imposition, duplex_mode, flip_edge }));
      }
    }
    // Fronts only and Backs only print one side, so the flip edge does not change them.
    expect(said.size).toBe(6);
    expect(printSides(defaultTranslator.t, { duplex_mode: 'duplex', flip_edge: 'short_edge' }))
      .toBe('Both sides, flip on short edge');
  });

  it('names a known sheet with its turn and shows only the measurements of a custom one', () => {
    const { imposition } = makeTestVolumeSettings();
    expect(printPaper(defaultTranslator, imposition)).toBe('A4 landscape (297\u00a0×\u00a0210\u00a0mm)');
    expect(printPaper(defaultTranslator, { ...imposition, sheet_width_mm: 210, sheet_height_mm: 297 }))
      .toBe('A4 portrait (210\u00a0×\u00a0297\u00a0mm)');
    expect(printPaper(defaultTranslator, { ...imposition, sheet_width_mm: 300, sheet_height_mm: 200 }))
      .toBe('300\u00a0×\u00a0200\u00a0mm');
  });

  it('reads the printer offsets with their signs, X before Y, Paper middle before Back', () => {
    const { imposition } = makeTestVolumeSettings();
    const offsets = { print_offset_x_mm: 0, print_offset_y_mm: 1, back_offset_x_mm: 0.5, back_offset_y_mm: -0.25 };
    expect(printPrinter(defaultTranslator, { ...imposition, ...offsets }))
      .toBe(nbsp('Paper middle 0 / +1.0 mm · Back +0.5 / \u22120.25 mm'));
    expect(printPrinter(defaultTranslator, imposition)).toBe(nbsp('Paper middle 0 / 0 mm · Back 0 / 0 mm'));
  });

  it('keeps Paper middle and Back each whole, so a narrow line wraps only between them', () => {
    const { imposition } = makeTestVolumeSettings();
    const offsets = { print_offset_x_mm: 0, print_offset_y_mm: 1, back_offset_x_mm: 0.5, back_offset_y_mm: -0.3 };
    for (const { locale, i18n } of testCatalogs) {
      const parts = printPrinter(i18n, { ...imposition, ...offsets }).split(' · ');
      expect(parts, locale).toHaveLength(2);
      for (const part of parts) expect(part, `${locale}: ${part}`).not.toMatch(/[ \t\n]/);
    }
  });

  it('reads an offset too small to show as 0, with no sign', () => {
    const { imposition } = makeTestVolumeSettings();
    const tiny = { print_offset_x_mm: 0.00001, print_offset_y_mm: -0.00001, back_offset_x_mm: 0, back_offset_y_mm: 0 };
    expect(printPrinter(defaultTranslator, { ...imposition, ...tiny })).toBe(nbsp('Paper middle 0 / 0 mm · Back 0 / 0 mm'));
  });
});

describe('the fit line says how the pages land on the sheet at the core scale', () => {
  const { imposition } = makeTestVolumeSettings();
  const line = (page_scale: number, scaling_mode: 'original' | 'fit', sheet = imposition) =>
    pageFitLine(defaultTranslator, { ...sheet, scaling_mode }, { page_scale });

  it('says the pages fit, or the scale they print at, on the named sheet and fold', () => {
    expect(line(1, 'original')).toEqual({
      text: 'Your pages fit on A4 folded once.', tone: 'muted', testId: 'page-fit-line',
    });
    expect(line(0.946, 'original')).toMatchObject({
      text: 'Your pages print at 94% on A4 folded once.', tone: 'warn',
    });
    expect(line(1, 'original', { ...imposition, sheet_width_mm: 300, sheet_height_mm: 200, format: 'quarto' }).text)
      .toBe('Your pages fit on 300\u00a0×\u00a0200\u00a0mm folded twice.');
  });

  it('warns only when Original scaling shrinks the pages, and Fit states the real scale either way', () => {
    expect(line(0.946, 'fit')).toMatchObject({ text: expect.stringContaining('94%'), tone: 'muted' });
    expect(line(1.124, 'fit')).toMatchObject({ text: expect.stringContaining('112%'), tone: 'muted' });
    expect(line(1.004, 'fit').text).toContain('fit on');
  });

  it('never calls a shrunk page full size, nor a page at full size shrunk', () => {
    for (const scale of [0.2, 0.5, 0.94, 0.99, 0.999, 0.99999]) {
      for (const mode of ['original', 'fit'] as const) {
        const fit = pageFit(scale, mode);
        expect(fit.percent, `${scale}`).not.toBeNull();
        expect(fit.percent!, `${scale}`).toBeLessThan(100);
        expect(fit.shrunk).toBe(mode === 'original');
      }
    }
    expect(pageFit(1, 'original')).toEqual({ percent: null, shrunk: false });
  });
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
