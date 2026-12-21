import { expect, it } from 'vitest';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import { makeEpubReport } from '@/state/store/testHarness';
import { chapterLocation } from '@/state/structureTree';
import { filterRows, organizeRows, selectedSections } from './organizeModel';

function groupedBook() {
  const { tree: [first, second], volumes: [book] } = makeEpubReport();
  const blank = { ...second, id: 3, title: '', display_title: 'Chapter 3' };
  return makeEpubReport({
    tree: [
      { ...first, kind: 'part', id: 5, title: 'Spring', block_count: 0, children: [first, second, blank] },
      { ...first, id: 4, title: 'Summer' },
    ],
    volumes: [book, { ...book, volume_id: 2, node_ids: [4] }],
  });
}

it('places a book heading before the first visible section and searches derived titles', () => {
  const report = groupedBook();
  const { rows, counts } = organizeRows(report, []);
  expect(counts.excluded).toBe(1);
  expect(filterRows(rows, 'all', '', true).map((item) =>
    'header' in item ? `book ${item.header.volume_id}` : item.node.id,
  )).toEqual(['book 1', 5, 1, 2, 3, 'book 2', 4]);
  expect(filterRows(rows, 'excluded', '  CHAPTER 3 ', true)).toMatchObject([{ ...rows[3], breadcrumb: 'Spring ›', rails: [] }]);
  expect(filterRows(rows, 'all', 'summer', true)).toMatchObject([{ header: report.volumes[1] }, rows[4]]);
});

it('counts affected chapters once and distinguishes uses of the same image', () => {
  const { rows, counts } = organizeRows(groupedBook(), [
    makeTestImageDiagnostic({
      severity: 'low',
      occurrences: [
        { occurrence_key: '1:0', node_id: 1, node_title: 'One', block_index: 0, severity: 'ok' },
        { occurrence_key: '2:0', node_id: 2, node_title: 'Two', block_index: 0 },
      ],
    }),
    makeTestImageDiagnostic({ severity: 'critical', used_in_node_ids: [2, 3] }),
    makeTestImageDiagnostic({ severity: 'critical', used_in_node_ids: [4], placement: 'hidden' }),
  ]);
  expect(counts.lowDpi).toBe(2);
  expect(filterRows(rows, 'lowDpi', '', false)).toMatchObject([rows[2], rows[3]]);
});

it('uses unfiltered sibling order for grouping, only leaves for print, and core eligibility for merge', () => {
  const { rows } = organizeRows(groupedBook(), []);
  const pick = (...ids: number[]) => selectedSections(rows, new Set(ids));
  expect(pick(3, 2).group).toMatchObject({ isContiguous: true, orderedIds: [2, 3] });
  expect(pick(1, 3).group.isContiguous).toBe(false);
  expect(pick(3, 4).group.isContiguous).toBe(false);
  expect(pick(5, 4).leaves).toEqual([rows[4]]);
  expect(pick(1).merge).toBeNull();
  expect(pick(2).merge?.id).toBe(2);
  expect(pick(2, 3).merge).toBeNull();
});

it('keeps a section’s own print membership and text separate from its children', () => {
  const report = groupedBook();
  const parent = report.tree[0];
  parent.block_count = 1;
  const { rows, counts } = organizeRows(report, []);
  expect(counts.excluded).toBe(2);
  expect(rows[0]).toMatchObject({ excluded: true, book: undefined });
  expect(selectedSections(rows, new Set([5])).leaves).toEqual([rows[0]]);
  expect(chapterLocation(report, 5)).toMatchObject({ volumeId: null, leafId: 5 });
  report.volumes[1].node_ids = [5, 4];
  expect(organizeRows(report, []).rows[0]).toMatchObject({ excluded: false, book: report.volumes[1] });
  expect(chapterLocation(report, 5)).toMatchObject({ volumeId: 2, leafId: 5 });
});

it('caps each ancestor rail on the first and last visible descendants, across physical books', () => {
  const report = groupedBook();
  const [spring] = report.tree;
  const [first, second, third] = spring.children;
  spring.children = [first, { ...spring, id: 6, title: 'April', children: [second, third] }];
  report.volumes[0].node_ids = [1, 2];
  report.volumes[1].node_ids = [3, 4];
  const { rows } = organizeRows(report, []);
  const start = { first: true, last: false };
  const end = { first: false, last: true };
  const through = { first: false, last: false };
  expect(filterRows(rows, 'all', '', true).map((row) => row.rails)).toEqual([
    [], [], [start], [through], [through, start], [through, through], [end, end], [],
  ]);
  expect(filterRows(rows, 'all', '', false, new Set([6])).map((row) => row.rails)).toEqual([
    [], [start], [end], [],
  ]);
  const closed = new Set([5, 6]);
  expect(filterRows(rows, 'all', '', false, closed)).toHaveLength(2);
  expect(filterRows(rows, 'all', 'chapter 3', false, closed)).toMatchObject([
    { node: third, rails: [], breadcrumb: 'Spring › April ›' },
  ]);
});
