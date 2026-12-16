import type { ChapterOverride, VolumeEstimate } from '@/client/types';

export function overrideScope(
  books: readonly Pick<VolumeEstimate, 'volume_id' | 'node_ids'>[],
  volumeId: number,
  overrides: Readonly<Record<string, ChapterOverride>>,
) {
  // Core expands groups to printed leaves even outside the loaded tree window.
  // A split can leave a saved copy behind in the book that used to print a leaf.
  const owner = new Map<number, { book: number; position: number }>();
  for (const book of books) {
    book.node_ids?.forEach((id, index) => owner.set(id, { book: book.volume_id, position: index + 1 }));
  }
  const entries = Object.entries(overrides).map(([id, override]) => {
    const nodeId = Number(id);
    return { nodeId, override, printedBy: owner.get(nodeId)?.book };
  });
  const printed = entries.filter((row) => row.printedBy === volumeId);
  const retained = entries.filter((row) => row.printedBy !== volumeId);
  return {
    owner,
    printedCount: printed.length,
    entries: [...printed, ...retained],
    multipleBooks: books.length > 1,
  };
}
