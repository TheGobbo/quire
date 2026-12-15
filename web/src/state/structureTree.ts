import type { NodeSummary, StructureReport } from '@/client/types';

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

/** Ids of content-bearing (leaf) nodes in reading order. */
export function collectLeafIds(nodes: NodeSummary[], out: number[] = []): number[] {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) out.push(n.id);
    collectLeafIds(n.children, out);
  }
  return out;
}

/**
 * True for a volume subtitle that is only a sequence number ("Book 2", "Vol. 2", "Volume 2", "Part 2"),
 * as auto-split writes it. Such a subtitle carries no meaning beyond the book's position.
 */
export function isBareBookNumber(subtitle: string | null | undefined): boolean {
  return /^(book|vol\.?|volume|part)\s*\d+$/i.test(subtitle?.trim() ?? '');
}

/** `id` itself when it is a leaf, else the first content-bearing leaf beneath it (`null` if unknown). */
export function firstLeafIdOf(nodes: NodeSummary[], id: number): number | null {
  const node = findNodeSummary(nodes, id);
  if (!node) return null;
  return collectLeafIds([node])[0] ?? null;
}

/** Resolve the text to open and the book that actually prints it together.
 * Printed membership extends beyond the loaded tree window. A divider
 * belongs to the first book containing one of its printed descendants. */
export function chapterLocation(structure: StructureReport | null, nodeId: number) {
  const summary = structure && findNodeSummary(structure.tree, nodeId);
  const container = Boolean(summary?.children.length);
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
    if (n.block_count > 0 || n.children.length === 0) {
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
