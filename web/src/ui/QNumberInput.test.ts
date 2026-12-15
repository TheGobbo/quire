import { describe, expect, it } from 'vitest';
import {
  decimalsOfStep,
  displayMaxFractionDigits,
  isMaxOnStepGrid,
  parseTypedNumber,
} from './QNumberInput';

describe('parseTypedNumber', () => {
  it('preserves exact in-range values without step snapping', () => {
    expect(parseTypedNumber('41', { min: 0, max: 80 })).toBe(41);
    expect(parseTypedNumber('100', { min: 24, max: 1200, integer: true })).toBe(100);
    expect(parseTypedNumber('0.108', { min: 0.04, max: 0.4 })).toBe(0.108);
    expect(parseTypedNumber('0.107', { min: 0.04, max: 0.4 })).toBe(0.107);
    expect(parseTypedNumber('14.37', { min: 4, max: 60 })).toBe(14.37);
    expect(parseTypedNumber('.5', { min: 0, max: 5 })).toBe(0.5);
    expect(parseTypedNumber('5.', { min: 0, max: 10 })).toBe(5);
  });

  it('clamps out-of-range values to [min, max]', () => {
    expect(parseTypedNumber('999', { min: 0, max: 80 })).toBe(80);
    expect(parseTypedNumber('-5', { min: 0, max: 80 })).toBe(0);
    expect(parseTypedNumber('10', { min: 24, max: 1200, integer: true })).toBe(24);
    expect(parseTypedNumber('5000', { min: 24, max: 1200, integer: true })).toBe(1200);
    expect(parseTypedNumber('-30', { min: -25, max: 25 })).toBe(-25);
    expect(parseTypedNumber('30', { min: -25, max: 25 })).toBe(25);
  });

  it('rounds with Math.round only when integer is true', () => {
    expect(parseTypedNumber('100.4', { min: 24, max: 1200, integer: true })).toBe(100);
    expect(parseTypedNumber('100.6', { min: 24, max: 1200, integer: true })).toBe(101);
    expect(parseTypedNumber('100.4', { min: 24, max: 1200, integer: false })).toBe(100.4);
    expect(parseTypedNumber('41.5', { min: 0, max: 80 })).toBe(41.5);
  });

  it('rounds typed decimals to display precision so stored values match shown text', () => {
    expect(decimalsOfStep(1)).toBe(0);
    expect(decimalsOfStep(0.5)).toBe(1);
    expect(decimalsOfStep(0.005)).toBe(3);
    expect(decimalsOfStep(0.0001)).toBe(4);
    expect(displayMaxFractionDigits(1, false)).toBe(3);
    expect(displayMaxFractionDigits(0.005, false)).toBe(3);
    expect(displayMaxFractionDigits(0.005, false, 4)).toBe(4);
    expect(displayMaxFractionDigits(0.005, true, 4)).toBe(0);
    expect(displayMaxFractionDigits(0.0001, false)).toBe(4);
    expect(displayMaxFractionDigits(0.5, true)).toBe(0);

    // Extra precision past the displayed fraction digits rounds to match what is shown.
    expect(parseTypedNumber('0.1074', { min: 0.04, max: 0.4, maxFractionDigits: 3 })).toBe(0.107);
    expect(parseTypedNumber('0.1076', { min: 0.04, max: 0.4, maxFractionDigits: 3 })).toBe(0.108);
    expect(parseTypedNumber('148.3456', { min: 50, max: 500, maxFractionDigits: 3 })).toBe(148.346);
    // In-precision off-step values (such as US Letter 215.9 mm or caliper 0.107 mm) stay exact.
    expect(parseTypedNumber('215.9', { min: 50, max: 500, maxFractionDigits: 3 })).toBe(215.9);
    expect(parseTypedNumber('148.3', { min: 50, max: 500, maxFractionDigits: 3 })).toBe(148.3);
    expect(parseTypedNumber('0.107', { min: 0.04, max: 0.4, maxFractionDigits: 3 })).toBe(0.107);
    expect(Object.is(parseTypedNumber('-0.0001', { min: -5, max: 5, maxFractionDigits: 3 }), 0)).toBe(true);
  });

  it('preserves an exact re-entry, but still rounds edits and enforces the field bounds', () => {
    for (const locale of ['en', 'de', 'fr', 'es', 'pt-BR']) {
      for (const currentValue of [301.0011, 104.9976, -0.000018, 0.123456789]) {
        const opts = { locale, currentValue, min: -25, max: 1000, maxFractionDigits: 3 };
        const format = (digits: number) =>
          currentValue.toLocaleString(locale, { maximumFractionDigits: digits, useGrouping: false });
        expect(parseTypedNumber(format(12), opts)).toBe(currentValue);
        expect(parseTypedNumber(format(3), opts)).toBe(Number(currentValue.toFixed(3)) || 0);
        expect(parseTypedNumber('1.2346', opts)).toBe(1.235);
      }
    }
    expect(parseTypedNumber('1,200', { locale: 'en', currentValue: 1.2, max: 1200 })).toBe(1200);
    expect(parseTypedNumber('1.7', { currentValue: 1.7, integer: true })).toBe(2);
    expect(parseTypedNumber('1.2345', { currentValue: 1.2345, max: 1, maxFractionDigits: 3 })).toBe(1);
  });

  it('handles signs, unicode minus, full-width digits, and normalizes -0', () => {
    expect(parseTypedNumber('-3.75', { min: -25, max: 25 })).toBe(-3.75);
    expect(parseTypedNumber('\u22123.75', { min: -25, max: 25 })).toBe(-3.75);
    expect(parseTypedNumber('+12.25', { min: -25, max: 25 })).toBe(12.25);
    expect(parseTypedNumber('  41  ', { min: 0, max: 80 })).toBe(41);
    expect(parseTypedNumber('\uFF14\uFF11', { min: 0, max: 80 })).toBe(41);
    expect(Object.is(parseTypedNumber('-0', { min: -25, max: 25 }), 0)).toBe(true);
    expect(Object.is(parseTypedNumber('-0.0', { min: -25, max: 25 }), 0)).toBe(true);
  });

  it('parses decimal commas and grouping separators across locales', () => {
    expect(parseTypedNumber('0,108', { min: 0.04, max: 0.4, locale: 'pt-BR' })).toBe(0.108);
    expect(parseTypedNumber('0,108', { min: 0.04, max: 0.4 })).toBe(0.108);
    expect(parseTypedNumber('14,5', { min: 0, max: 80, locale: 'pt-BR' })).toBe(14.5);
    expect(parseTypedNumber('14,5', { min: 0, max: 80, locale: 'en' })).toBe(14.5);
    expect(parseTypedNumber(',75', { min: 0, max: 5, locale: 'pt-BR' })).toBe(0.75);

    expect(parseTypedNumber('1,200', { min: 24, max: 1200, integer: true, locale: 'en' })).toBe(1200);
    expect(parseTypedNumber('1,200.5', { locale: 'en' })).toBe(1200.5);
    expect(parseTypedNumber('1,000,000', { locale: 'en' })).toBe(1_000_000);

    expect(parseTypedNumber('1.200', { min: 24, max: 1200, integer: true, locale: 'pt-BR' })).toBe(1200);
    expect(parseTypedNumber('1.200,5', { locale: 'pt-BR' })).toBe(1200.5);
    expect(parseTypedNumber('1.000.000', { locale: 'pt-BR' })).toBe(1_000_000);
    expect(parseTypedNumber('1,200', { locale: 'pt-BR' })).toBe(1.2);
    expect(parseTypedNumber('0.108', { min: 0.04, max: 0.4, locale: 'pt-BR' })).toBe(0.108);
    expect(parseTypedNumber('1.250', { min: 0, max: 5, locale: 'pt-BR' })).toBe(1.25);

    expect(parseTypedNumber('1\u202F200,5', { locale: 'fr' })).toBe(1200.5);
    expect(parseTypedNumber('1.200,5', { locale: 'es' })).toBe(1200.5);
    expect(parseTypedNumber('0,108', { min: 0.04, max: 0.4, locale: 'es' })).toBe(0.108);
    expect(parseTypedNumber('1.200', { min: 24, max: 1200, integer: true, locale: 'es' })).toBe(1200);
    expect(parseTypedNumber('1.200,5', { locale: 'de' })).toBe(1200.5);
    expect(parseTypedNumber('0,108', { min: 0.04, max: 0.4, locale: 'de' })).toBe(0.108);
    expect(parseTypedNumber('1.200', { min: 24, max: 1200, integer: true, locale: 'de' })).toBe(1200);
    expect(parseTypedNumber("1'200.25", { locale: 'de-CH' })).toBe(1200.25);
  });

  it('accepts the only in-range decimal reading while preserving grouped and integer input', () => {
    for (const locale of ['en', 'de', 'es', 'fr', 'pt-BR']) {
      const other = locale === 'en' ? ',' : '.';
      const sheet = { min: 100, max: 1000, locale };
      for (const separator of ['.', ',']) {
        expect(parseTypedNumber(`297${separator}125`, sheet)).toBe(297.125);
        expect(parseTypedNumber(`100${separator}000`, sheet)).toBe(100);
      }
      expect(parseTypedNumber(`1${other}000`, sheet)).toBe(1000);
      const both = { min: 0, max: 1200, locale };
      expect(parseTypedNumber(`1${other}125`, both)).toBe(1125);
      expect(parseTypedNumber(`1${other}125`, { ...sheet, integer: true })).toBe(1000);
      expect(parseTypedNumber(`-12${other}875`, { ...both, min: -20 })).toBe(-12.875);
    }
  });

  it('rejects empty and malformed strings', () => {
    for (const bad of [
      '',
      '   ',
      '-',
      '+',
      '\u2212',
      '.',
      ',',
      'abc',
      '12px',
      '1.2.3',
      '1,2,3',
      '1,2.3',
      '1.2,3',
      '--5',
      '+-5',
      '5-',
      'Infinity',
      'NaN',
      '1e3',
    ]) {
      expect(parseTypedNumber(bad, { min: -100, max: 1000 }), `input: ${JSON.stringify(bad)}`).toBeNull();
    }
  });
});

describe('isMaxOnStepGrid', () => {
  it('detects when max lands on the min + k*step grid vs off-grid', () => {
    expect(isMaxOnStepGrid(0, 80, 2)).toBe(true);
    expect(isMaxOnStepGrid(4, 60, 0.5)).toBe(true);
    expect(isMaxOnStepGrid(0.04, 0.4, 0.005)).toBe(true);
    expect(isMaxOnStepGrid(-25, 25, 0.25)).toBe(true);
    expect(isMaxOnStepGrid(undefined, 100, 5)).toBe(true);
    // Split into Books target pages: min=24, max=1200, step=16 -> maxOnGrid is 1192 !== 1200.
    expect(isMaxOnStepGrid(24, 1200, 16)).toBe(false);
    expect(isMaxOnStepGrid(0, 15, 2)).toBe(false);
  });
});
