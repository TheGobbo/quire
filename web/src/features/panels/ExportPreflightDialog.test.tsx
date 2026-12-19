// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { BookDiagnostics, ImpositionSpec, LayoutSpec, StructuredWarning } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { BASE_SIGNATURE_PLAN, makeTestImageDiagnostic, makeTestVolumeSettings } from '@/state/store/testFixtures';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import type { StudioStore } from '@/state/store/types';
import { StudioStoreContext } from '@/state/studioStore';
import { ExportPreflightDialog } from './ExportPreflightDialog';

// React only flushes act() updates where the environment says it supports them.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Findings = Pick<
  BookDiagnostics, 'image_warnings' | 'short_trailing_pages' | 'widows_and_orphans' | 'structured_warnings'
>;

const NONE: Findings = { image_warnings: [], short_trailing_pages: [], widows_and_orphans: [], structured_warnings: [] };

/** Two blurry images, a short chapter end and three lone lines. */
const USUAL: Findings = {
  ...NONE,
  image_warnings: [1, 2].map((i) => makeTestImageDiagnostic({
    asset_id: `images/plate-${i}.jpg`, severity: 'low', effective_dpi: 180,
  })),
  short_trailing_pages: [{ node_id: 1, title: 'The Harbour', page: 6, trailing_lines: 2 }],
  widows_and_orphans: [
    { kind: 'orphan', page: 3, node_id: 1 }, { kind: 'widow', page: 5, node_id: 1 }, { kind: 'widow', page: 7, node_id: 1 },
  ],
} as Findings;

const CLIPPED = {
  code: 'text_outside_trim',
  message: 'Text crosses the trim edge.',
  page: 3,
  informational: false,
  detail: { kind: 'text_outside_trim', sample: 'For everyone who read the first drafts', signatures: [1] },
} as StructuredWarning;

const cleanups: Array<() => void> = [];
afterEach(() => {
  while (cleanups.length) cleanups.pop()!();
});

const UNCHECKED = {
  code: 'printer_not_checked',
  message: 'Printed sheets only: the printer position is not checked.',
  informational: false,
  detail: { kind: 'printer_not_checked' },
} as StructuredWarning;

/**
 * A book with `findings`, printed with `imposition` on `layout`, and the check mounted over it.
 * Its printer is checked unless `imposition` says otherwise.
 */
async function openBook(
  findings: Findings,
  imposition: Partial<ImpositionSpec> = {},
  layout: Partial<LayoutSpec> = {},
) {
  let settings = makeTestVolumeSettings();
  settings.imposition = { ...settings.imposition, printer_checked: true, ...imposition };
  settings.layout = { ...settings.layout, ...layout };
  const base = createMockClient();
  const client = createMockClient({
    getVolumeSettings: async () => settings,
    setImposition: async (_volume, patch) => {
      settings = applyOptimisticImposition(settings, patch);
      settings = { ...settings, state_version: settings.state_version + 1 };
      return settings;
    },
    // The core drops the printer warning once the printer is checked.
    compileBook: async (volId, opts) => {
      const out = await base.compileBook(volId, opts);
      const structured_warnings = (findings.structured_warnings ?? []).filter(
        (w) => w.code !== 'printer_not_checked' || !settings.imposition.printer_checked,
      );
      return {
        ...out,
        diagnostics: { ...out.diagnostics, ...findings, structured_warnings, signature_plan: BASE_SIGNATURE_PLAN },
      };
    },
    // The core reports a signature's sheet findings, an unchecked printer among them, in its file.
    imposePdf: async (volId, signature) => {
      const out = await base.imposePdf(volId, signature);
      const sheet = (findings.structured_warnings ?? []).filter(
        (w) => w.code === 'printer_not_checked' && !settings.imposition.printer_checked,
      );
      return { ...out, structured_warnings: [...(out.structured_warnings ?? []), ...sheet] };
    },
    exportAllSignaturesZip: async (volId) => {
      const out = await base.exportAllSignaturesZip(volId);
      const sheet = (findings.structured_warnings ?? []).filter(
        (w) => w.code === 'printer_not_checked' && !settings.imposition.printer_checked,
      );
      return { ...out, structured_warnings: [...out.structured_warnings, ...sheet] };
    },
  });
  const triggerDownload = vi.fn();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <ExportPreflightDialog />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  cleanups.push(() => {
    act(() => root.unmount());
    handle.dispose();
    document.body.innerHTML = '';
  });
  const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const text = (id: string) => byTestId(id)?.textContent ?? null;
  const dialog = () => byTestId('export-preflight-dialog');
  /** What the check says, read the way the user reads it. */
  const read = () => {
    const el = dialog();
    if (!el) return null;
    const rows = [...el.querySelectorAll('dt')].map((dt) => [dt.textContent, dt.nextElementSibling?.firstElementChild?.textContent]);
    return {
      title: document.getElementById(el.getAttribute('aria-labelledby') ?? '')?.textContent,
      file: document.getElementById(el.getAttribute('aria-describedby') ?? '')?.textContent,
      sections: [...el.querySelectorAll('h3')].map((h) => h.textContent),
      rows: Object.fromEntries(rows),
      highlight: text('preflight-highlight'),
      findings: [...(byTestId('preflight-findings')?.querySelectorAll('li') ?? [])].map((li) => li.textContent),
      problems: [...(byTestId('preflight-problems')?.querySelectorAll('li') ?? [])].map((li) => li.textContent),
      change: [...el.querySelectorAll<HTMLElement>('[data-testid^="preflight-change-"]')]
        .map((b) => b.dataset.testid?.replace('preflight-change-', '')),
      inspect: text('preflight-inspect'),
      download: text('preflight-download-anyway'),
    };
  };
  const request = (run: (s: StudioStore) => Promise<unknown>) => act(async () => void await run(store.getState()));
  return { store, triggerDownload, byTestId, read, request };
}

