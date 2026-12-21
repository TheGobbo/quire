import type { BoilerplateCandidate, ChapterView, NodeSummary, StructureReport } from '@/client/types';

/** Printed membership spans every book, including chapters outside the loaded tree. */
export function printedNodeIds(volumes: StructureReport['volumes'] = []): Set<number> {
  return new Set(volumes.flatMap((book) => book.node_ids ?? []));
}

export interface LeafNodeEntry {
  node: NodeSummary;
  /** Titles of enclosing literary containers (e.g. ["Part I", "Book 1"]). */
  ancestors: string[];
}

export interface SiblingGroup {
  parentId: number | null;
  label: string;
  children: NodeSummary[];
}

/**
 * The listed boilerplate that leaving out everything listed in one go may take. A title page from
 * the source (`skip_in_bulk_exclusion`) is left alone: a user who put it back wants it printed.
 * Every count, tag and draft that stands for that action reads this set.
 */
export function bulkBoilerplateIds(candidates: readonly BoilerplateCandidate[]): Set<number> {
  return new Set(candidates.filter((c) => !c.skip_in_bulk_exclusion).map((c) => c.node_id));
}

/**
 * The label to show for a node: its own title, else the core's numbered label for an untitled
 * node ("Chapter 3"). Rename fields still edit the raw `title`.
 */
export function nodeDisplayTitle(node: { title: string; display_title?: string | null }): string {
  return node.title.trim() || node.display_title?.trim() || '';
}

/** Depth-first lookup of a literary node by id. */
export function findNodeSummary(nodes: NodeSummary[], id: number | null): NodeSummary | null {
  if (id === null) return null;
  for (const n of nodes) {
    if (n.id === id) return n;
    const found = findNodeSummary(n.children, id);
    if (found) return found;
  }
  return null;
}

/** The display label of node `id` (`null` when it is not in `nodes`). */
export function findNodeDisplayTitle(nodes: NodeSummary[], id: number | null): string | null {
  const node = findNodeSummary(nodes, id);
  return node ? nodeDisplayTitle(node) : null;
}

/** The sibling just before node `id` under the same parent (`null` when first or not loaded). */
export function findPrecedingSibling(nodes: NodeSummary[], id: number): NodeSummary | null {
  const pos = nodes.findIndex((n) => n.id === id);
  if (pos >= 0) return pos > 0 ? nodes[pos - 1] : null;
  for (const n of nodes) {
    const found = findPrecedingSibling(n.children, id);
    if (found) return found;
  }
  return null;
}

/** A section with children can also have its own printable blocks. */
export function hasOwnContent(node: NodeSummary | ChapterView): boolean {
  return 'children' in node
    ? node.block_count > 0 || node.children.length === 0
    : node.total_blocks > 0 || !node.is_container;
}

/** Ids of content-bearing (leaf) nodes in reading order. */
export function collectLeafIds(nodes: NodeSummary[], out: number[] = []): number[] {
  for (const n of nodes) {
    if (hasOwnContent(n)) out.push(n.id);
    collectLeafIds(n.children, out);
  }
  return out;
}

/** Resolve the text to open and the book that actually prints it together.
 * Printed membership extends beyond the loaded tree window. A divider
 * belongs to the first book containing one of its printed descendants. */
export function chapterLocation(structure: StructureReport | null, nodeId: number) {
  const summary = structure && findNodeSummary(structure.tree, nodeId);
  const container = Boolean(summary && !hasOwnContent(summary));
  const leaves = summary && container ? collectLeafIds(summary.children) : [nodeId];
  const candidates = new Set(leaves);
  for (const volume of structure?.volumes ?? []) {
    const printed = volume.node_ids?.find((id) => candidates.has(id));
    if (printed !== undefined) {
      return { volumeId: volume.volume_id, leafId: printed, summary, container };
    }
  }
  return { volumeId: null, leafId: leaves[0] ?? nodeId, summary, container };
}

/**
 * Whether a physical book can start at `nodeId`: it is printed and does not already open its
 * book. A container starts its book at its first printed chapter. Outside the loaded tree window
 * the answer is `true` while the tree is truncated, so the store can load the rest and decide.
 */
export function canStartBookAt(structure: StructureReport, nodeId: number): boolean {
  const lastIndex = (id: number) => {
    let best = -1;
    for (const v of structure.volumes) best = Math.max(best, (v.node_ids ?? []).lastIndexOf(id));
    return best;
  };
  const direct = lastIndex(nodeId);
  if (direct >= 0) return direct > 0;
  if (!findNodeSummary(structure.tree, nodeId)) return structure.tree_truncated;
  return lastIndex(chapterLocation(structure, nodeId).leafId) > 0;
}

