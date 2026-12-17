import type { ToastNotice } from './QPrimitives';

/**
 * How long timed text stays on screen, so a reader can finish it.
 *
 * Calibration: each letter takes 50 ms, 20 letters a second, about the 240 words a minute of
 * ordinary silent reading. The base adds the time to notice the text and to find it again after a
 * glance away, so the first 40 letters cost nothing extra. Every locale gets its time from the
 * same rule, so a longer translation stays longer. Marks on the page and on Inspector rows stay for `--q-read-mark` in `styles/tokens.css`, which equals `READ_BASE_MS`.
 */

/** Time to notice a message and read its first `READ_FREE_LETTERS` letters. */
export const READ_BASE_MS = 5000;
/** Warnings and errors start higher: the reader may also have to act on them. */
const READ_WARN_BASE_MS = 7000;
const READ_FREE_LETTERS = 40;
export const READ_MS_PER_LETTER = 50;
/** A message never waits longer than this. A longer read belongs in a place that stays. */
const READ_MAX_MS = 10000;

/** Letters a reader reads: every character except white space. */
export function readingLetters(...texts: readonly (string | null | undefined)[]): number {
  let count = 0;
  for (const text of texts) {
    for (const ch of text ?? '') if (!/\s/u.test(ch)) count += 1;
  }
  return count;
}

/**
 * How long a toast with `letters` letters stays. A warning keeps its lead over a message of the
 * same length at every length, so its cap is `READ_MAX_MS` plus that lead: the time grows with
 * the text until the cap, and a long warning never ends sooner than a message as long.
 */
export function noticeReadMs(tone: ToastNotice['tone'], letters: number): number {
  const lead = tone === 'warn' || tone === 'danger' ? READ_WARN_BASE_MS - READ_BASE_MS : 0;
  const extra = Math.max(0, letters - READ_FREE_LETTERS) * READ_MS_PER_LETTER;
  return Math.min(READ_BASE_MS + extra, READ_MAX_MS) + lead;
}
