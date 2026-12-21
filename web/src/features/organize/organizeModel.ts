import type { ImageDiagnostic, NodeSummary, StructureReport, VolumeEstimate } from '@/client/types';
import { bulkBoilerplateIds, hasOwnContent, nodeDisplayTitle, siblingSelection } from '@/state/structureTree';

export type Filter = 'all' | 'boilerplate' | 'excluded' | 'lowDpi';

export interface SectionRow {
  node: NodeSummary;
  siblings: NodeSummary[];
  parents: NodeSummary[];
  book?: VolumeEstimate;
  boilerplate: boolean;
  excluded: boolean;
  lowDpi: boolean;
}

interface Rail {
  first: boolean;
  last: boolean;
}

export type OrganizeItem =
  | (SectionRow & { rails: Rail[]; breadcrumb?: string; expanded?: boolean })
  | { header: VolumeEstimate; rails: Rail[] };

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
  const walk = (siblings: NodeSummary[], parents: NodeSummary[]): VolumeEstimate | undefined => {
    let firstBook: VolumeEstimate | undefined;
    for (const node of siblings) {
      const book = printed.get(node.id);
      const row: SectionRow = {
        node, siblings, parents, book,
        excluded: hasOwnContent(node) && printed.size > 0 && !book,
        boilerplate: boilerplate.has(node.id),
        lowDpi: lowDpi.has(node.id),
      };
      rows.push(row);
      if (row.excluded) counts.excluded++;
      if (row.boilerplate) counts.boilerplate++;
      if (row.lowDpi) counts.lowDpi++;
      const childBook = node.children.length ? walk(node.children, [...parents, node]) : undefined;
      if (!hasOwnContent(node)) row.book = childBook;
      firstBook ??= book ?? childBook;
    }
    return firstBook;
  };
  walk(structure.tree, []);
  return { rows, counts };
}

export function filterRows(
  rows: SectionRow[], filter: Filter, query: string, showBooks: boolean, collapsed: ReadonlySet<number> = new Set(),
) {
  const search = query.trim().toLowerCase();
  const flat = filter !== 'all' || Boolean(search);
  const visible = rows.filter((row) => flat
    ? (filter === 'all' || row[filter]) && (!search || nodeDisplayTitle(row.node).toLowerCase().includes(search))
    : !row.parents.some((parent) => collapsed.has(parent.id)));

  // The window can start or end anywhere. Cap rails only at actual subtree boundaries.
  const depth = (index: number) => flat ? 0 : Math.min(4, visible[index]?.parents.length ?? 0);
  const items: OrganizeItem[] = [];
  let previous: VolumeEstimate | undefined;
  visible.forEach((row, index) => {
    const rails = Array.from({ length: depth(index) }, (_, level) => ({
      first: depth(index - 1) <= level,
      last: depth(index + 1) <= level,
    }));
    if (showBooks && row.book && row.book !== previous) {
      // A physical book can start part way through a literary container.
      const through = rails.filter((rail) => !rail.first).map(() => ({ first: false, last: false }));
      items.push({ header: row.book, rails: through });
      previous = row.book;
    }
    const breadcrumb = flat && row.parents.length ? row.parents.map(nodeDisplayTitle).join(' › ') + ' ›' : undefined;
    const expanded = !flat && row.node.children.length ? !collapsed.has(row.node.id) : undefined;
    items.push({ ...row, rails, breadcrumb, expanded });
  });
  return items;
}

export function selectedSections(rows: SectionRow[], selection: ReadonlySet<number>) {
  const selected = rows.filter((row) => selection.has(row.node.id));
  const group = siblingSelection(selected[0]?.siblings ?? [], selection);
  const leaves = selected.filter((row) => hasOwnContent(row.node));
  const merge = selected.length === 1 && leaves[0]?.node.can_merge_with_previous ? leaves[0].node : null;
  return { selected, group, leaves, merge };
}