/**
 * The readable node after (`step` 1) or before (`step` -1) `nodeId` in one physical book.
 * `bookNodeIds` is that book's `VolumeEstimate.node_ids`: its content-bearing leaves in reading
 * order, without excluded chapters. A container `nodeId` (its divider) sits just before its first
 * leaf in the book. `null` past either end of the book or when `nodeId` is not in it.
 */
export function adjacentReadingNodeId(
  nodes: NodeSummary[],
  bookNodeIds: readonly number[],
  nodeId: number,
  step: 1 | -1,
): number | null {
  const at = bookNodeIds.indexOf(nodeId);
  if (at >= 0) return bookNodeIds[at + step] ?? null;
  const container = findNodeSummary(nodes, nodeId);
  if (!container || container.children.length === 0) return null;
  const leaves = new Set(collectLeafIds(container.children));
  const first = bookNodeIds.findIndex((id) => leaves.has(id));
  if (first < 0) return null;
  return step === 1 ? bookNodeIds[first] : (bookNodeIds[first - 1] ?? null);
}

/** Content-bearing (leaf) nodes with container breadcrumbs in reading order. */
export function collectLeafNodes(
  nodes: NodeSummary[],
  ancestors: string[] = [],
  out: LeafNodeEntry[] = [],
): LeafNodeEntry[] {
  for (const n of nodes) {
    if (hasOwnContent(n)) {
      out.push({ node: n, ancestors });
    }
    if (n.children.length > 0) {
      collectLeafNodes(n.children, [...ancestors, nodeDisplayTitle(n)], out);
    }
  }
  return out;
}

/**
 * Sibling lists at the top level and inside every container node. `topLevelLabel` names the root
 * group; callers pass the translated label.
 */
export function collectSiblingGroups(
  nodes: NodeSummary[],
  topLevelLabel = 'Top level',
): SiblingGroup[] {
  const groups: SiblingGroup[] = [{ parentId: null, label: topLevelLabel, children: nodes }];
  const walk = (list: NodeSummary[], prefix: string[]) => {
    for (const n of list) {
      if (n.children.length > 0) {
        const path = [...prefix, nodeDisplayTitle(n)];
        groups.push({ parentId: n.id, label: path.join(' › '), children: n.children });
        walk(n.children, path);
      }
    }
  };
  walk(nodes, []);
  return groups;
}

/** Parent container id for `targetId` (`null` if at top level or not found). */
export function findParentId(
  nodes: NodeSummary[],
  targetId: number | null,
  parentId: number | null = null,
): number | null {
  if (targetId === null) return null;
  for (const n of nodes) {
    if (n.id === targetId) return parentId;
    if (n.children.length > 0) {
      const found = findParentId(n.children, targetId, n.id);
      if (found !== null || n.children.some((c) => c.id === targetId)) {
        return found;
      }
    }
  }
  return null;
}

/** Ancestor container ids from root down to the direct parent of `targetId`. */
export function findAncestorIds(
  nodes: NodeSummary[],
  targetId: number | null,
  trail: number[] = [],
): number[] {
  if (targetId === null) return [];
  for (const n of nodes) {
    if (n.id === targetId) return trail;
    if (n.children.length > 0) {
      const found = findAncestorIds(n.children, targetId, [...trail, n.id]);
      if (found.length > 0 || n.children.some((c) => c.id === targetId)) {
        return found.length > 0 ? found : [...trail, n.id];
      }
    }
  }
  return [];
}

/** Check the unfiltered siblings, so hiding a gap never makes it safe to group. */
export function siblingSelection(siblings: readonly NodeSummary[], selected: ReadonlySet<number>) {
  const minPos = siblings.findIndex((node) => selected.has(node.id));
  const orderedIds = siblings.filter((node) => selected.has(node.id)).map((node) => node.id);
  const lastId = orderedIds.at(-1);
  const maxPos = siblings.findIndex((node) => node.id === lastId);
  const rangeIds = minPos < 0 ? [] : siblings.slice(minPos, maxPos + 1).map((node) => node.id);
  return {
    minPos, orderedIds, rangeIds,
    isContiguous: selected.size > 0 && orderedIds.length === selected.size && rangeIds.length === selected.size,
  };
}
