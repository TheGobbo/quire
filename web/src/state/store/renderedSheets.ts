import type { ImposedOutput, VolumeSettingsView } from '@/client/types';
import { decodeOutputSide, encodeOutputSide } from '@/features/canvas/spreadMath';
import type { StudioState } from './types';

/** The controls can move on before the next PDF arrives. Keep its pass and guides with the ink. */
export type RenderedSheets = ImposedOutput & Pick<VolumeSettingsView, 'imposition' | 'imposition_summary'>;

export function renderedSheets(
  { imposition, imposition_summary }: VolumeSettingsView,
  output: ImposedOutput,
): RenderedSheets {
  return { ...output, imposition, imposition_summary };
}

export function sheetIndex(index: number, output: ImposedOutput) {
  return output.outputPdfPages ? Math.max(0, Math.min(index, output.outputPdfPages - 1)) : index;
}

/** Read the user's latest turn at publication. The same sheet may have a different PDF index. */
export function showSheets(
  { imposedOutput: prior, activeSheetIndex }: StudioState,
  output: RenderedSheets | null,
) {
  let index = activeSheetIndex;
  if (prior?.plan && output?.plan) {
    const before = prior.imposition;
    const after = output.imposition;
    const { sheetNum, side } = decodeOutputSide(
      index, prior.plan.total_sheets, before.duplex_mode, before.reverse_manual_backs,
    );
    index = encodeOutputSide(
      sheetNum, side, output.plan.total_sheets, after.duplex_mode, after.reverse_manual_backs,
    );
  }
  return {
    imposedOutput: output,
    activeSheetIndex: output ? sheetIndex(index, output) : index,
    reimposeOwed: false,
  };
}
