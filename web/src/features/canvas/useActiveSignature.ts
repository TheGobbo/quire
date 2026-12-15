import type { SignaturePlan } from '@/client/types';
import { useStudioSelector } from '@/state/studioStore';
import { scrollElementIntoContainer } from '@/ui/scroll';
import { signatureOfSheet } from './signatureRuns';
import { decodeOutputSide } from './spreadMath';

/** Both navigation lists follow the physical sheet, including a reversed back pass. */
export function useActiveSignature(plan: SignaturePlan | null): number {
  return useStudioSelector((s) => {
    if (!plan || s.canvasView !== 'imposed' || !s.imposedOutput) return 0;
    const { imposition: imp, plan: displayed } = s.imposedOutput;
    const { sheetNum } = decodeOutputSide(
      s.activeSheetIndex,
      displayed?.total_sheets ?? plan.total_sheets,
      imp.duplex_mode,
      imp.reverse_manual_backs,
    );
    const active = signatureOfSheet(displayed ?? plan, sheetNum);
    return active <= plan.sheets_per_sig.length ? active : 0;
  });
}

/** A stable ref only reveals a newly current row or a reopened list, preserving manual scroll. */
export function revealCurrentSignature(row: HTMLElement | null) {
  if (row) scrollElementIntoContainer(row);
}
