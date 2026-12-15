import { describe, expect, it } from 'vitest';
import {
  pickIllustrationTargetNodeId,
  shortAssetName,
} from './assetNames';

describe('assetNames helpers', () => {
  it('formats shortAssetName for nested EPUB asset paths', () => {
    expect(shortAssetName('OEBPS/images/plate-03.png')).toBe('plate 03');
    expect(shortAssetName('OEBPS/ch2/01.jpg')).toBe('ch2 / 01');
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
