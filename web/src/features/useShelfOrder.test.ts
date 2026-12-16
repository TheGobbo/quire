import { describe, expect, it } from 'vitest';
import type { ShelfEntry } from '@/client/shelf';
import { orderShelf, parseOrder } from './useShelfOrder';

function book(id: string, savedAtUnix: number): ShelfEntry {
  return { id, title: 'Shared title', savedAtUnix, sizeBytes: 1, lockState: 'idle', checkpoints: [] };
}

const ids = (entries: ShelfEntry[]) => entries.map((entry) => entry.id);

describe('bookshelf presentation order', () => {
  it('uses the most recent edit and breaks ties deterministically without reordering recovery data', () => {
    const source = [book('b', 27), book('a', 27), book('d', 27.09), book('c', 27.02)];
    for (const entries of [source, [...source].reverse()]) {
      expect(ids(orderShelf(entries, parseOrder(null)))).toEqual(['d', 'c', 'a', 'b']);
    }
    expect(ids(source)).toEqual(['b', 'a', 'd', 'c']);
  });

  it('keeps the arranged books in place across edits and deletions, with new arrivals at the end', () => {
    const custom = parseOrder(JSON.stringify({ mode: 'custom', ids: ['d', 'removed', 'a', 'c'] }));
    for (const save of [0, 32, 99]) {
      const entries = [book('b', save), book('c', 31), book('a', save), book('d', 25)];
      expect(ids(orderShelf(entries, custom))).toEqual(['d', 'a', 'c', 'b']);
    }
  });

  it('falls back to recent for invalid preferences without hiding any books', () => {
    for (const raw of [null, 'bad json', 'null', '{}', '{"mode":"custom","ids":["b","b"]}', '{"mode":"custom","ids":[3]}']) {
      const preference = parseOrder(raw);
      expect(preference.mode).toBe('recent');
      expect(ids(orderShelf([book('b', 1), book('c', 2)], preference))).toEqual(['c', 'b']);
    }
  });
});
