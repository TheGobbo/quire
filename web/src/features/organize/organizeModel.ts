import type { ImageDiagnostic, NodeSummary, StructureReport, VolumeEstimate } from '@/client/types';
import { bulkBoilerplateIds, hasOwnContent, nodeDisplayTitle, siblingSelection } from '@/state/structureTree';

export type Filter = 'all' | 'boilerplate' | 'excluded' | 'lowDpi';

export interface SectionRow {
  node: NodeSummary;
  siblings: NodeSummary[];
  depth: number;
  book?: VolumeEstimate;
  boilerplate: boolean;
  excluded: boolean;
  lowDpi: boolean;
}

export type OrganizeItem = SectionRow | { header: VolumeEstimate };

function lowDpiChapters(images: ImageDiagnostic[]) {
  const ids = new Set<number>();
  for (const image of images) {
    if (image.placement === 'hidden') continue;
    if (image.occurrences?.length) {
      for (const use of image.occurrences) {
        if ((use.severity ?? image.severity) !== 'ok') ids.add(use.node_id);
      }
    } else if (image.severity !== 'ok') {
      for (const id of image.used_in_node_ids ?? []) ids.add(id);
    }
  }
  return ids;
}

export function organizeRows(structure: StructureReport, images: ImageDiagnostic[]) {
  const printed = new Map<number, VolumeEstimate>();
  for (const book of structure.volumes) {
    for (const id of book.node_ids ?? []) printed.set(id, book);
  }
  const boilerplate = bulkBoilerplateIds(structure.boilerplate_candidates);
  const lowDpi = lowDpiChapters(images);
  const rows: SectionRow[] = [];
  const counts = { boilerplate: 0, excluded: 0, lowDpi: 0 };
  const walk = (siblings: NodeSummary[], depth: number): VolumeEstimate | undefined => {
    let firstBook: VolumeEstimate | undefined;
    for (const node of siblings) {
      const book = printed.get(node.id);
      const row: SectionRow = {
        node, siblings, depth, book,
        excluded: hasOwnContent(node) && printed.size > 0 && !book,
        boilerplate: boilerplate.has(node.id),
        lowDpi: lowDpi.has(node.id),
      };
      rows.push(row);
      if (row.excluded) counts.excluded++;
      if (row.boilerplate) counts.boilerplate++;
      if (row.lowDpi) counts.lowDpi++;
      const childBook = node.children.length ? walk(node.children, depth + 1) : undefined;
      if (!hasOwnContent(node)) row.book = childBook;
      firstBook ??= book ?? childBook;
    }
    return firstBook;
  };
  walk(structure.tree, 0);
  return { rows, counts };
}

export function filterRows(rows: SectionRow[], filter: Filter, query: string, showBooks: boolean) {
  const search = query.trim().toLowerCase();
  const items: OrganizeItem[] = [];
  let previous: VolumeEstimate | undefined;
  for (const row of rows) {
    if (filter !== 'all' && !row[filter]) continue;
    if (search && !nodeDisplayTitle(row.node).toLowerCase().includes(search)) continue;
    if (showBooks && row.book && row.book !== previous) {
      items.push({ header: row.book });
      previous = row.book;
    }
    items.push(row);
  }
  return items;
}

export function selectedSections(rows: SectionRow[], selection: ReadonlySet<number>) {
  const selected = rows.filter((row) => selection.has(row.node.id));
  const group = siblingSelection(selected[0]?.siblings ?? [], selection);
  const leaves = selected.filter((row) => hasOwnContent(row.node));
  const merge = selected.length === 1 && leaves[0]?.node.can_merge_with_previous ? leaves[0].node : null;
  return { selected, group, leaves, merge };
}
