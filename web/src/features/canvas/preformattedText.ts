import type { ReadableBlock, TextFormat } from '@/client/types';

/**
 * The format a preformatted block edits in. The core reads its plain text as the lines joined
 * with newlines and takes newlines back as line breaks, so a block of only text and line breaks
 * edits as plain text, with `<` and `&` shown as typed. A block with styled runs or notes edits
 * as markup, which keeps them, and so does a plain block once the writer picks a markup tool.
 */
export function preformattedEditFormat(
  block: Pick<ReadableBlock, 'inlines'>,
  picked: TextFormat | undefined,
): TextFormat {
  const plainKeepsAll =
    block.inlines != null &&
    block.inlines.every((inline) => inline.type === 'text' || inline.type === 'line_break');
  return plainKeepsAll && picked !== 'markup' ? 'plain' : 'markup';
}

/**
 * Editor text for a preformatted block in markup: its lines show as real newlines instead of
 * `<br/>` tags, so code keeps its shape while typing. The core takes newlines in submitted
 * markup back as line breaks. Text in canonical markup escapes `<`, so every `<br/>` in it is a
 * line-break tag and the mapping is lossless.
 */
export function preformattedEditorText(markup: string): string {
  return markup.split('<br/>').join('\n');
}