const SHEET_ROWS = {
  Sides: 'Both sides, flip on short edge',
  Paper: 'A4 landscape (297\u00a0×\u00a0210\u00a0mm)',
  Fold: 'Folio (2 pages per side)',
  Printer: 'Paper\u00a0middle\u00a00\u00a0/\u00a00\u00a0mm · Back\u00a00\u00a0/\u00a00\u00a0mm',
};
const USUAL_FINDINGS = [
  '2images that may print blurry',
  '1chapter that ends with only a few lines',
  '3lines left alone at a page break',
];

describe('the check before a Print Sheets PDF', () => {
  it('confirms the print choices of a usual book and counts each kind of finding once', async () => {
    const book = await openBook(USUAL);
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.triggerDownload).not.toHaveBeenCalled();
    expect(book.read()).toEqual({
      title: 'Check before you print',
      file: 'Print Sheets PDF, 2 sheets',
      sections: ['Your print choices', 'Craft Inspector still shows'],
      rows: SHEET_ROWS,
      highlight: null,
      findings: USUAL_FINDINGS,
      problems: [],
      change: ['sides', 'paper', 'fold', 'printer'],
      inspect: 'Open Craft Inspector',
      download: 'Download',
    });
    await act(async () => book.byTestId('preflight-download-anyway')!.click());
    await vi.waitFor(() => expect(book.triggerDownload).toHaveBeenCalledTimes(1));
    expect(book.triggerDownload.mock.calls[0]?.[1]).toMatch(/-imposed-a4\.pdf$/);
    expect(book.read()).toBeNull();
  });

  it('opens for a clean book too, with only the print choices and Download', async () => {
    const book = await openBook(NONE);
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.triggerDownload).not.toHaveBeenCalled();
    expect(book.read()).toMatchObject({
      title: 'Check before you print',
      sections: ['Your print choices'],
      rows: SHEET_ROWS,
      highlight: null,
      findings: [],
      change: ['sides', 'paper', 'fold', 'printer'],
      inspect: null,
      download: 'Download',
    });
  });

  it.each([
    [{ duplex_mode: 'fronts_only', reverse_manual_backs: true }, 'Fronts only',
      'This file has one side of each sheet. Download the backs separately.'],
    [{ duplex_mode: 'backs_only', reverse_manual_backs: false }, 'Backs only',
      'This file has one side of each sheet. Download the fronts separately.'],
    [{ duplex_mode: 'backs_only', reverse_manual_backs: true }, 'Backs only',
      'This file has one side of each sheet. Download the fronts separately. ' +
      'The backs come in reverse order, to match the stack as it comes out of the printer.'],
    [{ duplex_mode: 'manual_duplex', flip_edge: 'long_edge', reverse_manual_backs: false },
      'Both sides by hand, flip on long edge',
      'Print the fronts first, put the stack back in the printer, then print the backs.'],
    [{ duplex_mode: 'manual_duplex', reverse_manual_backs: true }, 'Both sides by hand, flip on short edge',
      'Print the fronts first, put the stack back in the printer, then print the backs. ' +
      'The backs come in reverse order, to match the stack as it comes out of the printer.'],
    [{ duplex_mode: 'duplex', reverse_manual_backs: true }, 'Both sides, flip on short edge', null],
  ] as const)('highlights what %o asks of the printer', async (imposition, sides, highlight) => {
    const book = await openBook(NONE, imposition);
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.read()).toMatchObject({ rows: { ...SHEET_ROWS, Sides: sides }, highlight });
  });

  it('names a blocking problem first, under its own heading, and offers no download', async () => {
    const book = await openBook({ ...USUAL, structured_warnings: [CLIPPED] });
    await book.request((s) => s.requestExportPdf('imposed'));
    const check = book.read();
    expect(check).toMatchObject({
      title: 'Text would be cut off',
      sections: ['Fix this first', 'Craft Inspector still shows'],
      rows: {},
      highlight: null,
      findings: USUAL_FINDINGS,
      change: [],
      inspect: 'Open Craft Inspector',
      download: null,
    });
    expect(check?.problems).toHaveLength(1);
    expect(check?.problems[0]).toContain('For everyone who read the first drafts');
  });

  it('counts an unchecked printer once among the findings when a blocker hides the Printer row', async () => {
    const book = await openBook({ ...NONE, structured_warnings: [CLIPPED, UNCHECKED] }, { printer_checked: false });
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.read()).toMatchObject({
      title: 'Text would be cut off',
      rows: {},
      findings: ['1layout or binding warning'],
    });
  });

  it.each([
    ['sides', 'Sides', 'select-duplex-mode-dialog', 'imposeOptions'],
    ['paper', 'Paper', 'select-sheet-preset-dialog', 'pagePaper'],
    ['fold', 'Fold', 'select-impose-format-dialog', 'pagePaper'],
    ['printer', 'Printer', 'input-print-offset-x', 'imposeOptions'],
  ] as const)('Change beside %s points the dialog that holds that setting at it and keeps the way back', async (row, label, control, dialog) => {
    const book = await openBook(USUAL);
    await book.request((s) => s.requestExportPdf('imposed'));
    const button = book.byTestId(`preflight-change-${row}`)!;
    expect(document.getElementById(button.getAttribute('aria-describedby') ?? '')?.textContent).toBe(label);
    await act(async () => button.click());
    expect(book.read()).toBeNull();
    expect(book.store.getState().spotlight?.selector).toBe(`[data-testid="${control}"]`);
    expect(book.store.getState().activeModal).toEqual({ kind: dialog, returnToPrintCheck: true });
  });

  it('comes back with the new paper after Change and Page & Paper close', async () => {
    const book = await openBook(USUAL);
    await book.request((s) => s.requestExportPdf('imposed'));
    await act(async () => book.byTestId('preflight-change-fold')!.click());
    expect(book.read()).toBeNull();
    await book.request((s) => s.updateImposition({ format: 'quarto' }));
    await book.request(async (s) => s.setPagePaperOpen(false));
    await vi.waitFor(() => expect(book.read()?.rows.Fold).toMatch(/^Quarto/));
    expect(book.triggerDownload).not.toHaveBeenCalled();
  });

  it('comes back with the new choices after Change and Impose & Sewing Options close', async () => {
    const book = await openBook(USUAL);
    await book.request((s) => s.requestExportPdf('imposed'));
    await act(async () => book.byTestId('preflight-change-sides')!.click());
    expect(book.read()).toBeNull();
    expect(book.store.getState().ribbonTab).toBe('impose');
    expect(book.store.getState().activeModal).toEqual({ kind: 'imposeOptions', returnToPrintCheck: true });
    // The Signatures Map can come between; the way back still ends at the check.
    act(() => book.store.getState().setSignaturesDialogOpen(true, { returnToImposeOptions: true }));
    act(() => book.store.getState().setSignaturesDialogOpen(false));
    expect(book.store.getState().activeModal).toEqual({ kind: 'imposeOptions', returnToPrintCheck: true });
    await book.request((s) => s.updateImposition({ duplex_mode: 'fronts_only' }));
    await book.request(async (s) => s.setImposeOptionsOpen(false));
    await vi.waitFor(() => expect(book.read()?.rows.Sides).toBe('Fronts only'));
    expect(book.read()?.highlight).toBe('This file has one side of each sheet. Download the backs separately.');
    expect(book.triggerDownload).not.toHaveBeenCalled();
    await act(async () => book.byTestId('preflight-download-anyway')!.click());
    await vi.waitFor(() => expect(book.triggerDownload).toHaveBeenCalledTimes(1));
    expect(book.triggerDownload.mock.calls[0]?.[1]).toMatch(/-imposed-fronts-a4\.pdf$/);
  });

  it('reads a checked printer as its four offsets, with their signs', async () => {
    const book = await openBook(NONE, {
      print_offset_x_mm: 0, print_offset_y_mm: 1, back_offset_x_mm: 0.5, back_offset_y_mm: -0.25,
    });
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.read()?.rows.Printer).toBe('Paper\u00a0middle\u00a00\u00a0/\u00a0+1.0\u00a0mm · Back\u00a0+0.5\u00a0/\u00a0\u22120.25\u00a0mm');
    expect(book.byTestId('preflight-change-printer')?.textContent).toBe('Change');
  });

  it('names an unchecked printer once, in its own row, and Check printer opens Paper middle ΔX', async () => {
    const book = await openBook({ ...USUAL, structured_warnings: [UNCHECKED] }, { printer_checked: false });
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.read()).toMatchObject({
      sections: ['Your print choices', 'Craft Inspector still shows'],
      rows: { ...SHEET_ROWS, Printer: 'Not checked' },
      findings: USUAL_FINDINGS,
      change: ['sides', 'paper', 'fold', 'printer'],
      inspect: 'Open Craft Inspector',
      download: 'Download',
    });
    const check = book.byTestId('preflight-change-printer')!;
    expect(check.textContent).toBe('Check printer');
    await act(async () => check.click());
    expect(book.read()).toBeNull();
    expect(book.store.getState().spotlight?.selector).toBe('[data-testid="input-print-offset-x"]');
    expect(book.store.getState().activeModal).toEqual({ kind: 'imposeOptions', returnToPrintCheck: true });
  });

  it('counts an unchecked printer that is the only finding, and still offers the Craft Inspector', async () => {
    const book = await openBook({ ...NONE, structured_warnings: [UNCHECKED] }, { printer_checked: false });
    await book.request((s) => s.requestExportPdf('imposed'));
    expect(book.read()).toMatchObject({
      sections: ['Your print choices'],
      findings: [],
      inspect: 'Open Craft Inspector',
    });
  });

  it('does not come back when Impose & Sewing Options were opened on their own', async () => {
    const book = await openBook(USUAL);
    act(() => book.store.getState().setImposeOptionsOpen(true));
    await book.request(async (s) => s.setImposeOptionsOpen(false));
    expect(book.store.getState().exportPreflight).toBeNull();
    expect(book.read()).toBeNull();
  });
});

