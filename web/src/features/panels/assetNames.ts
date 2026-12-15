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

const MIME_TO_EXT: Record<string, string> = {
  'image/png': 'png',
  'image/jpeg': 'jpg',
  'image/jpg': 'jpg',
  'image/webp': 'webp',
  'image/gif': 'gif',
  'image/svg+xml': 'svg',
};

/**
 * Clean, basename-safe filename for downloading a single book illustration, matching the asset's
 * current MIME extension (for example, after replacing a `.jpg` asset with PNG bytes).
 */
export function bookAssetDownloadFilename(assetId: string, mime: string): string {
  const normalizedPath = assetId.replace(/\\/g, '/');
  const rawBase =
    normalizedPath
      .split('/')
      .filter((seg) => seg.length > 0 && seg !== '.' && seg !== '..')
      .pop() ?? 'illustration';
  const dot = rawBase.lastIndexOf('.');
  const rawStem = dot > 0 ? rawBase.slice(0, dot) : rawBase;
  const rawExt = dot > 0 ? rawBase.slice(dot + 1).toLowerCase() : '';
  const safeStem =
    rawStem
      .replace(/[^A-Za-z0-9._-]+/g, '-')
      .replace(/^[.-]+|[.-]+$/g, '') || 'illustration';
  const mimeExt = MIME_TO_EXT[mime.trim().toLowerCase()];
  const safeFallbackExt = /^[a-z0-9]{1,8}$/.test(rawExt) ? rawExt : 'bin';
  const ext = mimeExt ?? safeFallbackExt;
  return `${safeStem}.${ext}`;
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
