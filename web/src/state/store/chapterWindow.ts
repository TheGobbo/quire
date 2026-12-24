import { QuireError, type ChapterView, type QuireClient } from '@/client/types';
import { STUDIO_READ_CHAPTER_OPTS } from './helpers';

const PAGE = 80;
// Fetch two batches of editor blocks per round trip on a longer refresh.
const READ_SIZE = 2 * PAGE;

export function firstBlock(chapter: ChapterView): number {
  return chapter.blocks[0]?.index ?? 0;
}

/** Absolute, exclusive end. A window reached via a search or a page need not start at zero. */
export function blockEnd(chapter: ChapterView): number {
  return firstBlock(chapter) + chapter.blocks.length;
}

export function containsBlock(chapter: ChapterView, index: number): boolean {
  return index >= firstBlock(chapter) && index < blockEnd(chapter);
}

function sameRevision(a: ChapterView, b: ChapterView): boolean {
  return a.state_version === b.state_version && a.total_blocks === b.total_blocks;
}

/** A delayed refresh may update its own range, never replace a newer jump in the same chapter. */
export function sameWindow(a: ChapterView | null, b: ChapterView | null): boolean {
  return a === b || Boolean(a && b && a.node_id === b.node_id &&
    firstBlock(a) === firstBlock(b) && blockEnd(a) === blockEnd(b));
}

/** Refresh a contiguous window. A deletion between reads can otherwise skip a paragraph. */
export async function readChapterBlocks(
  client: QuireClient,
  nodeId: number,
  count: number,
  start = 0,
  includeNeighbors = true,
): Promise<ChapterView> {
  const read = async (offset: number, limit: number, neighbors = includeNeighbors) => {
    const chapter = await client.readChapter(nodeId, offset, Math.min(READ_SIZE, limit), {
      ...STUDIO_READ_CHAPTER_OPTS, includeNeighbors: neighbors,
    });
    if (!chapter) throw new QuireError('Missing chapter reply', 'invalid_response');
    return chapter;
  };
  for (let attempt = 0; attempt < 2; attempt++) {
    let window = await read(start, count);
    // Undo or deletion may have removed the entire tail of a chapter.
    if (start > 0 && start >= window.total_blocks) {
      start = Math.max(0, window.total_blocks - count);
      window = await read(start, count);
    }
    const blocks = [...window.blocks];
    const needed = Math.min(count, window.total_blocks - start);
    while (blocks.length < needed) {
      const next = await read(start + blocks.length, needed - blocks.length, false);
      if (!sameRevision(window, next) || !next.blocks.length) break;
      blocks.push(...next.blocks);
    }
    if (blocks.length >= needed) return { ...window, blocks };
  }
  throw new QuireError('Chapter changed while reading', 'stale_preview');
}

/** Keep the familiar continuous start for nearby results. Distant links need just one window. */
export function readChapterAt(client: QuireClient, nodeId: number, index: number) {
  const end = Math.max(PAGE, index + 20);
  return end <= 2 * READ_SIZE
    ? readChapterBlocks(client, nodeId, end)
    : readChapterBlocks(client, nodeId, PAGE, index - PAGE / 2);
}

export function rereadChapter(client: QuireClient, nodeId: number, current?: ChapterView | null, includeNeighbors = true) {
  if (!current || current.node_id !== nodeId) return readChapterBlocks(client, nodeId, PAGE, 0, includeNeighbors);
  return readChapterBlocks(client, nodeId, Math.max(PAGE, current.blocks.length), firstBlock(current), includeNeighbors);
}

/** Older image reports name the chapter alone. Scan it without retaining every prior block. */
export async function findImageWindow(
  client: QuireClient, nodeId: number, assetId: string, isCurrent: () => boolean,
) {
  const first = await readChapterBlocks(client, nodeId, READ_SIZE);
  let chapter = first;
  while (isCurrent()) {
    const match = chapter.blocks.find((b) => b.kind === 'image' && b.asset_id?.trim() === assetId);
    if (match) return { chapter: { ...first, blocks: chapter.blocks }, index: match.index };
    const start = blockEnd(chapter);
    if (!chapter.blocks.length || start >= first.total_blocks) return { chapter: first };
    chapter = await readChapterBlocks(client, nodeId, READ_SIZE, start, false);
    if (!sameRevision(first, chapter) || firstBlock(chapter) !== start) {
      throw new QuireError('Chapter changed while reading', 'stale_preview');
    }
  }
}

/** Only explicit requests for earlier/later blocks extend the displayed range. */
export async function extendChapter(client: QuireClient, current: ChapterView, earlier: boolean) {
  const start = firstBlock(current);
  const end = blockEnd(current);
  const newStart = earlier ? Math.max(0, start - PAGE) : start;
  const newEnd = earlier ? end : Math.min(current.total_blocks, end + PAGE);
  if (newStart === start && newEnd === end) return current;
  const offset = earlier ? newStart : end;
  const count = earlier ? start - newStart : newEnd - end;
  const chunk = await client.readChapter(current.node_id, offset, count, { ...STUDIO_READ_CHAPTER_OPTS, includeNeighbors: false });
  if (!sameRevision(current, chunk) || chunk.blocks.length !== count) {
    return readChapterBlocks(client, current.node_id, newEnd - newStart, newStart);
  }
  return {
    ...current,
    blocks: earlier ? [...chunk.blocks, ...current.blocks] : [...current.blocks, ...chunk.blocks],
  };
}
