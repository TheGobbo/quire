import type { ImposedOutput, VolumeSettingsView } from '@/client/types';
import {
  compileLandingPage,
  selectionPageInput,
  sheetIndexForTargetPage,
  sourcePagesOnPhysicalSheet,
} from '@/features/canvas/readingSync';
import { decodeOutputSide, encodeOutputSide } from '@/features/canvas/spreadMath';
import type { ReadingDestination, StudioState } from './types';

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

export interface ShowSheetsOptions {
  readingBlock?: number;
  readingDest?: ReadingDestination | null;
}

function isFreshDest(state: StudioState, dest: ReadingDestination | null | undefined): dest is ReadingDestination {
  if (!dest || dest.volId !== state.activeVolumeId) return false;
  if (
    dest.structureVersion !== undefined &&
    state.structure?.state_version !== undefined &&
    dest.structureVersion !== state.structure.state_version
  ) {
    return false;
  }
  return true;
}

function freshSheetLanding(
  state: StudioState,
  output: RenderedSheets,
  opts?: ShowSheetsOptions,
): { sheetIndex: number | null; spreadPage: number | null } {
  if (state.isPdfProject || !output.plan || !state.diagnostics) {
    return { sheetIndex: null, spreadPage: null };
  }
  const totalPages = Math.max(1, state.diagnostics.total_pages);
  const clamp = (page: number) => Math.max(1, Math.min(totalPages, Math.round(page)));
  const dest = isFreshDest(state, opts?.readingDest) ? opts.readingDest : null;
  let landingPage: number;
  if (dest && dest.source === 'imposed' && dest.page === undefined && dest.sheet) {
    const pages = sourcePagesOnPhysicalSheet(output.plan, dest.sheet.sheetNum, dest.sheet.side);
    const first = pages.sidePages[0] ?? pages.sheetPages[0];
    if (first !== undefined) {
      landingPage = clamp(first);
    } else {
      const idx = encodeOutputSide(
        dest.sheet.sheetNum,
        dest.sheet.side,
        output.plan.total_sheets,
        output.imposition.duplex_mode,
        output.imposition.reverse_manual_backs,
      );
      return { sheetIndex: sheetIndex(idx, output), spreadPage: null };
    }
  } else if (dest && (dest.source === 'imposed' || dest.source === 'spread') && dest.page !== undefined) {
    landingPage = clamp(dest.page);
  } else if (dest && dest.source === 'edit') {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        nodeId: dest.nodeId !== undefined ? dest.nodeId : state.selectedNodeId,
        readingBlock: dest.blockIndex ?? opts?.readingBlock ?? 0,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
    });
  } else if (state.canvasView === 'spread') {
    landingPage = clamp(state.activeSpreadPage);
  } else {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        readingBlock: opts?.readingBlock ?? 0,
        includePreviewOffset: true,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
    });
  }
  const resolved = sheetIndexForTargetPage(
    output.plan,
    landingPage,
    output.imposition.duplex_mode,
    output.imposition.reverse_manual_backs,
    output.outputPdfPages,
  );
  return {
    sheetIndex: resolved?.sheetIndex ?? null,
    spreadPage: landingPage,
  };
}

/** Read the user's latest turn at publication. The same sheet may have a different PDF index. */
export function showSheets(
  state: StudioState,
  output: RenderedSheets | null,
  opts?: ShowSheetsOptions,
) {
  const { imposedOutput: prior, activeSheetIndex } = state;
  let index = activeSheetIndex;
  let spreadPagePatch: { activeSpreadPage: number } | undefined;
  if (prior?.plan && output?.plan) {
    const before = prior.imposition;
    const after = output.imposition;
    const { sheetNum, side } = decodeOutputSide(
      index, prior.plan.total_sheets, before.duplex_mode, before.reverse_manual_backs,
    );
    index = encodeOutputSide(
      sheetNum, side, output.plan.total_sheets, after.duplex_mode, after.reverse_manual_backs,
    );
  } else if (!prior && output?.plan) {
    const landing = freshSheetLanding(state, output, opts);
    if (landing.sheetIndex !== null) index = landing.sheetIndex;
    if (landing.spreadPage !== null && landing.spreadPage !== state.activeSpreadPage) {
      spreadPagePatch = { activeSpreadPage: landing.spreadPage };
    }
  }
  return {
    imposedOutput: output,
    activeSheetIndex: output ? sheetIndex(index, output) : index,
    ...spreadPagePatch,
    reimposeOwed: false,
  };
}
