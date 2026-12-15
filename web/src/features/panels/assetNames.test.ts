import { describe, expect, it } from 'vitest';
import {
  assetLabels,
  pickIllustrationTargetNodeId,
  shortAssetName,
} from './assetNames';

describe('assetNames helpers', () => {
  it('formats shortAssetName for nested EPUB asset paths', () => {
    expect(shortAssetName('OEBPS/images/plate-03.png')).toBe('plate 03');
    expect(shortAssetName('OEBPS/ch2/01.jpg')).toBe('ch2 / 01');
  });

  it('keeps readable names unless distinct files would share a label', () => {
    const items = [
      { asset_id: 'a.png', export_name: 'chart-2.png' },
      { asset_id: 'b.png', export_name: 'chart_2.png' },
      { asset_id: 'draft.webp', export_name: 'Chart-2.webp' },
      { asset_id: 'unique', export_name: 'book-map.jpg' },
      { asset_id: 'library/front-leaf' }, { asset_id: 'library/front_leaf' },
    ];
    for (const order of [items, [...items].reverse()]) {
      const names = assetLabels(order);
      expect([...names.values()].sort()).toEqual([
        'chart-2.png', 'chart_2.png', 'Chart-2.webp', 'book map', 'library/front-leaf', 'library/front_leaf',
      ].sort());
    }
  });

  it('prefers an illustration reference inside the active volume before falling back', () => {
    expect(
      pickIllustrationTargetNodeId(
        { used_in_node_ids: [2, 5, 8], node_id: null },
        new Set([4, 5, 6]),
      ),
    ).toBe(5);
    expect(
      pickIllustrationTargetNodeId(
        { used_in_node_ids: [2, 5], node_id: null },
        new Set([10, 11]),
      ),
    ).toBe(2);
    expect(
      pickIllustrationTargetNodeId({ used_in_node_ids: [], node_id: 9 }, new Set([1, 2])),
    ).toBe(9);
    expect(
      pickIllustrationTargetNodeId({ used_in_node_ids: [], node_id: null }, new Set([1, 2])),
    ).toBeNull();
  });
});
