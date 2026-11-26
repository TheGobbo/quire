import type { NodeSummary } from '@/client/types';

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

/** Ids of content-bearing (leaf) nodes in reading order. */
export function collectLeafIds(nodes: NodeSummary[], out: number[] = []): number[] {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) out.push(n.id);
    collectLeafIds(n.children, out);
  }
  return out;
}
