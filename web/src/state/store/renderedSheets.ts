import type { ImposedOutput, VolumeSettingsView } from '@/client/types';
import {
  compileLandingPage,
  selectionPageInput,
  sheetIndexForTargetPage,
} from '@/features/canvas/readingSync';
import { decodeOutputSide, encodeOutputSide } from '@/features/canvas/spreadMath';
import type { NavAuthority, StudioState } from './types';

/** The controls can move on before the next PDF arrives. Keep its pass and guides with the ink,
 * and the version they came from: a newer committed setting retires the sheets by itself. */
export type RenderedSheets = ImposedOutput &
  Pick<VolumeSettingsView, 'state_version' | 'imposition' | 'imposition_summary'>;

/** Lightweight sheet metadata retained across Low Memory `pdfBytes` release (zero PDF bytes). */
export interface ImposedSheetsMeta {
  volumeId: number;
  plan: NonNullable<RenderedSheets['plan']>;
  imposition: RenderedSheets['imposition'];
  outputPdfPages?: RenderedSheets['outputPdfPages'];
  /**
   * True once a later imposition-invalidating write committed without rendering new sheets.
   * Stale metadata remains valid for historical `activeSheetIndex` remapping in `imposePrepared`
   * because its rendered geometry still describes the prior pass, but is never used as a current
   * navigation source in `syncReadingPosition`.
   */
  stale: boolean;
}

export type PriorSheets = Pick<RenderedSheets, 'plan' | 'imposition' | 'outputPdfPages'>;

export function renderedSheets(
  { state_version, imposition, imposition_summary }: VolumeSettingsView,
  output: ImposedOutput,
): RenderedSheets {
  return { ...output, state_version, imposition, imposition_summary };
}

export function sheetIndex(index: number, output: ImposedOutput) {
  return output.outputPdfPages ? Math.max(0, Math.min(index, output.outputPdfPages - 1)) : index;
}

export interface ShowSheetsOptions {
  readingBlock?: number;
  navAuthority?: NavAuthority | null;
  bookOpeningUntouched?: boolean;
  /**
   * Fallback prior sheet metadata used when Low Memory mode released `state.imposedOutput`
   * (either before an auto-impose started or mid-flight) while Print still owns navigation.
   */
  priorSheets?: PriorSheets | null;
  /** Reports whether `showSheets` remapped prior sheets or landed on a resolved sheet. */
  onResolved?: (outcome: { remapped: boolean; sheetResolved: boolean }) => void;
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
  const prior = state.imposedOutput ?? opts?.priorSheets ?? null;
  const auth = opts?.navAuthority?.volumeId === state.activeVolumeId ? opts.navAuthority : null;
  const pendingNonImposedLanding =
    Boolean(auth && auth.kind !== 'imposed' && !auth.synced.imposed);
  const { activeSheetIndex } = state;
  let index = activeSheetIndex;
  let spreadPagePatch: { activeSpreadPage: number } | undefined;
  let remapped = false;
  let sheetResolved = false;

  const remapPrior = () => {
    if (!prior?.plan || !output?.plan) return;
    const before = prior.imposition;
    const after = output.imposition;
    const { sheetNum, side } = decodeOutputSide(
      index, prior.plan.total_sheets, before.duplex_mode, before.reverse_manual_backs,
    );
    index = encodeOutputSide(
      sheetNum, side, output.plan.total_sheets, after.duplex_mode, after.reverse_manual_backs,
    );
    remapped = true;
  };

  if (output?.plan && (!prior?.plan || pendingNonImposedLanding)) {
    const landing = freshSheetLanding(state, output, opts);
    if (landing.sheetIndex !== null) {
      index = landing.sheetIndex;
      sheetResolved = true;
      if (
        (!prior?.plan || !auth?.synced.spread) &&
        landing.spreadPage !== null &&
        landing.spreadPage !== state.activeSpreadPage
      ) {
        spreadPagePatch = { activeSpreadPage: landing.spreadPage };
      }
    } else if (prior?.plan) {
      // Target page is still omitted (e.g. outside `page_range`): remap the displayed sheet
      // without acknowledging `synced.imposed` so restoring the range lands on the target.
      remapPrior();
    } else if (landing.spreadPage !== null && landing.spreadPage !== state.activeSpreadPage) {
      spreadPagePatch = { activeSpreadPage: landing.spreadPage };
    }
  } else if (prior?.plan && output?.plan) {
    remapPrior();
    sheetResolved = true;
  }

  opts?.onResolved?.({ remapped, sheetResolved });
  return {
    imposedOutput: output,
    activeSheetIndex: output ? sheetIndex(index, output) : index,
    ...spreadPagePatch,
    reimposeOwed: false,
  };
}
