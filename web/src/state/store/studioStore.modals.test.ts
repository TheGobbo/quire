import { describe, expect, it, vi } from 'vitest';
import { createStudioStore } from './createStudioStore';
import { selectPageDesignTarget, suspendedModalsOf } from './helpers';
import { createMockClient, makeFile } from './testHarness';
import type { StudioModalKind, StudioStore } from './types';

/** One opener and one closer per workspace dialog; typed so a new kind must be listed here. */
const OPEN: Record<StudioModalKind, (s: StudioStore) => void> = {
  proofing: (s) => s.setProofingTool('find'),
  exportManuscript: (s) => s.setExportManuscriptOpen(true),
  preset: (s) => s.setPresetDialogOpen(true),
  replaceSource: (s) => s.setReplaceSourceOpen(true),
  assets: (s) => s.setAssetsOpen(true),
  images: (s) => s.setImagesModalOpen(true),
  bookOptions: (s) => s.setBookOptionsOpen(true),
  pagePaper: (s) => s.setPagePaperOpen(true),
  imposeOptions: (s) => s.setImposeOptionsOpen(true),
  signatures: (s) => s.setSignaturesDialogOpen(true),
  pageDesign: (s) => s.setPageDesignTarget({ kind: 'title_page' }),
  organize: (s) => s.setOrganizeOpen(true),
  splitBooks: (s) => s.openSplitEditor(),
  commandPalette: (s) => s.setCommandPaletteOpen(true),
  renameNode: (s) => s.setRenameNodeTarget(1),
  groupNodes: (s) => s.setGroupNodesOpen(true, 1),
  tutorialConfirm: (s) => s.setTutorialConfirmOpen(true),
  tutorialRemove: (s) => s.setTutorialRemoveOpen(true),
};

const CLOSE: Record<StudioModalKind, (s: StudioStore) => void> = {
  proofing: (s) => s.setProofingTool(null),
  exportManuscript: (s) => s.setExportManuscriptOpen(false),
  preset: (s) => s.setPresetDialogOpen(false),
  replaceSource: (s) => s.setReplaceSourceOpen(false),
  assets: (s) => s.setAssetsOpen(false),
  images: (s) => s.setImagesModalOpen(false),
  bookOptions: (s) => s.setBookOptionsOpen(false),
  pagePaper: (s) => s.setPagePaperOpen(false),
  imposeOptions: (s) => s.setImposeOptionsOpen(false),
  signatures: (s) => s.setSignaturesDialogOpen(false),
  pageDesign: (s) => s.setPageDesignTarget(null),
  organize: (s) => s.setOrganizeOpen(false),
  splitBooks: (s) => s.closeSplitEditor(),
  commandPalette: (s) => s.setCommandPaletteOpen(false),
  renameNode: (s) => s.setRenameNodeTarget(null),
  groupNodes: (s) => s.setGroupNodesOpen(false),
  tutorialConfirm: (s) => s.setTutorialConfirmOpen(false),
  tutorialRemove: (s) => s.setTutorialRemoveOpen(false),
};

const KINDS = Object.keys(OPEN) as StudioModalKind[];

async function openBook() {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const { store } = handle;
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
  return handle;
}

