import { expect, it } from 'vitest';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import { makeEpubReport } from '@/state/store/testHarness';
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
  expect(filterRows(rows, 'excluded', '  CHAPTER 3 ', true)).toEqual([rows[3]]);
  expect(filterRows(rows, 'all', 'summer', true)).toEqual([{ header: report.volumes[1] }, rows[4]]);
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
  expect(filterRows(rows, 'lowDpi', '', false)).toEqual([rows[2], rows[3]]);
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
