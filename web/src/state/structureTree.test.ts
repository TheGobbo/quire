import { describe, expect, it } from 'vitest';
import type { NodeSummary } from '@/client/types';
import {
  collectLeafIds,
  collectLeafNodes,
  collectSiblingGroups,
  findAncestorIds,
  findNodeSummary,
  findParentId,
  firstLeafIdOf,
  isBareBookNumber,
} from './structureTree';

function node(id: number, title: string, children: NodeSummary[] = [], blockCount = 5): NodeSummary {
  return {
    id,
    kind: children.length > 0 ? 'part' : 'chapter',
    title,
    word_count: blockCount * 20,
    block_count: children.length > 0 ? 0 : blockCount,
    children,
  };
}

const TREE: NodeSummary[] = [
  node(1, 'Prologue'),
  node(2, 'Part I', [
    node(3, 'Chapter 1'),
    node(4, 'Sub-part', [node(5, 'Chapter 2'), node(6, 'Chapter 3')]),
  ]),
  node(7, 'Epilogue'),
];

describe('structureTree', () => {
  it('finds nodes, parents, and ancestor trails depth-first', () => {
    expect(findNodeSummary(TREE, 5)?.title).toBe('Chapter 2');
    expect(findNodeSummary(TREE, 999)).toBeNull();
    expect(findNodeSummary(TREE, null)).toBeNull();

    expect(findParentId(TREE, 1)).toBeNull();
    expect(findParentId(TREE, 3)).toBe(2);
    expect(findParentId(TREE, 5)).toBe(4);
    expect(findAncestorIds(TREE, 5)).toEqual([2, 4]);
    expect(findAncestorIds(TREE, 1)).toEqual([]);
  });

  it('collects leaves, breadcrumbs, first leaf, and sibling groups in reading order', () => {
    expect(collectLeafIds(TREE)).toEqual([1, 3, 5, 6, 7]);
    expect(firstLeafIdOf(TREE, 2)).toBe(3);
    expect(firstLeafIdOf(TREE, 4)).toBe(5);
    expect(firstLeafIdOf(TREE, 7)).toBe(7);
    expect(firstLeafIdOf(TREE, 42)).toBeNull();

    const leaves = collectLeafNodes(TREE);
    expect(leaves.map((l) => [l.node.id, l.ancestors])).toEqual([
      [1, []],
      [3, ['Part I']],
      [5, ['Part I', 'Sub-part']],
      [6, ['Part I', 'Sub-part']],
      [7, []],
    ]);

    const groups = collectSiblingGroups(TREE);
    expect(groups.map((g) => [g.parentId, g.label, g.children.map((c) => c.id)])).toEqual([
      [null, 'Top level', [1, 2, 7]],
      [2, 'Part I', [3, 4]],
      [4, 'Part I › Sub-part', [5, 6]],
    ]);
  });

  it('detects bare numbered book/volume subtitles', () => {
    expect(isBareBookNumber('Book 2')).toBe(true);
    expect(isBareBookNumber('Vol. 3')).toBe(true);
    expect(isBareBookNumber('Volume 10')).toBe(true);
    expect(isBareBookNumber('Part 1')).toBe(true);
    expect(isBareBookNumber('Book 2: The Return')).toBe(false);
    expect(isBareBookNumber('')).toBe(false);
    expect(isBareBookNumber(null)).toBe(false);
  });
});
