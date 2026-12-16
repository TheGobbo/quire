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

/** A friendly caption is only useful when it distinguishes siblings. Keep the
 * engine's exact spelling for collisions, including differences in extension. */
export function assetLabels(items: readonly Pick<ImageDiagnostic, 'asset_id' | 'export_name'>[]) {
  const files = new Map<string, string>();
  for (const { asset_id, export_name } of items) {
    files.set(asset_id, export_name || files.get(asset_id) || asset_id);
  }
  const labels = new Map(Array.from(files, ([id, file]) => [id, shortAssetName(file)]));
  const distinguish = (fallback: (id: string) => string) => {
    const counts = new Map<string, number>();
    for (const label of labels.values()) {
      const key = label.toLowerCase();
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    for (const [id, label] of labels) {
      if (counts.get(label.toLowerCase())! > 1) labels.set(id, fallback(id));
    }
  };
  distinguish((id) => files.get(id)!);
  // Page artwork can have the same name as an imported file.
  distinguish((id) => id);
  return labels;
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
