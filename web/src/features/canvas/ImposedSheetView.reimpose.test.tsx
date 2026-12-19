// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { holdsCanvasImpose } from '@/state/store/helpers';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import type { StudioModal } from '@/state/store/types';
import { StudioStoreContext } from '@/state/studioStore';
import { ImposedSheetView } from './ImposedSheetView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock('./PdfPageCanvas', () => ({
  usePdfDocument: (pdfBytes: Uint8Array | null) => ({
    doc: pdfBytes ? ({ numPages: 2 } as unknown) : null,
    numPages: pdfBytes ? 2 : 0,
    error: null,
  }),
  usePdfPageSize: () => ({ width: 841.89, height: 595.28 }),
  PdfPageCanvas: () => createElement('canvas'),
}));

const SHEET_DIALOGS: StudioModal[] = [
  { kind: 'imposeOptions' },
  { kind: 'signatures' },
  { kind: 'pagePaper' },
  { kind: 'bookOptions' },
  { kind: 'pageDesign', target: { kind: 'title_page' } },
  { kind: 'assets', returnToBookOptions: false },
];

it('holds new sheets while a dialog that changes the sheets or their pages is open, and only then', () => {
  for (const modal of SHEET_DIALOGS) expect(holdsCanvasImpose({ activeModal: modal }), modal.kind).toBe(true);
  expect(holdsCanvasImpose({ activeModal: null })).toBe(false);
  for (const modal of [{ kind: 'exportManuscript' }, { kind: 'preset' }, { kind: 'replaceSource' }] as const) {
    expect(holdsCanvasImpose({ activeModal: modal }), modal.kind).toBe(false);
  }
});

it.each(['pagePaper', 'imposeOptions', 'signatures'] as const)(
  'lost sheets re-impose once %s closes, never behind it',
  async (kind) => {
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    const handle = createStudioStore({
      createClient: async () => createMockClient(), localStorage: null, sessionStorage: null, triggerDownload: vi.fn(),
    });
    const { store } = handle;
    try {
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('sheets.epub', [0x50, 0x4b, 0x03, 0x04]));
      store.getState().setRibbonTab('print');
      const sheets = await store.getState().imposeActiveVolume();
      expect(sheets).not.toBeNull();
      const impose = vi.fn(async () => null);
      store.setState({ imposeActiveVolume: impose });
      await act(async () => root.render(
        <I18nProvider initialLocale="en">
          <StudioStoreContext.Provider value={store}>
            <ImposedSheetView />
          </StudioStoreContext.Provider>
        </I18nProvider>,
      ));
      expect(impose).not.toHaveBeenCalled();

      // The dialog changes a setting that retires the sheets on screen.
      await act(async () => store.setState({ activeModal: { kind } }));
      await act(async () => store.setState({ imposedOutput: null }));
      expect(impose).not.toHaveBeenCalled();

      await act(async () => store.setState({ activeModal: null }));
      expect(impose).toHaveBeenCalledOnce();
    } finally {
      act(() => root.unmount());
      handle.dispose();
      host.remove();
    }
  },
);