describe('the check before a Signatures Map download', () => {
  it.each([
    ['one signature', (s: StudioStore) => s.downloadSignaturePdf(1), 'Signature 1 PDF, 2 sheets', true],
    ['the ZIP', (s: StudioStore) => s.downloadAllSignaturesZip(), 'All signatures (ZIP), 2 sheets', false],
  ] as const)('shows %s in the same layout, without Change', async (_name, run, file, scope) => {
    const book = await openBook(USUAL);
    await book.request(run);
    expect(book.triggerDownload).not.toHaveBeenCalled();
    expect(book.read()).toMatchObject({
      title: 'Check before you print',
      file,
      sections: ['Your print choices', 'Craft Inspector still shows'],
      rows: SHEET_ROWS,
      findings: USUAL_FINDINGS,
      change: [],
      download: 'Download',
    });
    // A single signature's findings also come from the rest of the book.
    expect(book.byTestId('preflight-findings')?.textContent?.includes('Signature and book')).toBe(scope);
  });

  it('lets an unchecked printer be checked, closing the Signatures Map first', async () => {
    const book = await openBook({ ...NONE, structured_warnings: [UNCHECKED] }, { printer_checked: false });
    act(() => book.store.getState().setSignaturesDialogOpen(true));
    await book.request((s) => s.downloadSignaturePdf(1));
    expect(book.read()).toMatchObject({ rows: { Printer: 'Not checked' }, change: ['printer'] });
    await act(async () => book.byTestId('preflight-change-printer')!.click());
    expect(book.read()).toBeNull();
    expect(book.store.getState().spotlight?.selector).toBe('[data-testid="input-print-offset-x"]');
    expect(book.store.getState().activeModal).toEqual({
      kind: 'imposeOptions', returnToPrintCheck: true, delivery: { type: 'signature', signatureIndex: 1 },
    });
  });

  it.each([
    ['one signature', (s: StudioStore) => s.downloadSignaturePdf(1), /sig1/],
    ['the ZIP', (s: StudioStore) => s.downloadAllSignaturesZip(), /\.zip$/],
  ] as const)('comes back to %s once the printer is checked', async (_name, run, file) => {
    const book = await openBook({ ...NONE, structured_warnings: [UNCHECKED] }, { printer_checked: false });
    act(() => book.store.getState().setSignaturesDialogOpen(true));
    await book.request(run);
    await act(async () => book.byTestId('preflight-change-printer')!.click());
    await book.request((s) => s.updateImposition({ printer_checked: true }));
    await book.request(async (s) => s.setImposeOptionsOpen(false));
    await vi.waitFor(() => expect(book.triggerDownload).toHaveBeenCalledTimes(1));
    expect(book.triggerDownload.mock.calls[0]![1]).toMatch(file);
    expect(book.read()).toBeNull();
  });

  it('reopens the Signatures Map when the signature asked for no longer exists', async () => {
    // Checking the printer can also change the fold, leaving fewer signatures than before.
    const book = await openBook(NONE);
    await book.request((s) => s.downloadSignaturePdf(BASE_SIGNATURE_PLAN.sheets_per_sig.length + 1));
    expect(book.triggerDownload).not.toHaveBeenCalled();
    expect(book.read()).toBeNull();
    expect(book.store.getState().activeModal).toMatchObject({ kind: 'signatures' });
  });

  it('still downloads at once when there is nothing to show', async () => {
    const book = await openBook(NONE);
    await book.request((s) => s.downloadSignaturePdf(1));
    expect(book.read()).toBeNull();
    expect(book.triggerDownload).toHaveBeenCalledTimes(1);
  });
});

