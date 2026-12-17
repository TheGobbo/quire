import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { noticeReadMs, READ_BASE_MS, readingLetters } from './readingTime';

const TONES = ['ok', 'neutral', 'warn', 'danger'] as const;

describe('reading time for timed text', () => {
  it('never shortens as the text grows, never drops under its base, and stops growing at a cap', () => {
    for (const tone of TONES) {
      const base = noticeReadMs(tone, 0);
      expect(base).toBeGreaterThanOrEqual(READ_BASE_MS);
      let previous = base;
      for (let letters = 1; letters <= 1000; letters += 1) {
        const ms = noticeReadMs(tone, letters);
        expect(ms, `${tone} at ${letters} letters`).toBeGreaterThanOrEqual(previous);
        previous = ms;
      }
      expect(noticeReadMs(tone, 1000)).toBe(noticeReadMs(tone, 100_000));
      expect(noticeReadMs(tone, 1000)).toBeGreaterThan(base);
    }
  });

  it('gives a warning or an error at least as long as a message of the same length', () => {
    for (let letters = 0; letters <= 1000; letters += 1) {
      for (const urgent of ['warn', 'danger'] as const) {
        expect(noticeReadMs(urgent, letters)).toBeGreaterThan(noticeReadMs('ok', letters));
      }
      expect(noticeReadMs('neutral', letters)).toBe(noticeReadMs('ok', letters));
    }
  });

  it('counts the letters of every shown text and skips white space', () => {
    expect(readingLetters('Saved.')).toBe(6);
    expect(readingLetters(' Book  saved ', undefined, 'A5')).toBe(11);
    expect(readingLetters('Livro salvo · Página 3')).toBe(18);
  });

  it('keeps marks on the page and on rows for the base reading time', () => {
    const tokens = readFileSync(new URL('../styles/tokens.css', import.meta.url), 'utf8');
    const mark = /--q-read-mark:\s*([\d.]+)(ms|s);/.exec(tokens);
    expect(mark).not.toBeNull();
    expect(Number(mark![1]) * (mark![2] === 's' ? 1000 : 1)).toBe(READ_BASE_MS);
  });
});
