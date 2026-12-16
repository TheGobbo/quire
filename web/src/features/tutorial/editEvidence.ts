import type { ChapterView } from '@/client/types';
import { SAMPLE_MANIFEST } from './manifest';

export interface QuoteExample {
  open: string;
  words: string;
  close: string;
  attribution: string;
}

/** The quotation that opens the paragraph after the marked one. */
function openingQuote(chapter: ChapterView | null): QuoteExample | undefined {
  const index = SAMPLE_MANIFEST.targets.markerBlock + 1;
  const text = chapter?.blocks.find((b) => b.index === index && b.kind === 'paragraph')?.text;
  const passage = text?.match(/^(\p{Quotation_Mark})(.+?)(\p{Quotation_Mark})( [^,]+),/u);
  if (!passage) return;
  const [, open, words, close, attribution] = passage;
  return { open, words, close, attribution };
}

// Read the marks the book actually uses. The engine chooses the pair for the book's language.
function typographic(quote: QuoteExample): boolean {
  return quote.open !== '"' && quote.close !== '"' && quote.open !== quote.close;
}

export function hasTypographicQuotes(chapter: ChapterView | null): boolean {
  const quote = openingQuote(chapter);
  return !!quote && typographic(quote);
}

/** Only claim a change if the same passage went from straight to typographic quotes. */
export function quoteExample(
  before: ChapterView | null,
  current: ChapterView | null,
  applied: boolean,
): QuoteExample | undefined {
  if (!before || current?.node_id !== before.node_id) return;
  const initial = openingQuote(before);
  const quote = openingQuote(current);
  if (!initial || !quote || initial.open + initial.close !== '""' || initial.words.trim() !== quote.words.trim()) return;
  const matches = applied ? typographic(quote) : quote.open + quote.close === '""';
  return matches ? quote : undefined;
}
