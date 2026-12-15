import { describe, expect, it } from 'vitest';
import { overrideScope } from './overrideScope';

describe('chapter override ownership', () => {
  it('counts only printed leaves and keeps every saved copy reachable after a split or exclusion', () => {
    const ids = [19, 4, 88, 2];
    const overrides = Object.fromEntries(ids.map((id, i) => [
      id, { leading_delta_pt: i, tracking_em: 0.01 },
    ]));
    for (let split = 0; split < ids.length; split += 1) {
      const books = [
        { volume_id: 1, node_ids: ids.slice(0, split) },
        { volume_id: 2, node_ids: ids.slice(split + 1) },
      ];
      for (const book of books) {
        const scope = overrideScope(books, book.volume_id, overrides);
        expect(scope.printedCount).toBe(book.node_ids.length);
        expect(scope.entries).toHaveLength(ids.length);
        expect(scope.owner.has(ids[split]!)).toBe(false);
        for (const [i, id] of book.node_ids.entries()) {
          expect(scope.owner.get(id)).toEqual({ book: book.volume_id, position: i + 1 });
        }
        for (const [i, row] of scope.entries.entries()) {
          expect(row.override).toBe(overrides[row.nodeId]);
          expect(row.printedBy).toBe(books.find((b) => b.node_ids.includes(row.nodeId))?.volume_id);
          expect(i < scope.printedCount).toBe(book.node_ids.includes(row.nodeId));
        }
      }
    }
  });
});
