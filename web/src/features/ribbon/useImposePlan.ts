import { useStudio } from '@/state/studioStore';
import { planSheetsPerSig } from './imposeModel';

export interface ImposePlan {
  /** Sheets in each signature for the current settings. */
  sheetsPerSig: number[];
  /** False while no page count is known yet (the plan then assumes one signature). */
  known: boolean;
}

/**
 * The signature plan for the active volume's current imposition settings. It replans locally from
 * the latest known page count, so it follows an edit at once instead of waiting for the engine.
 */
export function useImposePlan(): ImposePlan {
  const { structure, activeVolumeId, volumeSettings, diagnostics, imposedOutput } = useStudio();
  const imp = volumeSettings?.imposition;
  const estimate = structure?.volumes.find((v) => v.volume_id === activeVolumeId)?.estimated_signature_plan;
  const logicalPages =
    diagnostics?.signature_plan.logical_pages ??
    imposedOutput?.plan?.logical_pages ??
    estimate?.logical_pages ??
    null;
  if (!imp || logicalPages === null) {
    return { sheetsPerSig: [Math.max(1, imp?.sheets_per_signature ?? 4)], known: false };
  }
  return { sheetsPerSig: planSheetsPerSig(logicalPages, imp), known: true };
}
