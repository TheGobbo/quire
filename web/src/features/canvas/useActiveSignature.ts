import type { SignaturePlan } from '@/client/types';
import { useStudioSelector } from '@/state/studioStore';
import { scrollElementIntoContainer } from '@/ui/scroll';
import { signatureOfSheet } from './signatureRuns';
import { decodeOutputSide } from './spreadMath';

/** Both navigation lists follow the physical sheet, including a reversed back pass. */
export function useActiveSignature(plan: SignaturePlan | null): number {
  return useStudioSelector((s) => {
    if (!plan || s.canvasView !== 'imposed' || !s.imposedOutput) return 0;
    const imp = s.volumeSettings?.imposition;
    const { sheetNum } = decodeOutputSide(
      s.activeSheetIndex,
      plan.total_sheets,
      imp?.duplex_mode,
      imp?.reverse_manual_backs,
    );
    return signatureOfSheet(plan, sheetNum);
  });
}

/** A stable ref only reveals a newly current row or a reopened list, preserving manual scroll. */
export function revealCurrentSignature(row: HTMLElement | null) {
  if (row) scrollElementIntoContainer(row);
}
