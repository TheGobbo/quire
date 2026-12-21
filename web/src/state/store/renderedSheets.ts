import type { ImposedOutput, VolumeSettingsView } from '@/client/types';
import {
  compileLandingPage,
  selectionPageInput,
  sheetIndexForTargetPage,
} from '@/features/canvas/readingSync';
import { decodeOutputSide, encodeOutputSide } from '@/features/canvas/spreadMath';
import type { NavAuthority, StudioState } from './types';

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
  navAuthority?: NavAuthority | null;
  bookOpeningUntouched?: boolean;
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
  const auth = opts?.navAuthority?.volumeId === state.activeVolumeId ? opts.navAuthority : null;
  let landingPage: number;
  if (auth?.kind === 'spread' || auth?.kind === 'imposed') {
    landingPage = clamp(state.activeSpreadPage);
  } else if (auth?.kind === 'preview') {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        readingBlock: 0,
        includePreviewOffset: true,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
      openingUntouched: opts?.bookOpeningUntouched,
    });
  } else if (auth?.kind === 'chapter_pick') {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        readingBlock: 0,
        includePreviewOffset: false,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
      openingUntouched: opts?.bookOpeningUntouched,
    });
  } else if (auth?.kind === 'text') {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        readingBlock: opts?.readingBlock ?? 0,
        includePreviewOffset: false,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
      openingUntouched: opts?.bookOpeningUntouched,
    });
  } else if (state.canvasView === 'spread') {
    landingPage = clamp(state.activeSpreadPage);
  } else {
    landingPage = compileLandingPage({
      ...selectionPageInput(state, {
        readingBlock: opts?.readingBlock ?? 0,
        includePreviewOffset: false,
      }),
      volumeId: state.activeVolumeId,
      activeSpreadPage: state.activeSpreadPage,
      preservePage: false,
      openingUntouched: opts?.bookOpeningUntouched,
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
