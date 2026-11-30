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
