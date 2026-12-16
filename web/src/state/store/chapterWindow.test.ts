import { describe, expect, it, vi } from 'vitest';
import type { ChapterView } from '@/client/types';
import {
  containsBlock, extendChapter, findImageWindow, firstBlock, readChapterAt, readChapterBlocks, rereadChapter,
} from './chapterWindow';
import { createMockClient, makeChapter } from './testHarness';
import { displayedVersion } from './textWrites';

function chapter(total: number, start: number, limit: number, version = 1): ChapterView {
  const length = Math.min(limit, Math.max(0, total - start));
  return {
    ...makeChapter(1),
    total_blocks: total,
    state_version: version,
    blocks: Array.from({ length }, (_, i) => ({
      index: start + i, kind: 'paragraph', text: `Paragraph ${start + i} at version ${version}`,
    })),
  };
}

describe('a long chapter is addressed by absolute manuscript block', () => {
  it.each([0, 159, 299, 301, 2266, 499999])('opens and extends around %i without reading the whole prefix', async (index) => {
    const read = vi.fn(async (_: number, offset = 0, count = 80) => chapter(500000, offset, count));
    const client = createMockClient({ readChapter: read });
    const initial = await readChapterAt(client, 1, index);
    expect(containsBlock(initial, index)).toBe(true);
    expect(read.mock.calls.length).toBeLessThanOrEqual(2);
    if (index > 1000) expect(read.mock.calls[0][1]).toBeGreaterThan(index - 80);
    const previous = await extendChapter(client, initial, true);
    const more = await extendChapter(client, previous, false);
    const first = firstBlock(more);
    expect(first).toBe(Math.max(0, firstBlock(initial) - 80));
    expect(more).toEqual(chapter(500000, first, more.blocks.length));
    expect(await rereadChapter(client, 1, more)).toEqual(more);
    expect(await displayedVersion(client, more, [first, index])).toBe(1);
    if (first) expect(await displayedVersion(client, more, [first - 1])).toBeNull();
    expect(read.mock.calls.every(([, , count]) => count! <= 160)).toBe(true);
  });

  it('never mixes revisions or silently loses a removed tail', async () => {
    let revision = 0;
    const client = createMockClient({
      readChapter: async (_, offset = 0, count = 80) => chapter(600, offset, count, ++revision),
    });
    await expect(readChapterBlocks(client, 1, 250, 300)).rejects.toMatchObject({ code: 'stale_preview' });
    const removed = chapter(500000, 499920, 80);
    const tail = await rereadChapter(client, 1, removed);
    expect(firstBlock(tail)).toBe(520);
    expect(tail.blocks.at(-1)?.index).toBe(599);
  });

  it('follows chapter-only illustration references beyond the first two thousand blocks, stopping on a new selection', async () => {
    const client = createMockClient({
      readChapter: async (_, start = 0, count = 80) => {
        const part = chapter(10000, start, count);
        const image = part.blocks.find((b) => b.index === 9750);
        if (image) Object.assign(image, { kind: 'image', asset_id: 'leaf.png' });
        return part;
      },
    });
    const shown = await findImageWindow(client, 1, 'leaf.png', () => true);
    expect(shown?.index).toBe(9750);
    expect(shown?.chapter.blocks.length).toBeLessThanOrEqual(160);
    let picks = 0;
    expect(await findImageWindow(client, 1, 'leaf.png', () => ++picks < 3)).toBeUndefined();
    expect(picks).toBe(3);
  });
});