describe('createStudioStore (workspace dialogs never stack)', () => {
  it('opening any workspace dialog replaces the active one', async () => {
    const handle = await openBook();
    const { store } = handle;
    for (const first of KINDS) {
      for (const next of KINDS) {
        OPEN[first](store.getState());
        expect(store.getState().activeModal?.kind).toBe(first);
        OPEN[next](store.getState());
        expect(store.getState().activeModal?.kind).toBe(next);
        CLOSE[next](store.getState());
        expect(store.getState().activeModal).toBeNull();
      }
    }
    handle.dispose();
  });

  it('closing a dialog that is not active changes nothing', async () => {
    const handle = await openBook();
    const { store } = handle;
    for (const active of KINDS) {
      OPEN[active](store.getState());
      const opened = store.getState().activeModal;
      for (const other of KINDS) {
        if (other === active) continue;
        CLOSE[other](store.getState());
        expect(store.getState().activeModal).toBe(opened);
      }
      CLOSE[active](store.getState());
      expect(store.getState().activeModal).toBeNull();
    }
    handle.dispose();
  });

  it('keeps Page & Paper open across Design and Print, for a manuscript and a PDF, and closes it elsewhere', async () => {
    const handle = await openBook();
    const { store } = handle;
    store.getState().setRibbonTab('design');
    store.getState().setPagePaperOpen(true);
    expect(store.getState().activeModal).toEqual({ kind: 'pagePaper' });
    store.getState().setRibbonTab('print');
    expect(store.getState().activeModal).toEqual({ kind: 'pagePaper' });
    store.getState().setRibbonTab('design');
    expect(store.getState().activeModal).toEqual({ kind: 'pagePaper' });
    store.getState().setRibbonTab('file');
    expect(store.getState().activeModal).toBeNull();
    handle.dispose();

    const pdf = createStudioStore({ createClient: async () => createMockClient() });
    await pdf.store.getState().connectClient();
    await pdf.store.getState().importPdf(makeFile('book.pdf', [0x25, 0x50]));
    expect(pdf.store.getState().capabilities.can_typeset).toBe(false);
    pdf.store.getState().setRibbonTab('print');
    pdf.store.getState().setPagePaperOpen(true);
    expect(pdf.store.getState().activeModal).toEqual({ kind: 'pagePaper' });
    // Design is disabled for PDFs, so the dialog stays open.
    pdf.store.getState().setRibbonTab('design');
    expect(pdf.store.getState().activeModal).toEqual({ kind: 'pagePaper' });
    pdf.store.getState().setRibbonTab('file');
    expect(pdf.store.getState().activeModal).toBeNull();
    pdf.dispose();
  });

  it('hands Book Options to Assets or Book Pages and gets it back on close', async () => {
    const handle = await openBook();
    const { store } = handle;

    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    store.getState().setAssetsOpen(true, { returnToBookOptions: true });
    // A late close of Book Options must not close Assets.
    store.getState().setBookOptionsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'assets', returnToBookOptions: true });
    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions' });

    store.getState().setBookOptionsOpen(false);
    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
    store.getState().setPageDesignTarget(null);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions' });

    store.getState().setBookOptionsOpen(false);
    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
    store.getState().setPageDesignTarget(null, { skipReturnToBookOptions: true });
    expect(store.getState().activeModal).toBeNull();

    handle.dispose();
  });

  it('returns Book Options to Review Words even after visiting Library Assets or Book Pages', async () => {
    const handle = await openBook();
    const { store } = handle;

    store.getState().setBookOptionsOpen(true, { returnToProofing: true });
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions', returnToProofing: true });

    const returnToBookOptions = { returnToProofing: true } as const;
    store.getState().setAssetsOpen(true, { returnToBookOptions });
    expect(store.getState().activeModal).toEqual({ kind: 'assets', returnToBookOptions });
    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions', returnToProofing: true });

    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions });
    const page = { kind: 'end_page', returnToBookOptions } as const;
    store.getState().retargetPageDesign(page);
    store.getState().setAssetsOpen(true, { returnToPageDesign: page });
    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'pageDesign', target: page });
    store.getState().setPageDesignTarget(null);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions', returnToProofing: true });

    // Closing Book Options now returns cleanly to Review Words.
    store.getState().setBookOptionsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'proofing', tool: 'words' });

    handle.dispose();
  });

  it('hands Book Pages to Assets and gets it back on the page it left', async () => {
    const handle = await openBook();
    const { store } = handle;
    const page = { kind: 'divider_page', nodeId: 1, title: 'Part I', returnToBookOptions: true } as const;

    store.getState().setPageDesignTarget(page);
    store.getState().setAssetsOpen(true, { returnToPageDesign: page });
    // The page stays the dialog's own while it waits, so an edit still saving there lands on it.
    expect(selectPageDesignTarget(store.getState())).toBe(page);
    store.getState().setAssetsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'pageDesign', target: page });
    expect(selectPageDesignTarget(store.getState())).toBe(page);
    store.getState().setPageDesignTarget(null);
    expect(store.getState().activeModal).toEqual({ kind: 'bookOptions' });

    handle.dispose();
  });

  it('moving Book Pages to another page never opens it or replaces another dialog', async () => {
    const handle = await openBook();
    const { store } = handle;

    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
    store.getState().retargetPageDesign({ kind: 'end_page', returnToBookOptions: true });
    expect(store.getState().activeModal).toEqual({
      kind: 'pageDesign',
      target: { kind: 'end_page', returnToBookOptions: true },
    });
    store.getState().setPageDesignTarget(null, { skipReturnToBookOptions: true });

    // A save that finishes after Book Pages closed, with no dialog or another one open.
    store.getState().retargetPageDesign({ kind: 'end_page' });
    expect(store.getState().activeModal).toBeNull();
    for (const kind of KINDS) {
      if (kind === 'pageDesign') continue;
      OPEN[kind](store.getState());
      const opened = store.getState().activeModal;
      store.getState().retargetPageDesign({ kind: 'end_page' });
      expect(store.getState().activeModal).toBe(opened);
      CLOSE[kind](store.getState());
    }

    handle.dispose();
  });

  it('replaces Impose Options with Signatures and closes Signatures to the canvas', async () => {
    const handle = await openBook();
    const { store } = handle;

    store.getState().setImposeOptionsOpen(true);
    store.getState().setSignaturesDialogOpen(true);
    // Closing a dialog that is no longer active changes nothing.
    store.getState().setImposeOptionsOpen(false);
    expect(store.getState().activeModal).toEqual({ kind: 'signatures' });
    store.getState().setSignaturesDialogOpen(false);
    expect(store.getState().activeModal).toBeNull();

    handle.dispose();
  });

  it('closing or loading a book clears the active dialog', async () => {
    const handle = await openBook();
    const { store } = handle;
    for (const kind of KINDS) {
      OPEN[kind](store.getState());
      expect(store.getState().activeModal?.kind).toBe(kind);
      await store.getState().importManuscript(makeFile('next.epub', [0x50, 0x4b, 0x03, 0x04]));
      expect(store.getState().activeModal).toBeNull();

      OPEN[kind](store.getState());
      await store.getState().closeProject();
      expect(store.getState().activeModal).toBeNull();
      await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    }
    handle.dispose();
  });

  it('keeps mounted exactly the dialogs that closing the active one reopens, in order', async () => {
    const handle = await openBook();
    const { store } = handle;
    const handOffs: Array<(s: StudioStore) => void> = [
      (s) => s.setAssetsOpen(true, { returnToBookOptions: true }),
      (s) => s.setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true }),
      (s) => s.setAssetsOpen(true, { returnToPageDesign: { kind: 'title_page' } }),
      (s) => s.setAssetsOpen(true, {
        returnToPageDesign: { kind: 'title_page', returnToBookOptions: true },
      }),
      ...KINDS.map((kind) => OPEN[kind]),
    ];
    const depths = new Set<number>();
    for (const open of handOffs) {
      open(store.getState());
      let waiting = suspendedModalsOf(store.getState());
      depths.add(waiting.length);
      for (;;) {
        CLOSE[store.getState().activeModal!.kind](store.getState());
        expect(store.getState().activeModal?.kind).toBe(waiting[0]);
        if (waiting.length === 0) break;
        waiting = waiting.slice(1);
        expect(suspendedModalsOf(store.getState())).toEqual(waiting);
      }
    }
    expect([...depths].sort()).toEqual([0, 1, 2]);
    handle.dispose();
  });
});