describe('the check before a Reading PDF', () => {
  it('shows only the page size and the findings', async () => {
    const book = await openBook(USUAL);
    await book.request((s) => s.requestExportPdf('reading'));
    expect(book.triggerDownload).not.toHaveBeenCalled();
    expect(book.read()).toEqual({
      title: 'Check before you download',
      file: 'Reading PDF, 8 pp',
      sections: ['Craft Inspector still shows'],
      rows: { 'Page size': expect.stringMatching(/^\d+\u00a0×\u00a0\d+\u00a0mm$/) },
      highlight: null,
      findings: USUAL_FINDINGS,
      problems: [],
      change: [],
      inspect: 'Open Craft Inspector',
      download: 'Download',
    });
  });

  it('names a Fit page by its printed size alone', async () => {
    const book = await openBook(USUAL, {}, { page_size: 'fit_sheet', trim_width_mm: 148.5, trim_height_mm: 210 });
    await book.request((s) => s.requestExportPdf('reading'));
    expect(book.read()?.rows).toEqual({ 'Page size': '148.5\u00a0×\u00a0210\u00a0mm' });
  });

  it('does not open when there is nothing to show', async () => {
    const book = await openBook(NONE);
    await book.request((s) => s.requestExportPdf('reading'));
    expect(book.read()).toBeNull();
    expect(book.triggerDownload).toHaveBeenCalledTimes(1);
  });

  it('does not open for an unchecked printer: the Reading PDF is not printed on sheets', async () => {
    const book = await openBook({ ...NONE, structured_warnings: [UNCHECKED] }, { printer_checked: false });
    await book.request((s) => s.requestExportPdf('reading'));
    expect(book.read()).toBeNull();
    expect(book.triggerDownload).toHaveBeenCalledTimes(1);
  });
});
