// polish candidate: printer-check, the polish topic of that id. This file and every
// `printerCheckPolish` call go away when the owner's pick lands as a core warning.
import { useSyncExternalStore } from 'react';
import type { ImpositionSpec } from '@/client/types';
import type { InspectorWarning } from './inspectorWarnings';

export type PrinterCheckPick = 'b' | 'c' | 'd';

const ATTRIBUTE = 'data-polish-printer-check';

function readPick(): PrinterCheckPick | null {
  const pick = document.documentElement.getAttribute(ATTRIBUTE);
  return pick === 'b' || pick === 'c' || pick === 'd' ? pick : null;
}

function subscribe(notify: () => void): () => void {
  const observer = new MutationObserver(notify);
  observer.observe(document.documentElement, { attributes: true, attributeFilter: [ATTRIBUTE] });
  return () => observer.disconnect();
}

/** The candidate on screen, kept live so the switcher changes the app without a reload. */
export function usePrinterCheckPolish(): PrinterCheckPick | null {
  return useSyncExternalStore(subscribe, readPick, () => null);
}

// polish candidate copy: plain English until the pick gets locale keys.
export const PRINTER_CHECK_COPY = {
  warn: 'Printer not checked. Pages may print off centre and front and back may not line up.',
  calm: 'Printer not checked yet.',
  unchecked: 'Not checked',
  button: 'Check printer',
  label: 'Printer',
  summary: (centre: string, back: string) => `centre ${centre} mm · back ${back} mm`,
};

/** Impose Options opens on the Center ΔX field, the first calibration control. */
export const PRINTER_CHECK_SELECTOR = '[data-testid="input-print-offset-x"]';

type Offsets = Pick<ImpositionSpec, 'print_offset_x_mm' | 'print_offset_y_mm' | 'back_offset_x_mm' | 'back_offset_y_mm'>;

/**
 * Stand-in for the future core `printer_checked` flag: a book whose four print offsets are all
 * 0 counts as never checked.
 */
export function printerNotChecked(imp: Offsets | undefined): boolean {
  return Boolean(imp) && !imp?.print_offset_x_mm && !imp?.print_offset_y_mm
    && !imp?.back_offset_x_mm && !imp?.back_offset_y_mm;
}

/**
 * The Craft Inspector row for the status bar and the Inspector. `b` and `c` count as a warning;
 * `d` is an informational note, which the Inspector lists under its notes and never counts.
 */
export function printerCheckWarning(pick: PrinterCheckPick | null, imp: Offsets | undefined): InspectorWarning | null {
  if (!pick || !printerNotChecked(imp)) return null;
  return {
    code: 'general',
    uiKind: 'printerCheck',
    message: pick === 'b' ? PRINTER_CHECK_COPY.warn : PRINTER_CHECK_COPY.calm,
    informational: pick === 'd',
  };
}
