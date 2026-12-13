// @vitest-environment happy-dom
import { act, createRef, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { TestPrintDialog } from '@/features/canvas/TestPrintDialog';
import { ExportManuscriptDialog } from '@/features/exportManuscript';
import { FileTab } from '@/features/ribbon/FileTab';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import type { StudioStore } from '@/state/store/types';
import { StudioStoreContext } from '@/state/studioStore';
import { BookshelfDialog } from './BookshelfDialog';
import { ExportPreflightDialog } from './ExportPreflightDialog';
import { SignaturesMapDialog } from './SignaturesMapDialog';

// React only flushes act() updates where the environment says it supports them.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const NOTE = '1 unsaved text draft is not included.';

interface Studio {
  store: { getState: () => StudioStore };
  triggerDownload: ReturnType<typeof vi.fn>;
  render: (ui: ReactNode) => void;
  byTestId: (id: string) => HTMLElement | null;
}

async function openStudio(withDraft: boolean): Promise<Studio & { dispose: () => void }> {
  const triggerDownload = vi.fn();
  const client = createMockClient();
  const handle = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  if (withDraft) store.getState().setTextDraft('1:0', 'A sentence typed and not saved.');
  const container = document.createElement('div');
  document.body.appendChild(container);
  const root = createRoot(container);
  return {
    store,
    triggerDownload,
    render: (ui) =>
      act(() =>
        root.render(
          <I18nProvider initialLocale="en">
            <StudioStoreContext.Provider value={store}>{ui}</StudioStoreContext.Provider>
          </I18nProvider>,
        ),
      ),
    byTestId: (id) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`),
    dispose: () => {
      act(() => root.unmount());
      handle.dispose();
      document.body.innerHTML = '';
    },
  };
}

/**
 * A Studio surface that makes a file from the book. `check` drives it to the point where the
 * binder decides to make the file, asserts the drafts note is shown there exactly when a draft is
 * open, and then lets the file be made.
 */
type Surface = (studio: Studio, withDraft: boolean) => Promise<void>;

/** The print exports ask through the export preflight, which opens for an open draft alone. */
const printExport =
  (kind: 'reading' | 'imposed'): Surface =>
  async ({ store, triggerDownload, render, byTestId }, withDraft) => {
    render(<ExportPreflightDialog />);
    await act(() => store.getState().requestExportPdf(kind));
    if (withDraft) {
      expect(store.getState().exportPreflight?.kind).toBe(kind);
      expect(triggerDownload).not.toHaveBeenCalled();
      expect(byTestId('export-preflight-drafts-note')?.textContent).toContain(NOTE);
      // The draft alone opened it: Craft Inspector has nothing to show.
      expect(byTestId('preflight-inspect')).toBeNull();
      await act(() => store.getState().confirmExportPreflight());
    } else {
      // No warning and no draft: the export downloads without a preflight, as before.
      expect(store.getState().exportPreflight).toBeNull();
      expect(byTestId('export-preflight-dialog')).toBeNull();
    }
    expect(triggerDownload).toHaveBeenCalledTimes(1);
  };

/** The Signatures map carries the note above its plan, so it is read before either download. */
const signaturesMapDownload =
  (control: string): Surface =>
  async ({ store, triggerDownload, render, byTestId }, withDraft) => {
    act(() => store.getState().setSignaturesDialogOpen(true));
    render(<SignaturesMapDialog />);
    expect(byTestId('signatures-dialog')).not.toBeNull();
    const note = byTestId('signatures-map-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
    expect(triggerDownload).not.toHaveBeenCalled();
    await act(async () => byTestId(control)?.click());
    await vi.waitFor(() => expect(triggerDownload).toHaveBeenCalledTimes(1));
  };

const SURFACES: Record<string, Surface> = {
  'Reading PDF': printExport('reading'),
  'Imposed PDF': printExport('imposed'),
  'Test Print': async ({ triggerDownload, render, byTestId }, withDraft) => {
    render(<TestPrintDialog open onOpenChange={() => undefined} visiblePages={[1]} />);
    const note = byTestId('test-print-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
    await act(async () => byTestId('btn-test-print-single')?.click());
    await vi.waitFor(() => expect(triggerDownload).toHaveBeenCalledTimes(1));
  },
  'Export Manuscript': async ({ store, render, byTestId }, withDraft) => {
    act(() => store.getState().setExportManuscriptOpen(true));
    render(<ExportManuscriptDialog />);
    const note = byTestId('export-manuscript-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
  },
  'Bookshelf save': async ({ store, render, byTestId }, withDraft) => {
    act(() => store.getState().setBookshelfOpen(true));
    render(<BookshelfDialog />);
    const note = byTestId('bookshelf-unsaved-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
  },
  'Signatures map: one signature PDF': signaturesMapDownload('sig-dialog-download-1'),
  'Signatures map: all signatures ZIP': signaturesMapDownload('btn-download-all-sigs-zip'),
  '.quire export': async ({ render, byTestId }, withDraft) => {
    render(<FileTab importRefs={{ epub: createRef(), pdf: createRef(), archive: createRef() }} />);
    const tip = byTestId('ribbon-export-archive')?.getAttribute('data-q-tip') ?? '';
    if (withDraft) expect(tip).toContain(NOTE);
    else expect(tip).not.toContain(NOTE);
  },
};

/**
 * Every store action that makes a file from the open book, with the surfaces that say before
 * the file is made that open text drafts are left out, or the reason it needs no such note.
 */
const OUTPUT_ACTIONS: Record<string, { surfaces: string[] } | { reason: string }> = {
  requestExportPdf: { surfaces: ['Reading PDF', 'Imposed PDF'] },
  downloadReadingPdf: { reason: 'called only by the export preflight once it passes or is confirmed' },
  downloadTestPrint: { surfaces: ['Test Print'] },
  exportManuscript: { surfaces: ['Export Manuscript'] },
  exportArchive: { surfaces: ['.quire export'] },
  saveToBookshelf: { surfaces: ['Bookshelf save'] },
  downloadSignaturePdf: { surfaces: ['Signatures map: one signature PDF'] },
  downloadAllSignaturesZip: { surfaces: ['Signatures map: all signatures ZIP'] },
  downloadCalibrationSheet: { reason: 'prints test marks for the printer, no text from the book' },
  exportPreset: { reason: 'holds settings only, no text from the book' },
  downloadBookAsset: { reason: 'an image or font file, which text drafts do not change' },
  downloadAllBookAssetsZip: { reason: 'image and font files, which text drafts do not change' },
  downloadFromBookshelf: { reason: 'a copy saved earlier, not the open book' },
};

/** Store actions named as file outputs: a new one must join `OUTPUT_ACTIONS` to pass. */
const OUTPUT_ACTION_NAME = /^(download|export|requestExport|saveTo)[A-Z]/;

describe('every output made from the book says, before it is made, that open text drafts are left out', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('lists every store action that makes a file with its note or the reason it needs none', async () => {
    const studio = await openStudio(false);
    const named = Object.entries(studio.store.getState())
      .filter(([key, value]) => typeof value === 'function' && OUTPUT_ACTION_NAME.test(key))
      .map(([key]) => key)
      .sort();
    expect(named).toEqual(Object.keys(OUTPUT_ACTIONS).sort());
    for (const entry of Object.values(OUTPUT_ACTIONS)) {
      if ('surfaces' in entry) for (const s of entry.surfaces) expect(SURFACES).toHaveProperty([s]);
    }
    studio.dispose();
  });

  const cases = Object.keys(SURFACES).flatMap((surface) =>
    [true, false].map((withDraft) => ({ surface, withDraft })),
  );
  it.each(cases)('$surface with a draft open: $withDraft', async ({ surface, withDraft }) => {
    const studio = await openStudio(withDraft);
    await SURFACES[surface](studio, withDraft);
    studio.dispose();
  });
});
