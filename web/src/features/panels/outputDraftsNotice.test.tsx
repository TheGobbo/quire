// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import ts from 'typescript';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { TestPrintDialog } from '@/features/canvas/TestPrintDialog';
import { ExportManuscriptDialog } from '@/features/exportManuscript';
import { SignaturesDialog } from '@/features/signatures';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import type { StudioStore } from '@/state/store/types';
import { StudioStoreContext } from '@/state/studioStore';
import { BookshelfDialog } from './BookshelfDialog';
import { ExportPreflightDialog } from './ExportPreflightDialog';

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

/**
 * The print exports ask through the export preflight. An open draft alone opens it for the Reading
 * PDF; Print Sheets PDF opens it every time, and shows the note only with a draft.
 */
const printExport =
  (kind: 'reading' | 'imposed'): Surface =>
  async ({ store, triggerDownload, render, byTestId }, withDraft) => {
    render(<ExportPreflightDialog />);
    await act(() => store.getState().requestExportPdf(kind));
    if (withDraft || kind === 'imposed') {
      expect(store.getState().exportPreflight?.kind).toBe(kind);
      expect(triggerDownload).not.toHaveBeenCalled();
      const note = byTestId('export-preflight-drafts-note');
      if (withDraft) expect(note?.textContent).toContain(NOTE);
      else expect(note).toBeNull();
      expect(byTestId('export-preflight-dialog')?.textContent).toContain(
        kind === 'reading' ? 'Check before you download' : 'Check before you print',
      );
      // Craft Inspector has nothing to show.
      expect(byTestId('preflight-inspect')).toBeNull();
      await act(() => store.getState().confirmExportPreflight());
    } else {
      // No warning and no draft: the Reading PDF downloads without a preflight.
      expect(store.getState().exportPreflight).toBeNull();
      expect(byTestId('export-preflight-dialog')).toBeNull();
    }
    expect(triggerDownload).toHaveBeenCalledTimes(1);
  };

