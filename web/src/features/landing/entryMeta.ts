import type { ShelfEntry } from '@/client/shelf';
import type { Translate } from '@/i18n';

/** The one size fact a shelf entry offers: PDF pages, else the word count, else nothing. */
export function entryFact(
  entry: ShelfEntry,
  t: Translate,
  formatNumber: (value: number, maxFractionDigits?: number) => string,
): string | null {
  if (entry.pageCount != null) return t('bookshelf.pdfPages', { pages: entry.pageCount });
  if (entry.totalWords) {
    return t('bookshelf.wordCount', { words: formatNumber(entry.totalWords, 0) });
  }
  return null;
}

/** Joins the parts that exist with the middle dot used across the landing's meta lines. */
export function joinMeta(parts: ReadonlyArray<string | null | undefined>): string {
  return parts.filter(Boolean).join(' · ');
}
