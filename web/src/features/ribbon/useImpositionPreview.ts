import { useEffect, useRef, useState } from 'react';
import type {
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionSpec,
} from '@/client/types';
import { useStudioSelector } from '@/state/studioStore';

export interface ImpositionPreviewState {
  preview: ImpositionPreviewResult | null;
  error: string | null;
  /** True only when `preview` matches the latest `imp` + `query` inputs (never stale). */
  fresh: boolean;
}

interface InternalState {
  key: string | null;
  preview: ImpositionPreviewResult | null;
  error: string | null;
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
  enabled = true,
): ImpositionPreviewState {
  const client = useStudioSelector((s) => s.client);
  const [state, setState] = useState<InternalState>({ key: null, preview: null, error: null });
  const seqRef = useRef(0);

  const requestJson = enabled && imp ? JSON.stringify({ imp, query }) : null;

  useEffect(() => {
    if (!client || !requestJson) return;
    const { imp: spec, query: q } = JSON.parse(requestJson) as {
      imp: ImpositionSpec;
      query: ImpositionPreviewQuery;
    };
    const seq = ++seqRef.current;
    let cancelled = false;
    client
      .previewImposition(spec, q)
      .then((res) => {
        if (!cancelled && seqRef.current === seq) {
          setState({ key: requestJson, preview: res, error: null });
        }
      })
      .catch((err: unknown) => {
        if (!cancelled && seqRef.current === seq) {
          const message = err instanceof Error ? err.message : String(err);
          setState((prev) => ({ key: requestJson, preview: prev.preview, error: message }));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, requestJson]);

  if (!enabled || !imp || !requestJson) {
    return { preview: null, error: null, fresh: false };
  }
  const fresh = state.key === requestJson && state.error === null && state.preview !== null;
  return { preview: state.preview, error: state.error, fresh };
}
