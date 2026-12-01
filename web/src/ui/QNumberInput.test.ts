import { describe, expect, it } from 'vitest';
import { parseTypedNumber } from './QNumberInput';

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
    expect(parseTypedNumber("1'200.25", { locale: 'de-CH' })).toBe(1200.25);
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