describe('custom theme writes', () => {
  it.each(['read failed', 'project changed', 'connection changed'] as const)(
    'rejects a competing reset and retires a file read (%s)',
    async (reason) => {
      const handle = await openBook();
      const state = handle.store.getState;
      try {
        const client = state().client!;
        client.saveCustomThemeCss = vi.fn(async () => ({ custom_theme_css_present: true }));
        client.deleteCustomThemeCss = vi.fn(async () => true);
        const file = makeFile('theme.css', ':root {}');
        let finish!: () => void;
        vi.spyOn(file, 'text').mockImplementationOnce(() => new Promise((resolve, reject) => {
          finish = () => reason === 'read failed' ? reject(new Error('Read failed')) : resolve(':root {}');
        }));
        const upload = state().setCustomThemeCss(file);
        expect(state().themeWrite).toBe('upload');
        expect(await state().setCustomThemeCss(null)).toBe(false);
        expect(client.deleteCustomThemeCss).not.toHaveBeenCalled();
        if (reason === 'project changed') await state().closeProject();
        if (reason === 'connection changed') await state().connectClient();
        finish();
        expect(await upload).toBe(false);
        expect(client.saveCustomThemeCss).not.toHaveBeenCalled();
        expect(state().themeWrite).toBeNull();
        if (reason === 'read failed') {
          expect(state().lastError).toBe('Read failed');
          expect(await state().setCustomThemeCss(file)).toBe(true);
          expect(client.saveCustomThemeCss).toHaveBeenCalledWith(':root {}');
        }
      } finally {
        handle.dispose();
      }
    },
  );
});
