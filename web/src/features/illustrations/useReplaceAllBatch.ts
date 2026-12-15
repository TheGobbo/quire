import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import type { StagedImageBatch } from '@/state/store/types';
import { useStudioShallow } from '@/state/studioStore';
import { useBeforeUnloadGuard } from '@/ui';

interface Review {
  files: File[];
  stage: StagedImageBatch;
  state: 'ready' | 'stale' | 'refreshed';
}

export function useReplaceAllBatch() {
  const { client, projectGen, revision, activeModal, activeVolumeId, stageBookAssetBatch, applyBookAssetBatch } =
    useStudioShallow((s) => ({
      client: s.client,
      projectGen: s.projectGen,
      revision: s.structure?.state_version,
      activeModal: s.activeModal,
      activeVolumeId: s.activeVolumeId,
      stageBookAssetBatch: s.stageBookAssetBatch,
      applyBookAssetBatch: s.applyBookAssetBatch,
    }));
  const [review, setReview] = useState<Review | null>(null);
  const [busy, setBusy] = useState(false);
  const stale = Boolean(review && (review.state === 'stale' ||
    (revision !== undefined && revision > review.stage.report.state_version)));
  const pending = useRef<AbortController | null>(null);
  const staged = useRef<StagedImageBatch | null>(null);

  const close = useCallback(() => {
    pending.current?.abort();
    pending.current = null;
    void staged.current?.discard();
    staged.current = null;
    setBusy(false);
    setReview(null);
  }, []);
  useLayoutEffect(() => close, [close, client, projectGen, activeVolumeId, activeModal]);
  useBeforeUnloadGuard(busy, () => Boolean(staged.current && pending.current));

  async function stage(files: File[], signal: AbortSignal, refreshed = false) {
    const next = await stageBookAssetBatch(files, signal);
    if (signal.aborted) {
      void next?.discard();
      return;
    }
    if (next) {
      // Staging atomically supersedes the previous batch in the same session.
      staged.current = next;
      setReview({ files, stage: next, state: refreshed ? 'refreshed' : 'ready' });
    }
  }

  const run = async (work: (signal: AbortSignal) => Promise<void>) => {
    if (pending.current) return;
    pending.current = new AbortController();
    const { signal } = pending.current;
    setBusy(true);
    try {
      await work(signal);
    } finally {
      if (!signal.aborted) {
        pending.current = null;
        setBusy(false);
      }
    }
  };

  // The engine rejects a missing or superseded batch as invalid input. Changing
  // the checked rows cannot make any selection from that report valid again.
  const invalidate = (code?: string) => {
    if (!review || (code !== 'stale_preview' && code !== 'invalid_input')) return false;
    setReview((current) => current === review ? { ...review, state: 'stale' } : current);
    return true;
  };

  const apply = (selectedAssetIds: string[]) => run(async (signal) => {
    if (!review || stale || staged.current !== review.stage || !selectedAssetIds.length) return;
    const { batch_id, state_version } = review.stage.report;
    const result = await applyBookAssetBatch(batch_id, { selectedAssetIds, expectedStateVersion: state_version });
    if (signal.aborted) return;
    if (result.ok) {
      staged.current = null;
      setReview(null);
      return;
    }
    if (invalidate(result.code)) await stage(review.files, signal, true);
  });

  return {
    report: review?.stage.report ?? null,
    stale,
    refreshed: review?.state === 'refreshed',
    invalidate,
    busy,
    stagePickedFiles: (files: File[]) => run((signal) => stage(files, signal)),
    refresh: () => { if (review) void run((signal) => stage(review.files, signal)); },
    apply,
    close,
  };
}

export type ReplaceAllBatch = ReturnType<typeof useReplaceAllBatch>;
