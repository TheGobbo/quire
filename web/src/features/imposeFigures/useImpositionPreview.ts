import { useEffect } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type {
  ImpositionPatch,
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
  sourceVolumeId?: number;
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
  sourceVolumeId?: number,
): ImpositionPreviewState {
  const { t } = useI18n();
  const client = useStudioSelector((s) => s.client);
  const generation = useStudioSelector((s) => s.projectGen);
  const request = imp && client ? JSON.stringify({ imp, query, sourceVolumeId }) : null;
  const { data, error, pending, run, reset } = useSingleFlightDryRun({
    generation,
    execute: async (key: string) => {
      if (!client) return null;
      const args = JSON.parse(key) as Request;
      const preview = await client.previewImposition(args.imp, args.query, args.sourceVolumeId);
      return { key, preview };
    },
  });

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

// These controls are independently bounded and the live geometry reports their effects.
// Sheet fit, page ranges and signature plans need validation against the rest of the book.
const PREVIEW_FIELDS = new Set<string>([
  'creep_mm', 'creep_mode', 'paper_caliper_mm',
  'print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm', 'printer_checked',
  'flip_edge', 'duplex_mode', 'reverse_manual_backs',
  'fold_marks', 'trim_marks', 'collation_marks', 'spine_bounds_marks',
  'mark_tone', 'mark_line_style', 'sewing_marks', 'page_positioning',
] satisfies (keyof ImpositionPatch)[]);

export function canStageImposition(patch: ImpositionPatch): boolean {
  return Object.keys(patch).every((field) => PREVIEW_FIELDS.has(field));
}
