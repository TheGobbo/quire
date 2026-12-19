import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import { creepMmText } from './ImposeCreepFigures';
import { formatDimMm } from './imposeDiagramGeometry';
import { snapCreepMm } from './imposeFigureModel';

describe('imposition figure numbers', () => {
  it("snaps creep to the field's 0.001 mm and rounds both pages of a bifolium alike", () => {
    expect(snapCreepMm(0.105 * 3)).toBe(0.315);
    expect(snapCreepMm(0.6)).toBe(0.6);
    expect(snapCreepMm(0.0857142857)).toBe(0.086);
    expect(snapCreepMm(0)).toBe(0);
    expect(snapCreepMm(-0.0857142857)).toBe(-0.086);
    expect(snapCreepMm(0.5249999999999999)).toBe(snapCreepMm(0.5250000000000001));
    expect(snapCreepMm(0.1575 - 1e-15)).toBe(0.158);
    expect(snapCreepMm(0.1575 + 1e-15)).toBe(0.158);
  });

  it.each(['en', 'de', 'fr', 'pt-BR', 'es'])('keeps print dimensions readable at field precision in %s', (locale) => {
    const { formatNumber } = createTranslator(locale, null);
    for (const mm of [0, 0.0004, 0.001, 0.004, 0.105, 0.5, 2]) {
      const expected = formatNumber(mm, 4, 2);
      expect(creepMmText(formatNumber, mm)).toBe(expected);
      expect(formatDimMm(mm, 'mm', formatNumber, 2)).toBe(`${expected} mm`);
      expect(formatDimMm(-mm, 'mm', formatNumber, 2)).toBe(`${formatNumber(-mm, 4, 2)} mm`);
    }
    for (const size of [0.0004, 0.012, 210, 297.123]) {
      expect(formatDimMm(size, 'mm', formatNumber)).toBe(`${formatNumber(size, 4)} mm`);
    }
  });
});
