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
  const passage = text?.match(/^(["“])([^"”]+)(["”])( [^,]+),/u);
  if (!passage) return;
  const [, open, words, close, attribution] = passage;
  return { open, words, close, attribution };
}

/** The chapter already holds what a Smart Typography pass leaves, whenever that pass ran. */
export function quotesCurled(chapter: ChapterView | null): boolean {
  const quote = openingQuote(chapter);
  return quote?.open === '“' && quote.close === '”';
}

/** Only claim a change if the same passage went from straight to curly quotes. */
export function quoteExample(
  before: ChapterView | null,
  current: ChapterView | null,
  applied: boolean,
): QuoteExample | undefined {
  if (!before || current?.node_id !== before.node_id) return;
  const initial = openingQuote(before);
  const quote = openingQuote(current);
  if (!initial || !quote || initial.open + initial.close !== '""' || initial.words !== quote.words) return;
  return quote.open + quote.close === (applied ? '“”' : '""') ? quote : undefined;
}
