import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  AssetBatchStageReport,
  ContractBounds,
  StagedBatchFilePayload,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';

export interface ReplaceAllBatch {
  report: AssetBatchStageReport | null;
  /** Reading and staging the picked files. */
  staging: boolean;
  applying: boolean;
  stagePickedFiles: (files: File[]) => Promise<void>;
  apply: (selectedAssetIds: string[]) => Promise<void>;
  /** Discards the staged batch, if any, and forgets the picked files. */
  close: () => void;
}

/**
 * Replace All staged batch (spec 2.11 & 2.17): stages picked files or one ZIP, applies the
 * selected rows, and discards a lingering batch on unmount.
 */
export function useReplaceAllBatch(bounds: ContractBounds | undefined): ReplaceAllBatch {
  const { t } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    stageBookAssetBatchZip,
    stageBookAssetBatchFiles,
    applyBookAssetBatch,
    discardBookAssetBatch,
    pushToast,
  } = useStudioShallow((s) => ({
    stageBookAssetBatchZip: s.stageBookAssetBatchZip,
    stageBookAssetBatchFiles: s.stageBookAssetBatchFiles,
    applyBookAssetBatch: s.applyBookAssetBatch,
    discardBookAssetBatch: s.discardBookAssetBatch,
    pushToast: s.pushToast,
  }));
  const [report, setReport] = useState<AssetBatchStageReport | null>(null);
  const [staging, setStaging] = useState(false);
  const [applying, setApplying] = useState(false);
  const reportIdRef = useRef<string | null>(null);
  const pickedFilesRef = useRef<File[] | null>(null);

  useEffect(() => {
    reportIdRef.current = report?.batch_id ?? null;
  }, [report?.batch_id]);

  useEffect(() => {
    return () => {
      const lingeringBatchId = reportIdRef.current;
      reportIdRef.current = null;
      if (lingeringBatchId) {
        void storeApi.getState().discardBookAssetBatch(lingeringBatchId);
      }
    };
  }, [storeApi]);

  const stagePickedFiles = useCallback(
    async (files: File[]) => {
      if (files.length === 0 || !bounds) return;
      const maxFiles = bounds.image.max_batch_files;
      const maxBatchBytes = bounds.image.max_batch_input_bytes;
      const maxAssetBytes = bounds.image.max_asset_bytes;

      if (files.length > maxFiles) {
        pushToast('danger', t('errors.archiveCauseTooManyFiles'));
        return;
      }

      setStaging(true);
      try {
        // Single ZIP goes unopened to core
        const first = files[0];
        const isSingleZip =
          files.length === 1 &&
          (first.name.toLowerCase().endsWith('.zip') || first.type === 'application/zip');

        let staged: AssetBatchStageReport | null = null;
        if (isSingleZip) {
          if (first.size > maxBatchBytes) {
            pushToast(
              'danger',
              `${t('errors.replaceAllRefused')} ${t('errors.archiveCauseSizeLimit')}`,
            );
            return;
          }
          staged = await stageBookAssetBatchZip(first);
        } else {
          let totalBytes = 0;
          const payloads: StagedBatchFilePayload[] = [];
          for (const f of files) {
            totalBytes += f.size;
            if (totalBytes > maxBatchBytes) {
              pushToast(
                'danger',
                `${t('errors.replaceAllRefused')} ${t('errors.archiveCauseSizeLimit')}`,
              );
              return;
            }
            if (f.size > maxAssetBytes) {
              // Never read bytes of a file over the per-image cap (spec 2.11).
              payloads.push({
                filename: f.name,
                mime: f.type || undefined,
                declaredSizeBytes: f.size,
              });
            } else {
              payloads.push({
                filename: f.name,
                mime: f.type || undefined,
                bytes: new Uint8Array(await f.arrayBuffer()),
                declaredSizeBytes: f.size,
              });
            }
          }
          staged = await stageBookAssetBatchFiles(payloads);
        }

        if (staged) {
          pickedFilesRef.current = files;
          setReport(staged);
        }
      } finally {
        setStaging(false);
      }
    },
    [bounds, pushToast, stageBookAssetBatchZip, stageBookAssetBatchFiles, t],
  );

  const apply = useCallback(
    async (selectedAssetIds: string[]) => {
      if (!report) return;
      setApplying(true);
      try {
        const res = await applyBookAssetBatch(report.batch_id, {
          selectedAssetIds,
          expectedStateVersion: report.state_version,
        });
        if (res.ok) {
          setReport(null);
          pickedFilesRef.current = null;
          return;
        }
        // If stale_preview caused rejection, refresh staging automatically from retained Files.
        if (res.code === 'stale_preview' && pickedFilesRef.current) {
          await stagePickedFiles(pickedFilesRef.current);
        }
      } finally {
        setApplying(false);
      }
    },
    [report, applyBookAssetBatch, stagePickedFiles],
  );

  const close = useCallback(() => {
    if (report) {
      void discardBookAssetBatch(report.batch_id);
    }
    setReport(null);
    pickedFilesRef.current = null;
  }, [report, discardBookAssetBatch]);

  return { report, staging, applying, stagePickedFiles, apply, close };
}
