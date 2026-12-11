import type { DuplexMode } from '@/client/types';
import { type FitMode, fitScale, type Size, type StagePad } from './canvasHooks';
import { decodeOutputSide, encodeOutputSide } from './spreadMath';

/** Space between the two sides, in CSS px. It also holds the second side's label when stacked. */
export const SHEET_SIDE_GAP = 16;

/**
 * `single`: one side of the sheet. `row`: front and back side by side. `column`: front above
 * back.
 */
export type SheetSidesArrangement = 'single' | 'row' | 'column';

export interface SheetSidesInput {
  stage: Size;
  /** One side of the sheet, in PDF points. */
  sheet: Size;
  pad: StagePad;
  mode: FitMode;
  zoom: number;
  phone: boolean;
  lowMemory: boolean;
  duplexMode: DuplexMode;
}

export interface SheetSidesLayout {
  arrangement: SheetSidesArrangement;
  /** CSS px per PDF point for each side shown. */
  scale: number;
}

/**
 * Shows the front and back of the sheet together only when that costs nothing: each side keeps
 * the scale it would have alone. A portrait sheet on a wide stage usually fits side by side, a
 * landscape sheet on a tall stage usually fits stacked. A phone, the low-memory profile (two
 * canvases), a zoom other than Fit, and a PDF with one side per sheet always show one side.
 */
export function sheetSidesLayout(input: SheetSidesInput): SheetSidesLayout {
  const { stage, sheet, pad, mode, zoom } = input;
  const single = fitScale(stage, sheet, pad, zoom, mode);
  const twoSided = input.duplexMode === 'duplex' || input.duplexMode === 'manual_duplex';
  if (input.phone || input.lowMemory || mode !== 'spread' || !twoSided || single <= 0) {
    return { arrangement: 'single', scale: single };
  }
  const row = fitScale(
    { width: stage.width - SHEET_SIDE_GAP, height: stage.height },
    { width: sheet.width * 2, height: sheet.height },
    pad,
    zoom,
    mode,
  );
  const column = fitScale(
    { width: stage.width, height: stage.height - SHEET_SIDE_GAP },
    { width: sheet.width, height: sheet.height * 2 },
    pad,
    zoom,
    mode,
  );
  const preferred: SheetSidesArrangement[] =
    sheet.height >= sheet.width ? ['row', 'column'] : ['column', 'row'];
  const free = preferred.find((a) => (a === 'row' ? row : column) >= single);
  return { arrangement: free ?? 'single', scale: single };
}

/**
 * The output PDF pages (0-based) holding the front and back of the sheet shown at `pdfSideIdx`.
 * Duplex output interleaves them; manual duplex prints every front, then the backs, reversed when
 * `reverseManualBacks` is on. Null when the PDF does not hold both sides of that sheet.
 */
export function sheetSidePages(
  pdfSideIdx: number,
  totalSheets: number,
  numPages: number,
  duplexMode: DuplexMode,
  reverseManualBacks: boolean,
): { sheetNum: number; front: number; back: number } | null {
  if (duplexMode !== 'duplex' && duplexMode !== 'manual_duplex') return null;
  const { sheetNum } = decodeOutputSide(pdfSideIdx, totalSheets, duplexMode, reverseManualBacks);
  const front = encodeOutputSide(sheetNum, 'front', totalSheets, duplexMode, reverseManualBacks);
  const back = encodeOutputSide(sheetNum, 'back', totalSheets, duplexMode, reverseManualBacks);
  if (front >= numPages || back >= numPages) return null;
  return { sheetNum, front, back };
}

/**
 * The output PDF page to show after stepping `delta` whole sheets from `pdfSideIdx`, keeping the
 * same side. Null at either end of the book.
 */
export function stepSheet(
  pdfSideIdx: number,
  delta: -1 | 1,
  totalSheets: number,
  numPages: number,
  duplexMode: DuplexMode,
  reverseManualBacks: boolean,
): number | null {
  const { sheetNum, side } = decodeOutputSide(
    pdfSideIdx,
    totalSheets,
    duplexMode,
    reverseManualBacks,
  );
  const next = sheetNum + delta;
  if (next < 1 || next > totalSheets) return null;
  const idx = encodeOutputSide(next, side, totalSheets, duplexMode, reverseManualBacks);
  return idx < numPages ? idx : null;
}
