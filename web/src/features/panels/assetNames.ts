import type { ImageDiagnostic } from '@/client/types';

/** Book Options and Assets both store the artwork ID for each letter. */
export function woodcutAlphabet(letters?: Readonly<Record<string, string>>): Record<string, string> {
  return Object.fromEntries(Object.entries(letters ?? {}).map(([id, letter]) => [letter, id]));
}

/** Readable name for an asset id such as `OEBPS/images/plate-03.png` ("plate 03"). */
export function shortAssetName(assetId: string): string {
  const parts = assetId.split('/').filter(Boolean);
  const base = parts[parts.length - 1] ?? assetId;
  const stem = base.replace(/\.[^.]+$/, '').replace(/[-_]+/g, ' ').trim();
  if (/^\d+$/.test(stem) && parts.length >= 2) {
    return `${parts[parts.length - 2]} / ${stem}`;
  }
  return stem || base;
}

/**
 * Follow the placement measured in this book. Older reports have only chapter references.
 */
export function pickIllustrationTargetNodeId(
  item: Pick<ImageDiagnostic, 'used_in_node_ids' | 'node_id' | 'occurrences' | 'occurrence_key'>,
  activeVolumeNodeIds: ReadonlySet<number>,
): number | null {
  const measured = item.occurrences?.find((o) => o.occurrence_key === item.occurrence_key);
  if (measured && (!activeVolumeNodeIds.size || activeVolumeNodeIds.has(measured.node_id))) {
    return measured.node_id;
  }
  const refs = item.used_in_node_ids ?? [];
  if (refs.length > 0) {
    return refs.find((id) => activeVolumeNodeIds.has(id)) ?? refs[0];
  }
  return item.node_id ?? null;
}
