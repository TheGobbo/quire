import { describe, expect, it } from 'vitest';
import { formatRelativeAge } from './index';

const NOW_MS = 1_800_000_000_000;
const ago = (seconds: number) => NOW_MS / 1000 - seconds;

describe('formatRelativeAge', () => {
  it('reads anything under a minute, and the future, as now', () => {
    expect(formatRelativeAge('en', ago(5), NOW_MS)).toBe('now');
    expect(formatRelativeAge('en', ago(-500), NOW_MS)).toBe('now');
  });

  it('picks the largest whole unit', () => {
    expect(formatRelativeAge('en', ago(4 * 60), NOW_MS)).toBe('4 minutes ago');
    expect(formatRelativeAge('en', ago(3 * 3600), NOW_MS)).toBe('3 hours ago');
    expect(formatRelativeAge('en', ago(86_400), NOW_MS)).toBe('yesterday');
    expect(formatRelativeAge('en', ago(3 * 86_400), NOW_MS)).toBe('3 days ago');
    expect(formatRelativeAge('en', ago(7 * 86_400), NOW_MS)).toBe('last week');
    expect(formatRelativeAge('en', ago(65 * 86_400), NOW_MS)).toBe('2 months ago');
    expect(formatRelativeAge('en', ago(400 * 86_400), NOW_MS)).toBe('last year');
  });

  it('follows the locale', () => {
    expect(formatRelativeAge('de', ago(3 * 86_400), NOW_MS)).toBe('vor 3 Tagen');
  });

  it('returns an empty string for a non-finite input', () => {
    expect(formatRelativeAge('en', Number.NaN, NOW_MS)).toBe('');
    expect(formatRelativeAge('en', Number.POSITIVE_INFINITY, NOW_MS)).toBe('');
  });
});
