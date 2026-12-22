// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import type { QSelectOption, QSegmentedOption } from '@/ui';
import { buildImposeOptionsSections } from '@/features/imposeOptions/imposeOptions.options';
import { defaultTranslator, I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { applyOptimisticImposition } from '@/state/store/helpers';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { StudioStoreContext } from '@/state/studioStore';
import { PrintTab } from './PrintTab';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount(source: 'manuscript' | 'pdf' = 'manuscript') {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  vi.mocked(client.setImposition).mockImplementation(async (_volume, patch) => {
    const saved = applyOptimisticImposition(store.getState().volumeSettings!, patch);
    return { ...saved, state_version: saved.state_version + 1 };
  });
  await store.getState().connectClient();
  if (source === 'pdf') await store.getState().importPdf(makeFile('book.pdf', [0x25, 0x50]));
  else await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <PrintTab />
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  return { store, ribbon: host.querySelector<HTMLElement>('[data-testid="ribbon-panel-print"]')! };
}

/** The Impose Options fields for the printer, with the dialog's own option words. */
function dialogPrinterFields() {
  const noop = () => {};
  const duplex = buildImposeOptionsSections({
    bounds: TEST_CONTRACT_BOUNDS.imposition,
    summary: null,
    stackSheets: 500,
    stackMm: 52.5,
    stackNote: null,
    t: defaultTranslator.t,
    formatNumber: defaultTranslator.formatNumber,
    onEditStack: noop,
    onCaliperChange: noop,
    outputHeld: false,
    onDownloadCalibrationSheet: noop,
    onPrinterTrue: noop,
  }).find((section) => section.id === 'duplex')!;
  const field = (id: string) => duplex.items.find((item) => 'id' in item && item.id === id)!;
  const labels = (id: string) =>
    (field(id) as { options: readonly (QSelectOption | QSegmentedOption)[] }).options.map((o) => [o.value, o.label]);
  return { mode: labels('duplex_mode'), edge: labels('flip_edge') };
}

describe('the Print ribbon', () => {
  it('leaves the mark switches and the calibration sheet to Impose Options', async () => {
    const { ribbon } = await mount();
    expect(ribbon.querySelectorAll('[data-q-slot="switch"], [role="switch"]')).toHaveLength(0);
    expect(ribbon.textContent).not.toMatch(/calibration/i);
    const groups = [...ribbon.querySelectorAll('[data-q-slot="ribbon-group-label"]')].map((el) => el.textContent);
    expect(groups).toEqual(['Sheet', 'Printer', 'Binding', 'Print Output']);
  });

  it('leads the Sheet group with a full Page & Paper command, for a manuscript and for a PDF', async () => {
    for (const source of ['manuscript', 'pdf'] as const) {
      const { store, ribbon } = await mount(source);
      await act(async () => store.getState().setRibbonTab('print'));
      const label = [...ribbon.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-group-label"]')]
        .find((el) => el.textContent === 'Sheet')!;
      // The command replaces the launcher in the label row, and the fields after it all stay.
      expect(label.querySelector('button'), source).toBeNull();
      const [command, fields] = label.previousElementSibling!.children as unknown as HTMLElement[];
      expect(command.dataset, source).toMatchObject({ testid: 'ribbon-impose-page-paper', qVariant: 'ribbon' });
      expect(command.getAttribute('aria-label'), source).toBe('Page & Paper');
      for (const field of ['select-sheet-preset', 'sheet-orientation-portrait', 'sheet-orientation-landscape', 'select-impose-format']) {
        expect(fields.querySelector(`[data-testid="${field}"]`), `${source} ${field}`).not.toBeNull();
      }
      await act(async () => command.click());
      expect(store.getState().activeModal?.kind, source).toBe('pagePaper');
      expect(store.getState().ribbonTab, source).toBe('print');
    }
  });

  it('names the page size on Page & Paper for a manuscript, and never one a PDF does not have', async () => {
    const { t } = defaultTranslator;
    const tip = (ribbon: HTMLElement) =>
      ribbon.querySelector<HTMLElement>('[data-testid="ribbon-impose-page-paper"]')!.dataset.qTip;
    const { store, ribbon } = await mount();
    const { trim_width_mm: w, trim_height_mm: h } = store.getState().volumeSettings!.layout;
    const size = t('pane.pdfSize', { w: String(w), h: String(h) }).replaceAll(' ', '\u00a0');
    expect(tip(ribbon)).toBe(`${t('tip.pagePaper')} · ${size}`);
    const pdf = await mount('pdf');
    // A PDF's settings carry a default layout too, so the tip has to leave it out.
    expect(pdf.store.getState().volumeSettings!.layout.trim_width_mm).toBe(w);
    expect(tip(pdf.ribbon)).toBe(t('tip.pagePaper'));
  });

  it('opens Impose Options on Printer & duplex from the Printer group and keeps the Print tab', async () => {
    const { store, ribbon } = await mount();
    await act(async () => store.getState().setRibbonTab('print'));
    const printer = [...ribbon.querySelectorAll<HTMLElement>('[data-q-slot="ribbon-group-label"]')]
      .find((label) => label.textContent === 'Printer')!.parentElement!;
    const launcher = printer.querySelector<HTMLElement>('[data-testid="ribbon-printer-options"]')!;
    expect(launcher.getAttribute('aria-label')).toBe('Printer & duplex');
    await act(async () => launcher.click());
    expect(store.getState().activeModal?.kind).toBe('imposeOptions');
    // The spotlight names the printer mode, so the dialog opens on the section that holds it.
    expect(store.getState().spotlight?.selector).toBe('[data-testid="select-duplex-mode-dialog"]');
    expect(store.getState().ribbonTab).toBe('print');
  });

  it('edits the printer settings Impose Options edits, in the same words', async () => {
    const { store, ribbon } = await mount();
    const { mode, edge } = dialogPrinterFields();
    const radios = [...ribbon.querySelectorAll<HTMLElement>('[data-testid="select-flip-edge"] [role="radio"]')];
    expect(radios.map((r) => r.textContent)).toEqual(edge.map(([, label]) => label));
    for (const [index, [value]] of edge.entries()) {
      await act(async () => radios[index]!.click());
      expect(store.getState().volumeSettings!.imposition.flip_edge).toBe(value);
    }
    // The select names each mode with the dialog's word for it, whichever one the book has.
    const select = ribbon.querySelector<HTMLElement>('[data-testid="select-duplex-mode"]')!;
    for (const [value, label] of mode) {
      await act(async () => void store.getState().updateImposition({ duplex_mode: value as never }));
      expect(select.textContent).toContain(label);
    }
  });
});
