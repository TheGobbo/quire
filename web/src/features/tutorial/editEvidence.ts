import type { ChapterView } from '@/client/types';
import { SAMPLE_MANIFEST } from './manifest';

export interface QuoteExample {
  open: string;
  words: string;
  close: string;
  attribution: string;
}

/** Only claim a change if the same passage went from straight to curly quotes. */
export function quoteExample(
  before: ChapterView | null,
  current: ChapterView | null,
  applied: boolean,
): QuoteExample | undefined {
  if (!before || current?.node_id !== before.node_id) return;
  const index = SAMPLE_MANIFEST.targets.markerBlock + 1;
  const paragraph = (chapter: ChapterView) =>
    chapter.blocks.find((b) => b.index === index && b.kind === 'paragraph')?.text;
  const initial = paragraph(before)?.match(/^"([^"]+)"/u);
  const passage = paragraph(current)?.match(/^(["“])([^"”]+)(["”])( [^,]+),/u);
  if (!initial || !passage || initial[1] !== passage[2]) return;
  const [, open, words, close, attribution] = passage;
  if (open + close !== (applied ? '“”' : '""')) return;
  return { open, words, close, attribution };
}
