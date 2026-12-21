import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { DuplexMode } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { renderedSheets } from '@/state/store/renderedSheets';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { decodeOutputSide } from './spreadMath';

vi.mock('./PdfPageCanvas', () => ({
  usePdfDocument: (pdfBytes: Uint8Array | null) => ({
    doc: pdfBytes ? ({ numPages: 6 } as unknown) : null,
    numPages: pdfBytes ? 6 : 0,
    error: null,
  }),
  usePdfPageSize: () => ({ width: 841.89, height: 595.28 }),
  PdfPageCanvas: () => createElement('canvas', { 'data-testid': 'mock-pdf-canvas' }),
}));

import { ImposedSheetView, toggleSheetBackIndex } from './ImposedSheetView';

function renderSheets(store: ReturnType<typeof createStudioStore>['store']): string {
  const liveStore = { ...store, getInitialState: store.getState };
  return renderToStaticMarkup(
    createElement(I18nProvider, {
      initialLocale: 'en',
      children: createElement(
        StudioStoreContext.Provider,
        { value: liveStore },
        createElement(ImposedSheetView),
      ),
    }),
  );
}

describe('ImposedSheetView Back toggle behavior', () => {
  it.each<{
    label: string;
    duplexMode: DuplexMode;
    reverseManualBacks: boolean;
    expectedBackIdx: (sheetNum: number, totalSheets: number) => number;
  }>([
    {
      label: 'duplex',
      duplexMode: 'duplex',
      reverseManualBacks: true,
      expectedBackIdx: (sheetNum) => (sheetNum - 1) * 2 + 1,
    },
    {
      label: 'manual_duplex reversed backs',
      duplexMode: 'manual_duplex',
      reverseManualBacks: true,
      expectedBackIdx: (sheetNum, total) => total + (total - sheetNum),
    },
    {
      label: 'manual_duplex straight backs',
      duplexMode: 'manual_duplex',
      reverseManualBacks: false,
      expectedBackIdx: (sheetNum, total) => total + (sheetNum - 1),
    },
  ])(
    'toggles front and back across every sheet and reflects aria-pressed in $label',
    async ({ duplexMode, reverseManualBacks, expectedBackIdx }) => {
      const totalSheets = 3;
      const numPages = totalSheets * 2;
      const client = createMockClient();
      const handle = createStudioStore({
        createClient: async () => client,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('sheets.epub', [0x50, 0x4b, 0x03, 0x04]));

      const currentSettings = store.getState().volumeSettings!;
      const volumeSettings = {
        ...currentSettings,
        imposition: {
          ...currentSettings.imposition, duplex_mode: duplexMode, reverse_manual_backs: reverseManualBacks,
        },
      };
      store.setState({
        canvasView: 'imposed',
        volumeSettings,
        imposedOutput: renderedSheets(volumeSettings, {
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
          plan: {
            minimum_sheets: 3,
            total_sheets: totalSheets,
            pages_per_sheet: 4,
            logical_pages: 12,
            padded_pages: 12,
            blank_pages: 0,
            leading_blank_pages: 0,
            trailing_blank_pages: 0,
            front_flyleaf_pages: 0,
            back_flyleaf_pages: 0,
            sheets_per_sig: [totalSheets],
          },
          warnings: [],
        }),
      });

      for (let sheetNum = 1; sheetNum <= totalSheets; sheetNum++) {
        const frontIdx = duplexMode === 'duplex' ? (sheetNum - 1) * 2 : sheetNum - 1;
        store.setState({ activeSheetIndex: frontIdx });
        const frontHtml = renderSheets(store);
        expect(frontHtml).toContain('data-quire-sheet-side="front"');
        expect(frontHtml).toContain('data-testid="sheet-side-switch"');
        expect(frontHtml).toMatch(/aria-pressed="false"[^>]*data-testid="sheet-side-switch"/);
        expect(frontHtml).not.toContain('data-q-slot="segmented-control"');

        const nextBack = toggleSheetBackIndex(
          sheetNum,
          'front',
          totalSheets,
          numPages,
          duplexMode,
          reverseManualBacks,
        );
        expect(nextBack).toBe(expectedBackIdx(sheetNum, totalSheets));
        expect(decodeOutputSide(nextBack, totalSheets, duplexMode, reverseManualBacks)).toEqual({
          sheetNum,
          side: 'back',
        });

        store.setState({ activeSheetIndex: nextBack });
        const backHtml = renderSheets(store);
        expect(backHtml).toContain('data-quire-sheet-side="back"');
        expect(backHtml).toMatch(/aria-pressed="true"[^>]*data-testid="sheet-side-switch"/);

        const roundTripFront = toggleSheetBackIndex(
          sheetNum,
          'back',
          totalSheets,
          numPages,
          duplexMode,
          reverseManualBacks,
        );
        expect(roundTripFront).toBe(frontIdx);
      }

      const shown = renderSheets(store);
      store.getState().stageImposition({ duplex_mode: 'fronts_only', format: 'quarto' });
      const pending = renderSheets(store);
      expect(pending).toContain('aria-busy="true"');
      expect(pending.replace(' aria-busy="true"', '')).toBe(shown);
      store.setState({ impositionPending: false, reimposeOwed: true, compileState: 'error' });
      const failed = renderSheets(store);
      expect(failed).toContain('data-quire-sheet-side="back"');
      expect(failed).toContain('data-testid="previous-sheets"');

      handle.dispose();
    },
  );
});