/** The Signatures dialog carries the note beside its settings, so it is read before either download. */
const signaturesMapDownload =
  (control: string): Surface =>
  async ({ store, triggerDownload, render, byTestId }, withDraft) => {
    act(() => store.getState().setSignaturesDialogOpen(true));
    render(<SignaturesDialog />);
    expect(byTestId('signatures-dialog')).not.toBeNull();
    const note = byTestId('signatures-map-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
    expect(triggerDownload).not.toHaveBeenCalled();
    // A signature's own PDF is on its map row.
    if (control.startsWith('sig-dialog-download-')) await act(async () => byTestId('signatures-view-map')?.click());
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
    expect(Boolean(byTestId('bookshelf-review-drafts'))).toBe(withDraft);
    expect(Boolean(byTestId('bookshelf-save-btn'))).toBe(!withDraft);
    const note = byTestId('bookshelf-unsaved-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
  },
  'Signatures map: one signature PDF': signaturesMapDownload('sig-dialog-download-1'),
  'Signatures map: all signatures ZIP': signaturesMapDownload('btn-download-all-sigs-zip'),
  '.quire export': async ({ store, triggerDownload, render, byTestId }, withDraft) => {
    act(() => store.getState().setExportManuscriptOpen(true));
    render(<ExportManuscriptDialog />);
    act(() => byTestId('export-format-quire')?.click());
    const note = byTestId('export-manuscript-drafts-note');
    if (withDraft) expect(note?.textContent).toContain(NOTE);
    else expect(note).toBeNull();
    await act(async () => byTestId('export-manuscript-submit')?.click());
    await vi.waitFor(() => expect(triggerDownload).toHaveBeenCalledTimes(1));
  },
};

/**
 * Every store action that makes a file from the open book, with the surfaces that say before
 * the file is made that open text drafts are left out, or the reason it needs no such note.
 */
const OUTPUT_ACTIONS: Record<string, { surfaces: string[] } | { reason: string }> = {
  requestExportPdf: { surfaces: ['Reading PDF', 'Imposed PDF'] },
  confirmExportPreflight: { reason: 'called only from the export preflight dialog after it shows the drafts note' },
  imposeActiveVolume: { reason: 'imposes into Sheets view; file download routes through requestExportPdf and the export preflight' },
  downloadReadingPdf: { reason: 'called only by the export preflight once it passes or is confirmed' },
  downloadTestPrint: { surfaces: ['Test Print'] },
  exportManuscript: { surfaces: ['Export Manuscript'] },
  exportArchive: { surfaces: ['.quire export'] },
  saveProject: { reason: 'applies the active paragraph and refuses to save with unresolved drafts' },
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

const CLIENT_OUTPUT_CALL = /^(export[A-Z]|calibrationSheetPdf|imposePdf|saveToBookshelf|downloadFromBookshelf)/;
const STORE_SLICE_FILES = [
  'renderSlice.ts',
  'exportSlice.ts',
  'bookshelfSlice.ts',
  'editorSlice.ts',
] as const;

/**
 * Structurally scans store slice factories for every exported action whose body (or local helpers
 * it calls) reaches a file-export, imposition, bookshelf-save, or browser-download sink.
 */
function discoverStructuralOutputActions(): string[] {
  const found = new Set<string>();
  const storeDir = resolve(__dirname, '../../state/store');

  for (const filename of STORE_SLICE_FILES) {
    const sourceText = readFileSync(resolve(storeDir, filename), 'utf8');
    const sf = ts.createSourceFile(filename, sourceText, ts.ScriptTarget.Latest, true);
    const localDefs = new Map<string, ts.Node>();
    const actionDefs = new Map<string, ts.Node>();

    const collectBodyCalls = (node: ts.Node): { directSink: boolean; calls: Set<string> } => {
      let directSink = false;
      const calls = new Set<string>();
      const walk = (n: ts.Node) => {
        if (ts.isCallExpression(n)) {
          const expr = n.expression;
          if (ts.isPropertyAccessExpression(expr)) {
            const prop = expr.name.text;
            const obj = expr.expression.getText(sf);
            if (prop === 'triggerDownload') directSink = true;
            if (
              (obj === 'client' || obj.endsWith('.client')) &&
              CLIENT_OUTPUT_CALL.test(prop) &&
              !(prop === 'imposePdf' && filename === 'editorSlice.ts')
            ) {
              directSink = true;
            }
            if (
              (obj === 'shelf' || obj === 'browserShelf' || obj.endsWith('browserDraftStore')) &&
              (prop === 'save' || prop === 'download')
            ) {
              directSink = true;
            }
          } else if (ts.isIdentifier(expr)) {
            calls.add(expr.text);
          }
        }
        ts.forEachChild(n, walk);
      };
      walk(node);
      return { directSink, calls };
    };

    const visit = (n: ts.Node) => {
      if (ts.isVariableDeclaration(n) && ts.isIdentifier(n.name) && n.initializer) {
        if (
          n.name.text === 'actions' &&
          ts.isObjectLiteralExpression(n.initializer)
        ) {
          for (const prop of n.initializer.properties) {
            if (
              (ts.isPropertyAssignment(prop) || ts.isMethodDeclaration(prop)) &&
              ts.isIdentifier(prop.name)
            ) {
              actionDefs.set(prop.name.text, ts.isPropertyAssignment(prop) ? prop.initializer : prop);
            }
          }
          return;
        }
        if (ts.isArrowFunction(n.initializer) || ts.isFunctionExpression(n.initializer)) {
          localDefs.set(n.name.text, n.initializer);
        }
      } else if (ts.isFunctionDeclaration(n) && n.name) {
        localDefs.set(n.name.text, n);
      } else if (
        ts.isReturnStatement(n) &&
        n.expression &&
        ts.isObjectLiteralExpression(n.expression) &&
        actionDefs.size === 0
      ) {
        for (const prop of n.expression.properties) {
          if (
            (ts.isPropertyAssignment(prop) || ts.isMethodDeclaration(prop)) &&
            ts.isIdentifier(prop.name)
          ) {
            const init = ts.isPropertyAssignment(prop) ? prop.initializer : prop;
            if (ts.isArrowFunction(init) || ts.isFunctionExpression(init) || ts.isMethodDeclaration(init)) {
              actionDefs.set(prop.name.text, init);
            }
          }
        }
      }
      ts.forEachChild(n, visit);
    };
    visit(sf);

    const localMeta = new Map<string, { directSink: boolean; calls: Set<string> }>();
    for (const [name, node] of localDefs) localMeta.set(name, collectBodyCalls(node));

    const reachesSink = (node: ts.Node): boolean => {
      const { directSink, calls } = collectBodyCalls(node);
      if (directSink) return true;
      const visited = new Set<string>();
      const queue = [...calls];
      while (queue.length > 0) {
        const next = queue.pop()!;
        if (visited.has(next)) continue;
        visited.add(next);
        const meta = localMeta.get(next);
        if (!meta) continue;
        if (meta.directSink) return true;
        for (const c of meta.calls) queue.push(c);
      }
      return false;
    };

    for (const [name, node] of actionDefs) {
      if (reachesSink(node)) found.add(name);
    }
  }
  return [...found].sort();
}

describe('every output made from the book says, before it is made, that open text drafts are left out', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  it('lists every store action that makes a file with its note or the reason it needs none', async () => {
    const studio = await openStudio(false);
    const discovered = new Set<string>(discoverStructuralOutputActions());
    for (const [key, value] of Object.entries(studio.store.getState())) {
      if (typeof value === 'function' && OUTPUT_ACTION_NAME.test(key)) {
        discovered.add(key);
      }
    }
    expect([...discovered].sort()).toEqual(Object.keys(OUTPUT_ACTIONS).sort());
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
