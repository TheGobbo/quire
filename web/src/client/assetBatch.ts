import type { ApplyBookAssetBatchCommand, AssetBatchFileRange } from './generated/core';
import { QuireError, type AssetBatchSelection, type StagedBatchFilePayload } from './types';

// Both runtimes receive the original selection in order. Only core inspects ZIP contents.
export function packAssetBatch(files: readonly StagedBatchFilePayload[]) {
  const size = files.reduce((sum, file) => sum + (file.bytes?.byteLength ?? 0), 0);
  const packed = new Uint8Array(size);
  let offset = 0;
  const manifest = files.map<AssetBatchFileRange>(({ filename, mime, bytes, declaredSizeBytes }) => {
    if (!bytes && !declaredSizeBytes) {
      throw new QuireError('Missing batch file bytes or size', 'invalid_input');
    }
    const entry: AssetBatchFileRange = {
      filename,
      byte_offset: offset,
      byte_len: bytes?.byteLength ?? 0,
    };
    const hint = mime?.trim();
    if (hint) entry.mime = hint;
    if (declaredSizeBytes !== undefined) entry.declared_size_bytes = declaredSizeBytes;
    if (bytes) packed.set(bytes, offset);
    offset += entry.byte_len;
    return entry;
  });
  return { manifest, packed };
}

export function assetBatchCommand(
  batchId: string,
  selection?: Partial<AssetBatchSelection>,
  dryRun?: boolean,
): ApplyBookAssetBatchCommand {
  return {
    batch_id: batchId,
    selected_asset_ids: selection?.selectedAssetIds,
    expected_state_version: selection?.expectedStateVersion,
    dry_run: dryRun,
  };
}
