import { describe, expect, it } from 'vitest';
import type { NodeSummary } from '@/client/types';
import { makeEpubReport } from './store/testHarness';
import {
  adjacentReadingNodeId,
  chapterLocation,
  collectLeafIds,
  collectLeafNodes,
  collectSiblingGroups,
  findAncestorIds,
  findNodeDisplayTitle,
  findNodeSummary,
  findParentId,
  isBareBookNumber,
  nodeDisplayTitle,
} from './structureTree';

it('locates a divider by its first printed descendant and a leaf beyond the loaded tree by book membership', () => {
  const structure = makeEpubReport();
  structure.tree = [node(10, 'Part', [node(1, 'Excluded'), node(2, 'Opening'), node(3, 'End')])];
  structure.tree_truncated = true;
  const [book] = structure.volumes;
  structure.volumes = [
    { ...book, volume_id: 1, node_ids: [20] },
    { ...book, volume_id: 2, node_ids: [2] },
    { ...book, volume_id: 3, node_ids: [3, 4] },
  ];
  expect(chapterLocation(structure, 10)).toMatchObject({ volumeId: 2, leafId: 2, container: true });
  expect(chapterLocation(structure, 1)).toMatchObject({ volumeId: null, leafId: 1 });
  expect(chapterLocation(structure, 4)).toMatchObject({ volumeId: 3, leafId: 4, container: false });
});

function node(id: number, title: string, children: NodeSummary[] = [], blockCount = 5): NodeSummary {
  return {
    id,
    kind: children.length > 0 ? 'part' : 'chapter',
    title,
    word_count: blockCount * 20,
    block_count: children.length > 0 ? 0 : blockCount,
    can_merge_with_previous: false,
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
    const structure = makeEpubReport({ tree: TREE, volumes: [] });
    expect(chapterLocation(structure, 2).leafId).toBe(3);
    expect(chapterLocation(structure, 4).leafId).toBe(5);
    expect(chapterLocation(structure, 7).leafId).toBe(7);
    expect(chapterLocation(structure, 42).summary).toBeNull();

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

  it('steps through one physical book in reading order, skipping excluded chapters and containers', () => {
    // Book 1 holds the Prologue and Chapter 2 (Chapter 1 is excluded); Book 2 holds the rest.
    const book1 = [1, 5];
    const book2 = [6, 7];
    const next = (ids: number[], id: number) => adjacentReadingNodeId(TREE, ids, id, 1);
    const prev = (ids: number[], id: number) => adjacentReadingNodeId(TREE, ids, id, -1);

    expect(next(book1, 1)).toBe(5);
    expect(prev(book1, 5)).toBe(1);
    // The ends of a physical book stop there, even when another book follows.
    expect(prev(book1, 1)).toBeNull();
    expect(next(book1, 5)).toBeNull();
    expect(prev(book2, 6)).toBeNull();
    expect(next(book2, 6)).toBe(7);
    // An excluded chapter or one from another book has no neighbours here.
    expect(next(book1, 3)).toBeNull();
    expect(next(book1, 6)).toBeNull();
    // A container's divider leads into its first chapter in the book and back to the one before.
    expect(next(book1, 2)).toBe(5);
    expect(prev(book1, 2)).toBe(1);
    expect(next(book1, 4)).toBe(5);
    expect(next(book2, 4)).toBe(6);
    expect(prev(book2, 4)).toBeNull();
    expect(next(book1, 42)).toBeNull();
    expect(next([], 1)).toBeNull();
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

  it('labels an untitled node with its numbered display title everywhere a title is shown', () => {
    expect(nodeDisplayTitle({ title: 'Prologue', display_title: 'Chapter 1' })).toBe('Prologue');
    expect(nodeDisplayTitle({ title: '  ', display_title: 'Chapter 3' })).toBe('Chapter 3');
    expect(nodeDisplayTitle({ title: '', display_title: null })).toBe('');
    expect(nodeDisplayTitle({ title: '' })).toBe('');

    const chapter: NodeSummary = { ...node(11, ''), display_title: 'Chapter 1' };
    const untitled: NodeSummary[] = [
      { ...node(10, '', [chapter]), display_title: 'Part 1' },
      node(12, 'Coda'),
    ];
    expect(findNodeDisplayTitle(untitled, 11)).toBe('Chapter 1');
    expect(findNodeDisplayTitle(untitled, 99)).toBeNull();
    expect(collectLeafNodes(untitled).map((l) => l.ancestors)).toEqual([['Part 1'], []]);
    expect(collectSiblingGroups(untitled).map((g) => g.label)).toEqual(['Top level', 'Part 1']);
  });
});
