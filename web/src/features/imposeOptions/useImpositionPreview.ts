import { useEffect, useRef } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type {
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionSpec,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';

export interface ImpositionPreviewState {
  preview: ImpositionPreviewResult | null;
  error: string | null;
  retry: () => void;
  /** True only when `preview` matches the latest `imp` + `query` inputs (never stale). */
  fresh: boolean;
}

interface Request {
  imp: ImpositionSpec;
  query: ImpositionPreviewQuery;
  creep: boolean;
  sourceVolumeId?: number;
}

/** The Creep sheet traces the innermost leaf of the largest actual signature. */
function largestSignature(preview: ImpositionPreviewResult) {
  const sizes = preview.plan.sheets_per_sig;
  return Math.max(0, sizes.indexOf(Math.max(...sizes)));
}

/**
 * Fetches live sheet geometry, print marks, signature plan, creep ladder, and summary directly from
 * the Rust engine (`preview_imposition`). Keeps the last resolved preview visible while a new edit
 * is in flight so live controls never flicker, drops out-of-order responses, and exposes `fresh`
 * so actions that write engine state (like the Booklet preset) never read a lagging plan.
 */
export function useImpositionPreview(
  imp: ImpositionSpec | null,
  query: ImpositionPreviewQuery,
  creep: boolean,
  sourceVolumeId?: number,
): ImpositionPreviewState {
  const { t } = useI18n();
  const client = useStudioSelector((s) => s.client);
  const generation = useStudioSelector((s) => s.projectGen);
  const largest = useRef(0);
  const request = imp && client ? JSON.stringify({ imp, query, creep, sourceVolumeId }) : null;
  const { data, error, pending, run, reset } = useSingleFlightDryRun({
    generation,
    execute: async (key: string) => {
      if (!client) return null;
      const { imp: spec, query: q, creep: useLargest, sourceVolumeId: volume } = JSON.parse(key) as Request;
      const fetchSignature = (sig_index: number) => client.previewImposition(spec, { ...q, sig_index }, volume);
      const index = useLargest ? largest.current : 0;
      let preview = await fetchSignature(index);
      // The previous plan is only a hint. Correct it if this edit moved the largest signature.
      const actual = largestSignature(preview);
      if (useLargest && actual !== index) {
        preview = await fetchSignature(actual);
      }
      return { key, preview };
    },
  });

  useEffect(() => {
    largest.current = data ? largestSignature(data.preview) : 0;
  }, [data]);

  useEffect(() => {
    if (request) run(request);
    else reset();
  }, [client, generation, request, run, reset]);

  return {
    preview: request && data ? data.preview : null,
    error: request && !pending && error != null ? humanizeError(error, t).message : null,
    retry: () => { if (request) run(request); },
    fresh: data?.key === request && error == null,
  };
}
