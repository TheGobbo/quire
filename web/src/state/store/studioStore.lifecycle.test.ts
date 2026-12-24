import { proofingToolOf } from '@/state/store/helpers';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  type BrowserDraftStore,
  closeBrowserDraftDb,
  createBrowserDraftStore,
  MAX_BROWSER_DRAFTS,
  releaseAllBrowserDocLocks,
} from '@/client/draftStore';
import { humanizeError } from '@/client/humanizeError';
import {
  createVirtualBrowser,
  docLockName,
  settle,
  type VirtualBrowser,
} from '@/client/testBrowserStorage';
import {
  BeforeCommandError,
  QuireError,
  type ChapterView,
  type QuireClient,
  type ReplaceManuscriptStageReport,
  type StructureReport,
  type VolumeEstimate,
} from '@/client/types';
import {
  onTutorialBook,
  readTutorialProgress,
  TUTORIAL_PROGRESS_KEY,
  TUTORIAL_STEP_COUNT,
} from '@/features/tutorial/progress';
import { defaultTranslator } from '@/i18n';
import { noticeReadMs, readingLetters } from '@/ui/readingTime';
import { createStudioStore } from './createStudioStore';
import {
  cacheCompiledVolume,
  COMPILED_PDF_CACHE_BYTE_CAP,
  trimCompiledVolumeCache,
} from './helpers';
import type { CachedVolumeCompile, StorageLike, StudioStore } from './types';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from './testFixtures';
import { createMockClient, createShelfClient, makeChapter, makeEpubReport, makeFile } from './testHarness';

const draftStores: BrowserDraftStore[] = [];

function memoryStorage(): StorageLike & { map: Map<string, string> } {
  const map = new Map<string, string>();
  return {
    map,
    getItem: (k: string) => map.get(k) ?? null,
    setItem: (k: string, v: string) => void map.set(k, v),
    removeItem: (k: string) => void map.delete(k),
  };
}

/** One tab's real Browser Storage on a fresh in-memory IndexedDB and Web Lock coordinator. */
function browserStorage(owner = 'tab') {
  const browser = createVirtualBrowser();
  return { browser, browserDraftStore: peerTab(browser, owner) };
}

/** Another tab (or a reload) sharing the same browser storage and locks. */
function peerTab(browser: VirtualBrowser, owner = 'peer'): BrowserDraftStore {
  const store = createBrowserDraftStore(browser.tabEnv(owner));
  draftStores.push(store);
  return store;
}

function seedFullShelf(browser: VirtualBrowser) {
  for (let i = 0; i < MAX_BROWSER_DRAFTS; i += 1) {
    browser.idb.seedEntry(`seed-${i}`, `Seeded Book ${i}`, new Uint8Array([i + 1]), 1_600_000_000 + i);
  }
}

describe('createStudioStore (lifecycle & capabilities)', () => {
  afterEach(() => {
    for (const store of draftStores.splice(0)) store.dispose();
  });

  it('never retires a newer book on an earlier shutdown reply', async () => {
    let acknowledge!: () => void;
    const shutdownServer = vi.fn(() => new Promise<void>((resolve) => { acknowledge = resolve; }));
    const client = createShelfClient({ shutdownServer });
    client.info.capabilities.canShutdown = true;
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const quit = state().shutdownLocalServer();
      await state().importManuscript(makeFile('other.md', [65]));
      state().setTextDraft('1:0', 'New work');
      acknowledge();
      expect(await quit).toBe(false);
      expect(state().serverStopped).toBe(false);
      expect(state().structure).not.toBeNull();
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('collapses concurrent problems while visible and reports a new failure after dismissal', async () => {
    vi.useFakeTimers();
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const failure = new Error('Library unavailable');
      vi.mocked(client.listLocalAssets).mockRejectedValue(failure);
      const retry = () => state().refreshAssets();
      await Promise.all([retry(), retry()]);
      const first = state().toasts.at(-1)!;
      expect(first.tone).toBe('danger');
      await retry();
      expect(state().toasts).toEqual([first]);
      expect(state().problemLog).toHaveLength(1);
      expect(state().lastError).toBe(failure.message);

      state().dismissToast(first.id);
      await retry();
      expect(state().toasts).toMatchObject([{ tone: first.tone, message: first.message }]);
      expect(state().toasts[0].id).not.toBe(first.id);
      expect(state().lastError).toBe(failure.message);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('separates preview busy from structural busy so chapter clicks never disable the Manuscript tab', async () => {
    let releaseChapter!: () => void;
    let releaseSplit!: () => void;
    const mockClient = createMockClient({
      readChapter: vi.fn(
        (nodeId: number) =>
          new Promise<ChapterView>((resolve) => {
            if (nodeId === 2) {
              releaseChapter = () => resolve(makeChapter(2));
            } else {
              resolve(makeChapter(nodeId));
            }
          }),
      ),
      setPhysicalSplits: vi.fn(
        () =>
          new Promise<VolumeEstimate[]>((resolve) => {
            releaseSplit = () => resolve(makeEpubReport().volumes);
          }),
      ),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Selecting chapter 2 sets previewBusyLabel + busyLabel, NOT structuralBusy.
    const selectPromise = store.getState().selectNode(2);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    expect(store.getState().busyLabel).not.toBeNull();
    expect(store.getState().structuralBusy).toBe(false);
    releaseChapter();
    await selectPromise;
    expect(store.getState().busyLabel).toBeNull();

    // Physical splits set structuralBusy + structuralBusyLabel + busyLabel.
    const splitPromise = store.getState().setPhysicalSplits([{ title: 'Book 1', node_ids: [1, 2] }]);
    expect(store.getState().structuralBusy).toBe(true);
    expect(store.getState().structuralBusyLabel).not.toBeNull();
    expect(store.getState().busyLabel).toBe(store.getState().structuralBusyLabel);
    releaseSplit();
    await splitPromise;
    expect(store.getState().structuralBusy).toBe(false);
    expect(store.getState().busyLabel).toBeNull();

    handle.dispose();
  });

  it('boots cleanly when window.localStorage and window.sessionStorage throw SecurityError', () => {
    const blockedWindow = {
      location: { pathname: '/studio' },
      innerWidth: 1280,
      get localStorage(): Storage {
        throw new DOMException('storage denied', 'SecurityError');
      },
      get sessionStorage(): Storage {
        throw new DOMException('storage denied', 'SecurityError');
      },
    };
    vi.stubGlobal('window', blockedWindow);
    try {
      const handle = createStudioStore();
      expect(handle.store.getState().route).toBe('studio');
      expect(handle.store.getState().problemLog).toEqual([]);
      handle.dispose();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each(['another file', 'batch', 'new project', 'modal', 'empty choice', 'error', 'stale error'])(
    'checks the latest file selection when a header read settles after %s',
    async (change) => {
      const client = createShelfClient();
      const handle = createStudioStore({ createClient: async () => client });
      const state = handle.store.getState;
      try {
        await state().connectClient();
        const first = makeFile('first.md', 'First');
        const next = makeFile('next.md', 'Next');
        let release!: () => void;
        const gate = new Promise<void>((resolve) => { release = resolve; });
        const header = first.slice();
        vi.spyOn(first, 'slice').mockReturnValue(header);
        vi.spyOn(header, 'arrayBuffer').mockImplementation(async () => {
          await gate;
          if (change.endsWith('error')) throw new Error('Cannot read file');
          return first.arrayBuffer();
        });
        let allowed = true;
        const reading = state().importDroppedFiles([first], () => allowed);
        if (change === 'modal') allowed = false;
        if (change === 'new project') await state().importManuscript(next);
        if (change === 'another file' || change === 'stale error') await state().importDroppedFile(next);
        if (change === 'batch') await state().importDroppedFiles([next, first]);
        if (change === 'empty choice') await state().importDroppedFiles([]);
        release();
        await reading;

        const imported = vi.mocked(client.importManuscript).mock.calls.map(([name]) => name);
        if (change === 'empty choice') expect(imported).toEqual([first.name]);
        else if (['another file', 'new project', 'stale error'].includes(change)) expect(imported).toEqual([next.name]);
        else expect(imported).toEqual([]);
        expect(state().pendingCombineFiles).toEqual(change === 'batch' ? [next, first] : null);
        if (change === 'error') {
          expect(state().lastToast).toBe(defaultTranslator.t('errors.fileReadFailed'));
          await state().importDroppedFile(next);
          expect(client.importManuscript).toHaveBeenCalledOnce();
        }
        expect(state().lastError).toBeNull();
      } finally {
        handle.dispose();
      }
    },
  );

  it('routes dropped files by magic bytes and enforces engine capabilities on PDF projects', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();

    // Extensionless PDF file routes to importPdf and exposes PDF capabilities.
    await store.getState().importDroppedFile(makeFile('print-ready', '%PDF-1.7\n'));
    expect(mockClient.importPdf).toHaveBeenCalledTimes(1);
    expect(store.getState().isPdfProject).toBe(true);
    expect(store.getState().capabilities.can_edit_text).toBe(false);
    expect(store.getState().capabilities.can_impose).toBe(true);
    expect(store.getState().ribbonTab).toBe('print');

    // Trying to switch to Design or Manuscript tab on a PDF project is ignored by capability guard.
    store.getState().setRibbonTab('design');
    expect(store.getState().ribbonTab).toBe('print');
    store.getState().setCanvasView('edit');
    expect(store.getState().canvasView).toBe('imposed');

    handle.dispose();
  });

  it.each(['navigation', 'history'])('closes the Format Guide when %s leaves Studio', (via) => {
    const handle = createStudioStore();
    const state = handle.store.getState;
    try {
      state().setFormatGuideOpen(true);
      state().syncRouteFromLocation('/studio');
      expect(state().formatGuideOpen).toBe(true);
      if (via === 'history') state().syncRouteFromLocation('/download');
      else state().setRoute('download');
      expect(state().formatGuideOpen).toBe(false);
      state().setRoute('studio');
      expect(state().formatGuideOpen).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it.each(['diagnostics', 'memory'] as const)('lets Settings reopen the Format Guide after a jump to %s', (focus) => {
    const handle = createStudioStore();
    const state = handle.store.getState;
    try {
      state().setFormatGuideOpen(true);
      state().openSettingsAt(focus);
      expect(state()).toMatchObject({ settingsOpen: true, settingsFocus: focus, formatGuideOpen: false });
      state().setFormatGuideOpen(true);
      expect(state()).toMatchObject({ settingsOpen: true, formatGuideOpen: true });
    } finally {
      handle.dispose();
    }
  });

  it('tracks downloadOpenedFromStudio across direct /download visits and in-app Studio navigation', () => {
    const direct = createStudioStore({
      getPathname: () => '/download',
      pushPathname: () => {},
      localStorage: null,
      sessionStorage: null,
    });
    expect(direct.store.getState().route).toBe('download');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(false);
    direct.store.getState().setRoute('studio');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(false);
    direct.store.getState().setRoute('download');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(true);
    direct.store.getState().syncRouteFromLocation('/studio');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(false);
    // Browser Forward from Studio back to /download preserves "Back to Studio".
    direct.store.getState().syncRouteFromLocation('/download');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(true);
    direct.store.getState().setRoute('studio');
    expect(direct.store.getState().downloadOpenedFromStudio).toBe(false);
    direct.dispose();
  });

  it('caches compiled volumes across selectVolume, respects engine eviction, clears stale diagnostics on recompile failure or font upload, and enforces preflight honestly', async () => {
    const multiVolReport = makeEpubReport({
      volumes: [
        {
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 1,
          node_count: 1,
          word_count: 1000,
          estimated_pages: 12,
          estimated_spine_mm: 0.9,
          literary_containers: [],
          estimated_signature_plan: BASE_SIGNATURE_PLAN,
          first_node: 1,
          last_node: 1,
          node_ids: [1],
        },
        {
          volume_id: 2,
          title: 'Book 2',
          chapter_count: 1,
          node_count: 1,
          word_count: 1000,
          estimated_pages: 12,
          estimated_spine_mm: 0.9,
          literary_containers: [],
          estimated_signature_plan: BASE_SIGNATURE_PLAN,
          first_node: 2,
          last_node: 2,
          node_ids: [2],
        },
      ],
    });
    const compiledByEngine = new Set<number>();
    const volWarningsByVol = new Map<number, string[]>();
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => multiVolReport),
      inspectStructure: vi.fn(async () => multiVolReport),
      getVolumeSettings: vi.fn(async (volId: number) => ({
        ...makeTestVolumeSettings(),
        volume_id: volId,
        compiled_signature_plan: compiledByEngine.has(volId) ? BASE_SIGNATURE_PLAN : null,
        warnings: volWarningsByVol.get(volId) ?? [],
      })),
      compileBook: vi.fn(async (volId: number) => {
        compiledByEngine.add(volId);
        return {
          diagnostics: {
            total_pages: 12,
            blank_verso_pages: [],
            estimated_spine_mm: 1.2,
            chapters: [],
            short_trailing_pages: [
              { node_id: 1, title: 'Chapter 1', page: 12, trailing_lines: 2, trailing_fill_ratio: 0.05 },
            ],
            widows_and_orphans: [],
            image_warnings: [],
            signature_plan: BASE_SIGNATURE_PLAN,
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
        };
      }),
      registerUserFont: vi.fn(async () => {
        compiledByEngine.clear();
        return {
          families: ['Liberation Serif', 'DejaVu Serif'],
          filenames: ['DejaVuSerif.ttf'],
          skippedVariableCount: 0,
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('multi.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Compile Book 1, navigate to page 9, then recompile with preservePage: true -> stays on page 9.
    await store.getState().compileActiveVolume();
    store.getState().setActiveSpreadPage(9);
    await store.getState().compileActiveVolume({ preservePage: true });
    expect(store.getState().activeSpreadPage).toBe(9);
    expect(store.getState().compileState).toBe('ready');

    // Switch to Book 2 (uncompiled), then back to Book 1 -> Book 1 restores compiled state & page 9.
    await store.getState().selectVolume(2);
    expect(store.getState().activeVolumeId).toBe(2);
    expect(store.getState().diagnostics).toBeNull();

    await store.getState().selectVolume(1);
    expect(store.getState().activeVolumeId).toBe(1);
    expect(store.getState().compileState).toBe('ready');
    expect(store.getState().diagnostics?.total_pages).toBe(12);
    expect(store.getState().activeSpreadPage).toBe(9);

    // Export preflight never silently suppresses future warnings after a one-time "Download Anyway".
    await store.getState().requestExportPdf('reading');
    expect(store.getState().exportPreflight).toEqual({ kind: 'reading' });
    await store.getState().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(1);

    await store.getState().requestExportPdf('reading');
    expect(store.getState().exportPreflight).toEqual({ kind: 'reading' });
    store.getState().cancelExportPreflight();

    // If the engine evicts Book 1 while Book 2 is active, switching back evicts the stale UI cache.
    await store.getState().selectVolume(2);
    compiledByEngine.delete(1);
    await store.getState().selectVolume(1);
    expect(store.getState().compileState).toBe('idle');
    expect(store.getState().diagnostics).toBeNull();

    // Volume-level imposition warnings gate imposed export even before compile (matching ExportPreflightDialog).
    volWarningsByVol.set(1, ['Page range excludes pages beyond the end of the book']);
    await store.getState().selectVolume(2);
    await store.getState().selectVolume(1);
    await store.getState().requestExportPdf('imposed');
    expect(store.getState().exportPreflight?.kind).toBe('imposed');
    store.getState().cancelExportPreflight();
    volWarningsByVol.clear();

    // Registering a user font drops compiled state on the active volume (matching craft asset siblings).
    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('ready');
    await store.getState().registerUserFont(makeFile('DejaVuSerif.ttf', [0, 1, 0, 0]), true);
    expect(store.getState().compileState).toBe('idle');
    expect(store.getState().diagnostics).toBeNull();

    // If setTypography succeeds during recompileIfCompiled and compileBook fails, stale diagnostics clear.
    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('ready');
    vi.mocked(mockClient.setTypography).mockImplementationOnce(async (volId, patch) => {
      compiledByEngine.delete(volId);
      const base = { ...makeTestVolumeSettings(), volume_id: volId };
      return {
        ...base,
        compiled_signature_plan: null,
        layout: {
          ...base.layout,
          font_size_pt: patch.font_size_pt ?? base.layout.font_size_pt,
        },
      };
    });
    vi.mocked(mockClient.compileBook).mockRejectedValueOnce(new Error('Typst failed'));
    expect(
      await store.getState().updateTypography({ font_size_pt: 12 }, true, { recompileIfCompiled: true }),
    ).toBe(false);
    expect(store.getState().compileState).toBe('error');
    expect(store.getState().diagnostics).toBeNull();

    handle.dispose();
  });

  it('returns false from structural mutating actions on error and true on success', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('struct.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(
      await store.getState().setPhysicalSplits([{ title: 'Vol 1', node_ids: [1, 2] }]),
    ).toBe(true);
    vi.mocked(mockClient.setPhysicalSplits).mockRejectedValueOnce(new Error('invalid splits'));
    expect(
      await store.getState().setPhysicalSplits([{ title: 'Vol 1', node_ids: [1, 2] }]),
    ).toBe(false);

    expect(await store.getState().organizeGroup('part', 'Part I', [1, 2])).toBe(true);
    vi.mocked(mockClient.organizeLiteraryGroup).mockRejectedValueOnce(new Error('bad group'));
    expect(await store.getState().organizeGroup('part', 'Part II', [1])).toBe(false);

    expect(await store.getState().updateNode(1, 'Renamed')).toBe(true);
    vi.mocked(mockClient.updateNode).mockRejectedValueOnce(new Error('rename failed'));
    expect(await store.getState().updateNode(1, 'Broken')).toBe(false);

    expect(await store.getState().setNodeExcluded(1, true)).toBe(true);
    expect(mockClient.setNodeExcluded).toHaveBeenLastCalledWith(1, true);
    vi.mocked(mockClient.setNodeExcluded).mockRejectedValueOnce(
      new Error('cannot exclude the only printed chapter'),
    );
    expect(await store.getState().setNodeExcluded(1, true)).toBe(false);

    handle.dispose();
  });

  it('leaves projectGen and open book intact when startTutorial download fails, and closes modal targets', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: vi.fn(async () => {
        throw new Error('network offline');
      }),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('active.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().setRibbonTab('print');
    store.setState({
      activeModal: { kind: 'pageDesign', target: { kind: 'title_page' } },
      exportPreflight: { kind: 'reading' },
    });
    const genBefore = store.getState().projectGen;

    await store.getState().startTutorial();

    expect(store.getState().projectGen).toBe(genBefore);
    expect(store.getState().structure?.title).toBe('Bindery Test Book');
    expect(store.getState().canvasView).toBe('imposed');
    expect(store.getState().ribbonTab).toBe('print');
    expect(store.getState().activeModal).toBeNull();
    expect(store.getState().exportPreflight).toBeNull();
    expect(store.getState().lastError).toBe('network offline');

    // Proofing belongs to the dialog layer and leaves the inspector dock intact.
    store.getState().openInspector();
    store.getState().setProofingTool('find');
    expect(proofingToolOf(store.getState())).toBe('find');
    store.getState().setProofingTool('smart');
    expect(proofingToolOf(store.getState())).toBe('smart');
    store.getState().setProofingTool(null);
    expect(store.getState().inspectorOpen).toBe(true);

    handle.dispose();
  });

  it('skips superseded archive writes and clears replaced toast timers', async () => {
    vi.useFakeTimers();
    let releaseFirstArchive!: () => void;
    let exportCalls = 0;
    const mockClient = createMockClient({
      exportProjectArchive: vi.fn(async () => {
        exportCalls += 1;
        if (exportCalls === 1) {
          await new Promise<void>((resolve) => {
            releaseFirstArchive = resolve;
          });
          return new Uint8Array([1, 2, 3]);
        }
        return new Uint8Array([4, 5, 6]);
      }),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browserDraftStore } = browserStorage();
    const save = vi.spyOn(browserDraftStore, 'save');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const clearTimeoutSpy = vi.spyOn(globalThis, 'clearTimeout');
    try {
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('draft.epub', [0x50, 0x4b, 0x03, 0x04]));
      const docId = store.getState().activeShelfDocId;
      expect(docId).not.toBeNull();

      // Fire the first draft snapshot; it stays in flight on exportProjectArchive().
      await vi.advanceTimersByTimeAsync(1400);
      expect(exportCalls).toBe(1);
      expect(save).not.toHaveBeenCalled();

      // Trigger another edit and let its timer fire while the first export is still in flight.
      await store.getState().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      expect(exportCalls).toBe(1);

      // Finish the first snapshot; the pending reschedule must fire a second snapshot after delayMs.
      releaseFirstArchive();
      await settle();
      expect(save).not.toHaveBeenCalled();
      expect(store.getState().hasUnsavedChanges).toBe(true);

      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(exportCalls).toBe(2);
      expect(save).toHaveBeenCalledTimes(1);
      expect(store.getState().hasUnsavedChanges).toBe(false);
      expect(await browserDraftStore.read(docId!)).toMatchObject({
        kind: 'ok',
        title: 'Bindery Test Book',
        bytes: new Uint8Array([4, 5, 6]),
      });

      // Deduplicating an active toast and overflowing the 3-toast cap clear replaced timers.
      for (const existing of store.getState().toasts) {
        store.getState().dismissToast(existing.id);
      }
      clearTimeoutSpy.mockClear();
      store.getState().pushToast('ok', 'Saved');
      store.getState().pushToast('ok', 'Saved');
      expect(clearTimeoutSpy).toHaveBeenCalledTimes(1);
      expect(store.getState().toasts.length).toBe(1);

      store.getState().pushToast('neutral', 'Two');
      store.getState().pushToast('neutral', 'Three');
      store.getState().pushToast('neutral', 'Four');
      expect(clearTimeoutSpy).toHaveBeenCalledTimes(2);
      expect(store.getState().toasts.length).toBe(3);
    } finally {
      clearTimeoutSpy.mockRestore();
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('an unconfirmed archive download keeps native edits guarded and recoverable', async () => {
    vi.useFakeTimers();
    const { browserDraftStore } = browserStorage();
    const client = createShelfClient();
    client.info.capabilities.draftRecovery = true;
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client,
      browserDraftStore,
      triggerDownload,
      localStorage: null,
      sessionStorage: null,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('project.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(6000);
      await settle();
      const draft = state().activeShelfDocId!;
      expect((await browserDraftStore.read(draft)).kind).toBe('ok');
      expect(await state().exportArchive()).toBe(true);
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      state().requestCloseProject();
      await settle();
      expect(state().pendingReplace?.kind).toBe('close');
      expect(state().hasUnsavedChanges).toBe(true);
      expect((await browserDraftStore.read(draft)).kind).toBe('ok');
      state().cancelPendingReplace();
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('marks the open book unsaved when its only shelf copy is deleted, and only then', async () => {
    vi.useFakeTimers();
    const entry = (project_id: string, title: string) => ({
      project_id,
      title,
      authors: [],
      volume_count: 1,
      total_words: 10,
      archive_bytes: 2048,
      saved_at_unix: 1_700_000_000,
      checkpoints: [],
    });
    let shelf = [entry('other-book', 'Other Book')];
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      listBookshelf: vi.fn(async () => shelf),
      saveToBookshelf: vi.fn(async () => {
        const saved = entry('open-book', 'Open Book');
        shelf = [...shelf.filter((e) => e.project_id !== saved.project_id), saved];
        return saved;
      }),
      deleteFromBookshelf: vi.fn(async (id: string) => {
        shelf = shelf.filter((e) => e.project_id !== id);
        return true;
      }),
      openFromBookshelf: vi.fn(async () => makeEpubReport({ title: 'Open Book' })),
    });
    mockClient.info.capabilities.bookshelf = true;
    mockClient.info.capabilities.draftRecovery = true;
    const { browserDraftStore } = browserStorage();
    const saveDraft = vi.spyOn(browserDraftStore, 'save');
    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    try {
      const { store } = handle;
      const state = () => store.getState();
      await state().connectClient();
      await state().importManuscript(makeFile('open.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().refreshBookshelf();
      await state().updateTypography({ font_size_pt: 13 }, false);
      expect(state().hasUnsavedChanges).toBe(true);

      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
      await vi.advanceTimersByTimeAsync(6000);
      await settle();
      saveDraft.mockClear();

      // Another book's entry leaves the open book saved.
      expect(await state().deleteFromBookshelf('other-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(state().lastToast).toContain('Other Book');

      // The open book's own entry was its only save: the book is unsaved and drafted again.
      expect(await state().deleteFromBookshelf('open-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().lastToast).toContain('Open Book');
      expect(state().lastToast).not.toContain('open-book');
      await vi.advanceTimersByTimeAsync(6000);
      await settle();
      expect(saveDraft).toHaveBeenCalledTimes(1);

      // Undo and redo cannot reach the deleted save.
      await state().undo();
      expect(state().hasUnsavedChanges).toBe(true);

      // Requesting an archive leaves the last confirmed shelf save as the anchor.
      expect(await state().saveToBookshelf()).toBe(true);
      await state().exportArchive();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(await state().deleteFromBookshelf('open-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(true);

      // A book opened from the shelf depends on that entry too.
      shelf = [...shelf, entry('open-book', 'Open Book')];
      await state().refreshBookshelf();
      expect(await state().openFromBookshelf('open-book')).toBe(false);
      expect(state().pendingReplace?.kind).toBe('replace');
      await state().confirmPendingReplace('discard');
      expect(state().hasUnsavedChanges).toBe(false);
      expect(await state().deleteFromBookshelf('open-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each([
    ['session_expired', 'errors.sessionExpired'],
    ['wasm_panic', 'errors.engineCrashed'],
    ['wasm_oom', 'errors.outOfMemory'],
  ] as const)('reports a %s reset and its rejected command as one localized problem', async (code, message) => {
    const reason = new QuireError('Interrupted while reading', code);
    let reset!: (raw: string, code?: string) => void;
    const listen = (fn: typeof reset) => { reset = fn; return () => {}; };
    const client = code === 'session_expired'
      ? createShelfClient({ onSessionLost: listen })
      : createMockClient({ onFatalReset: listen });
    const { store, dispose } = createStudioStore({ createClient: async () => client });
    const state = store.getState;
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.md', '# Open'));
      state().setTextDraft('1:0', 'Change');
      vi.mocked(client.readChapter).mockImplementationOnce(async () => {
        reset(reason.message, code);
        throw reason;
      });
      await state().editBlock(1, 0, 'Change');
      expect(state().toasts.filter((toast) => toast.tone === 'danger').map((toast) => toast.message))
        .toEqual([defaultTranslator.t(message)]);
      expect(state().lastError).toBe(reason.message);
    } finally {
      dispose();
    }
  });

  it('resets the open workspace and surfaces draft recovery when the native session is lost', async () => {
    vi.useFakeTimers();
    let sessionLostListener: ((rawError: string) => void) | null = null;
    const mockClient = createMockClient({
      onSessionLost: (listener) => {
        sessionLostListener = listener;
        return () => {
          sessionLostListener = null;
        };
      },
    });
    mockClient.info.capabilities.bookshelf = true;
    mockClient.info.capabilities.draftRecovery = true;
    const { browserDraftStore } = browserStorage();

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const { store } = handle;
      await store.getState().connectClient();
      expect(store.getState().recoveredDraft).toBeNull();
      await store.getState().importManuscript(makeFile('native.epub', [0x50, 0x4b, 0x03, 0x04]));
      const draftId = store.getState().activeShelfDocId;
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      const genBefore = store.getState().projectGen;
      expect(sessionLostListener).not.toBeNull();
      sessionLostListener!('Local Quire session expired or server restarted');
      await settle();

      expect(store.getState().structure).toBeNull();
      expect(store.getState().projectGen).toBe(genBefore + 1);
      expect(store.getState().compileState).toBe('error');
      expect(store.getState().recoveredDraft).toMatchObject({
        id: draftId,
        title: 'Bindery Test Book',
        lockState: 'idle',
      });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });
  it.each(['profile', 'override'] as const)(
    'retires only a failed size check after a confirmed %s change',
    async (kind) => {
      const storage = memoryStorage();
      const limits = vi.fn(async () => {});
      const oversize = { volume_id: 1, words: 10, estimated_pages: 600, max_words: 150_000, max_pages: 500 };
      const client = createMockClient({
        setMemoryProfile: limits,
        setMaxCompilePagesOverride: limits,
        compileBook: vi.fn(async () => { throw new QuireError('Book too large', 'volume_too_large', { oversize }); }),
      });
      const handle = createStudioStore({ createClient: async () => client, localStorage: storage });
      const state = handle.store.getState;
      const change = (raised: boolean) => kind === 'profile'
        ? state().setMemoryProfile(raised ? 'balanced' : 'low_memory')
        : state().setMaxCompilePagesOverride(raised ? null : 500);
      const stored = () => storage.getItem(kind === 'profile' ? 'quire.memoryProfile' : 'quire.maxCompilePagesOverride');
      try {
        await change(false);
        const saved = stored();
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', [1]));
        await state().compileActiveVolume();
        state().setTextDraft('1:0', 'Keep this edit');
        const warning = state().toasts.find((toast) => toast.tone === 'warn')!;
        expect(warning).toBeDefined();
        state().pushToast('warn', 'Another warning');
        state().setDismissedOversize('1:10:500');
        const failed = {
          lastError: 'Book too large', lastOversizeError: oversize, dismissedOversize: '1:10:500',
          compileState: 'error', textDrafts: state().textDrafts,
        };
        expect(state()).toMatchObject(failed);
        await change(false);
        expect(state()).toMatchObject(failed);
        limits.mockRejectedValueOnce(new Error('Refused'));
        await change(true);
        expect(state()).toMatchObject(failed);
        expect(stored()).toBe(saved);
        expect(state().toasts.at(-1)?.tone).toBe('danger');

        let release!: () => void;
        limits.mockImplementationOnce(() => new Promise<void>((resolve) => { release = resolve; }));
        const pending = change(true);
        expect(state()).toMatchObject(failed);
        expect(stored()).toBe(saved);
        release();
        await pending;
        expect(state()).toMatchObject({
          memoryProfile: 'balanced', maxCompilePagesOverride: null,
          lastError: null, lastOversizeError: null, dismissedOversize: null,
          compileState: 'idle', textDrafts: failed.textDrafts, hasUnsavedChanges: true,
        });
        expect(state().toasts).not.toContain(warning);
        expect(state().toasts.some((toast) => toast.message === 'Another warning')).toBe(true);
        expect(state().problemLog.some((entry) => entry.raw === 'Book too large')).toBe(true);
        expect(stored()).toBe(kind === 'profile' ? 'balanced' : null);
        expect(client.compileBook).toHaveBeenCalledTimes(1);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each([
    { refused: true, choices: [] },
    { refused: true, choices: ['fast', 'low_memory'] },
    { refused: false, choices: ['fast'] },
  ] as const)('orders startup and later limit choices ($refused, $choices)', async ({ refused, choices }) => {
    let release!: () => void;
    const startup = new Promise<void>((resolve) => { release = resolve; });
    const restore = async () => {
      await startup;
      if (refused) throw new Error('Refused');
    };
    const profile = vi.fn(async () => {}).mockImplementationOnce(restore);
    const override = vi.fn(async () => {}).mockImplementationOnce(restore);
    const client = createMockClient({ setMemoryProfile: profile, setMaxCompilePagesOverride: override });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().setMemoryProfile('low_memory');
      await state().setMaxCompilePagesOverride(500);
      const boot = state().connectClient();
      await settle();
      expect(profile).toHaveBeenCalledWith('low_memory');
      const writes = choices.flatMap((choice) => [
        state().setMemoryProfile(choice),
        state().setMaxCompilePagesOverride(choice === 'fast' ? 1200 : 500),
      ]);
      expect(profile).toHaveBeenCalledTimes(1);
      release();
      await Promise.all([boot, ...writes]);
      const latest = choices.at(-1);
      expect(state()).toMatchObject({
        memoryProfile: latest ?? 'balanced',
        maxCompilePagesOverride: latest === 'fast' ? 1200 : latest ? 500 : null,
      });
      expect(override).toHaveBeenCalledWith(500);
      if (choices.length) expect(state().toasts.some((toast) => toast.tone === 'danger')).toBe(false);
    } finally {
      release();
      handle.dispose();
    }
  });

  it('orders rapid limit choices without retiring a later project failure', async () => {
    let release!: () => void;
    const blocked = new Promise<void>((resolve) => { release = resolve; });
    const setMemoryProfile = vi.fn(async () => {}).mockImplementationOnce(() => blocked);
    const client = createMockClient({ setMemoryProfile });
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const first = state().setMemoryProfile('low_memory');
      const last = state().setMemoryProfile('fast');
      expect(setMemoryProfile).toHaveBeenCalledTimes(1);
      await state().importManuscript(makeFile('other.epub', [1]));
      const failure = { volume_id: 1, words: 500_000, estimated_pages: 50, max_words: 450_000, max_pages: 1500 };
      handle.store.setState({ lastError: 'Later failure', lastOversizeError: failure, compileState: 'error' });
      release();
      await Promise.all([first, last]);
      expect(setMemoryProfile.mock.calls).toEqual([['low_memory'], ['fast']]);
      expect(state()).toMatchObject({
        memoryProfile: 'fast', lastError: 'Later failure', lastOversizeError: failure, compileState: 'error',
      });
      handle.store.setState({ lastError: 'Different failure', lastOversizeError: null });
      await state().setMaxCompilePagesOverride(1200);
      expect(state()).toMatchObject({ lastError: 'Different failure', compileState: 'error' });
    } finally {
      release();
      handle.dispose();
    }
  });

  it('leaves PDF rotation advice dismissed across compile limit changes', async () => {
    const client = createMockClient();
    const handle = createStudioStore({ createClient: async () => client });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().importPdf(makeFile('book.pdf', [0x25, 0x50, 0x44, 0x46]));
      state().setDismissedOversize('turn:1');
      await state().setMemoryProfile('fast');
      await state().setMaxCompilePagesOverride(3000);
      expect(state()).toMatchObject({ isPdfProject: true, dismissedOversize: 'turn:1', compileState: 'ready' });
    } finally {
      handle.dispose();
    }
  });

  it('invokes client.closeProject on closeProject and stores structured lastOversizeError without regex parsing', async () => {
    const mockClient = createMockClient({
      compileBook: vi.fn(async () => {
        throw new QuireError('reworded oversize failure with no numbers', 'volume_too_large', {
          oversize: {
            volume_id: 1,
            words: 600_000,
            estimated_pages: 2_000,
            max_words: 450_000,
            max_pages: 1_500,
          },
        });
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('error');
    expect(store.getState().lastOversizeError).toEqual({
      volume_id: 1,
      words: 600_000,
      estimated_pages: 2_000,
      max_words: 450_000,
      max_pages: 1_500,
    });

    const genBeforeClose = store.getState().projectGen;
    await store.getState().closeProject();
    expect(mockClient.closeProject).toHaveBeenCalledTimes(1);
    expect(store.getState().structure).toBeNull();
    expect(store.getState().lastOversizeError).toBeNull();
    expect(store.getState().projectGen).toBe(genBeforeClose + 1);

    handle.dispose();
  });

  it('serializes closeProject before an immediately queued importManuscript so close cannot race or revoke the new session', async () => {
    const order: string[] = [];
    let releaseClose!: () => void;
    const mockClient = createMockClient({
      closeProject: vi.fn(async () => {
        order.push('close:start');
        await new Promise<void>((resolve) => {
          releaseClose = resolve;
        });
        order.push('close:end');
      }),
      importManuscript: vi.fn(async (filename: string) => {
        order.push(`import:${filename}`);
        return makeEpubReport();
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('first.epub', [0x50, 0x4b, 0x03, 0x04]));
    order.length = 0;

    // Trigger closeProject and immediately drop a new EPUB before closeProject finishes.
    const closeP = store.getState().closeProject();
    const importP = store.getState().importManuscript(makeFile('second.epub', [0x50, 0x4b, 0x03, 0x04]));
    await Promise.resolve();
    await Promise.resolve();
    expect(order).toEqual(['close:start']);

    releaseClose();
    await Promise.all([closeP, importP]);
    expect(order).toEqual(['close:start', 'close:end', 'import:second.epub']);
    expect(store.getState().structure?.title).toBe('Bindery Test Book');

    handle.dispose();
  });

  it('guards close and book replacement while a typography or imposition patch is still in flight', async () => {
    let releaseTypo!: () => void;
    let releaseImp!: () => void;
    const mockClient = createShelfClient({
      setTypography: vi.fn(async (_volId, patch) => {
        await new Promise<void>((resolve) => {
          releaseTypo = resolve;
        });
        const base = makeTestVolumeSettings();
        return {
          ...base,
          layout: {
            ...base.layout,
            font_size_pt: patch.font_size_pt ?? base.layout.font_size_pt,
          },
        };
      }),
      setImposition: vi.fn(async (_volId, patch) => {
        await new Promise<void>((resolve) => {
          releaseImp = resolve;
        });
        const base = makeTestVolumeSettings();
        return {
          ...base,
          imposition: {
            ...base.imposition,
            sheet_margin_mm: patch.sheet_margin_mm ?? base.imposition.sheet_margin_mm,
          },
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('inflight.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Start an in-flight typography write: hasUnsavedChanges is still false, yet close must prompt.
    const typoP = store.getState().updateTypography({ font_size_pt: 11.5 }, false);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    store.getState().requestCloseProject();
    expect(store.getState().pendingReplace?.kind).toBe('close');
    store.getState().cancelPendingReplace();

    // Replacement must also prompt while the write is still in flight.
    const replaceOk = await store
      .getState()
      .importManuscript(makeFile('other.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(replaceOk).toBe(false);
    expect(store.getState().pendingReplace?.kind).toBe('replace');
    store.getState().cancelPendingReplace();

    releaseTypo();
    await typoP;
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Save to clear hasUnsavedChanges, then verify in-flight imposition write also triggers the guard.
    expect(await store.getState().saveToBookshelf()).toBe(true);
    expect(store.getState().hasUnsavedChanges).toBe(false);
    const impP = store.getState().updateImposition({ sheet_margin_mm: 5 });
    expect(store.getState().hasUnsavedChanges).toBe(false);
    store.getState().requestCloseProject();
    expect(store.getState().pendingReplace?.kind).toBe('close');
    store.getState().cancelPendingReplace();

    releaseImp();
    await impP;
    handle.dispose();
  });

  it('targets the crashed tab own document on wasm_oom rather than a newer peer tab document, and leaves wasm_panic unmarked', async () => {
    let fireFatal: ((rawError: string, code?: string) => void) | null = null;
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Own Crashed Book' })),
      onFatalReset: vi.fn((cb) => {
        fireFatal = cb;
        return () => {
          fireFatal = null;
        };
      }),
    });
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-mine', 'Own Crashed Book', new Uint8Array([1, 2]), 1_700_000_010);
    const peer = peerTab(browser);
    await peer.tryLockDoc('doc-peer-newer');
    peer.activateDoc('doc-peer-newer');
    await peer.save('doc-peer-newer', 'Peer Live Book', new Uint8Array([9, 9]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      browserDraftStore,
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(fireFatal).not.toBeNull();
    await store.getState().openFromBookshelf('doc-mine');
    expect(store.getState().activeShelfDocId).toBe('doc-mine');

    // Typed wasm_panic never marks recovery as after-OOM, even if rawError mentions allocation.
    fireFatal!('panic inside allocation helper', 'wasm_panic');
    await settle();
    expect(store.getState().recoveredDraft).toBeNull();

    // Reopen doc-mine, then fire typed wasm_oom: recovery targets doc-mine, never the newer peer doc.
    await store.getState().openFromBookshelf('doc-mine');
    fireFatal!('opaque worker abort', 'wasm_oom');
    await settle();
    expect(store.getState().recoveredDraft).toMatchObject({ id: 'doc-mine', afterOom: true });

    handle.dispose();
  });
  it('surfaces a warning toast when archive export omits a restricted native system font', async () => {
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      exportProjectArchiveWithReport: vi.fn(async () => ({
        bytes: new Uint8Array([0x50, 0x4b, 0x03, 0x04]),
        warnings: [
          "system font 'Locked Serif' has restricted embedding permissions and was not embedded in this .quire archive",
        ],
        structured_warnings: [
          {
            code: 'general' as const,
            message:
              "system font 'Locked Serif' has restricted embedding permissions and was not embedded in this .quire archive",
            informational: false,
            detail: {
              kind: 'system_font_not_embedded' as const,
              family: 'Locked Serif',
              reason: 'restricted_license' as const,
            },
          },
        ],
      })),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    await store.getState().exportArchive();

    expect(triggerDownload).toHaveBeenCalledTimes(1);
    const toast = store.getState().toasts.at(-1);
    expect(toast?.tone).toBe('warn');
    expect(toast?.message).toContain('Locked Serif');
    expect(toast?.message).toContain('restricted embedding permissions');
    handle.dispose();
  });

  it('returns cleanly to saved state after undoing applyPreset or applyReplaceManuscript', async () => {
    let undoDepth = 0;
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => {
        undoDepth = 0;
        return makeEpubReport({ undo_depth: 0 });
      }),
      inspectStructure: vi.fn(async () => makeEpubReport({ undo_depth: undoDepth })),
      applyPreset: vi.fn(async () => {
        undoDepth += 1;
        return {
          preset_name: 'House Style',
          volumes_updated: [1],
          kept: [],
          direction_applied: false,
          pdf_imposition_only: false,
          state_version: 2,
          warnings: [],
          structured_warnings: [],
        };
      }),
      applyReplaceManuscript: vi.fn(async () => {
        undoDepth += 1;
        return makeEpubReport({ undo_depth: undoDepth });
      }),
      undo: vi.fn(async () => {
        undoDepth = Math.max(0, undoDepth - 1);
        return {
          reverted_action: 'apply_preset',
          scope: { affects_text: false },
          remaining_undo_depth: undoDepth,
          redo_depth: 1,
          warnings: [],
          structured_warnings: [],
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // 1. Apply preset -> dirty; undo -> clean saved state (`hasUnsavedChanges === false`).
    const presetRes = await store.getState().applyPreset('{"schema_version":1,"name":"House"}');
    expect(presetRes).not.toBeNull();
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // 2. Seed stale node-keyed UI state, apply replace -> clears drafts/skips & marks dirty;
    //    undo -> returns cleanly to saved state (`hasUnsavedChanges === false`)!
    store.getState().setInspectorOverrideDraft(1, { leading_delta_pt: -0.3, tracking_em: -0.01, drop_cap_asset: null });
    store.getState().patchEditTool({ skippedKeys: ['1:0:0', '2:1:0'] });
    const replaceRes = await store.getState().applyReplaceManuscript({
      stage_id: 'replace-1',
      expected_state_version: 1,
      source_digest: 'a'.repeat(64),
    });
    expect(replaceRes).toEqual({ ok: true });
    expect(store.getState().inspectorOverrideDrafts).toEqual({});
    expect(store.getState().editTool.skippedKeys).toEqual([]);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(false);

    handle.dispose();
  });

  it('discards stale stageReplaceManuscript when projectGen changes mid-flight and returns typed stale_preview code', async () => {
    let releaseStage!: () => void;
    const discardSpy = vi.fn(async () => true);
    const mockClient = createMockClient({
      stageReplaceManuscript: vi.fn(
        () =>
          new Promise<ReplaceManuscriptStageReport>((resolve) => {
            releaseStage = () =>
              resolve({
                stage_id: 'replace-stale',
                state_version: 1,
                source_digest: 'b'.repeat(64),
                options: {
                  preserve_nudges: false,
                  image_conflict_policy: 'preserve_quire_replaced' as const,
                  chrome_asset_policy: 'promote_to_custom' as const,
                  structure_policy: 'auto' as const,
                },
                before_chapters: 2,
                after_chapters: 2,
                matched_chapters: 2,
                matched_by_position_fallback: 0,
                added_chapters: [],
                added_chapters_omitted: 0,
                removed_chapters: [],
                removed_chapters_omitted: 0,
                splits_status: 'preserved' as const,
                replaced_image_conflicts: [],
                replaced_image_conflicts_omitted: 0,
                lost_containers: [],
                lost_containers_omitted: 0,
                lost_user_renames_or_exclusions: [],
                lost_user_renames_or_exclusions_omitted: 0,
                chrome_assets: [],
                chrome_assets_omitted: 0,
                images_preserved_overrides: 0,
                images_dropped_overrides: 0,
                chapter_overrides_migrated: 0,
                chapter_overrides_dropped: 0,
                divider_overrides_migrated: 0,
                divider_overrides_dropped: 0,
                added_pages_preserved: 0,
                added_pages_dropped: [],
                added_pages_dropped_omitted: 0,
                keep_with_next_cleared: 0,
                excluded_chapters_kept: 0,
                review_rows: [],
                review_rows_omitted: 0,
                undo_available: true,
                undo_warning: null,
                import_warnings: [],
                structured_import_warnings: [],
              });
          }),
      ),
      discardReplaceManuscript: discardSpy,
      applyReplaceManuscript: vi.fn(async () => {
        throw new QuireError('Project state changed', 'stale_preview');
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // 1. Typed stale_preview return from applyReplaceManuscript.
    const staleApply = await store.getState().applyReplaceManuscript({
      stage_id: 'replace-1',
      expected_state_version: 1,
      source_digest: 'a'.repeat(64),
    });
    expect(staleApply).toEqual({ ok: false, code: 'stale_preview' });

    // 2. Stage starts, then project closes (bumping projectGen) before stage resolves.
    const stagePromise = store
      .getState()
      .stageReplaceManuscript('v2.md', new Uint8Array([0x23, 0x20, 0x41]));
    await vi.waitFor(() => {
      expect(mockClient.stageReplaceManuscript).toHaveBeenCalledTimes(1);
    });
    await store.getState().closeProject();
    releaseStage();
    const res = await stagePromise;
    expect(res).toBeNull();
    expect(discardSpy).toHaveBeenCalledTimes(1);
    expect(discardSpy).toHaveBeenCalledWith('replace-stale');

    // 3. Store discardReplaceManuscript forwards an explicit stageId.
    await store.getState().discardReplaceManuscript('replace-99');
    expect(discardSpy).toHaveBeenCalledTimes(2);
    expect(discardSpy).toHaveBeenLastCalledWith('replace-99');

    handle.dispose();
  });

  it('removes an entry whose bytes are gone on restore, and a new import never overwrites a recoverable entry', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    await browserDraftStore.list();
    browser.idb.seedRaw('draft_meta', { id: 'doc-ghost', title: 'Ghost Draft', savedAtUnix: 1_700_000_050, sizeBytes: 4096 });
    browser.idb.seedEntry('doc-second', 'Second Book', new Uint8Array([7, 7]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const { store } = handle;
      await store.getState().connectClient();
      expect(store.getState().bookshelf.map((d) => d.id)).toEqual(['doc-ghost', 'doc-second']);

      await store.getState().restoreDraft('doc-ghost');
      expect(browser.idb.ids()).toEqual(['doc-second']);
      expect(store.getState().bookshelf.map((d) => d.id)).toEqual(['doc-second']);
      expect(store.getState().lastToast).toContain('Ghost Draft');
      expect(store.getState().structure).toBeNull();

      await store.getState().importManuscript(makeFile('other.epub', [0x50, 0x4b, 0x03, 0x04]));
      const fresh = store.getState().activeShelfDocId;
      expect(fresh).not.toBeNull();
      expect(fresh).not.toBe('doc-second');
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(browser.idb.ids()).toEqual([fresh, 'doc-second'].sort());
      expect(await browserDraftStore.read('doc-second')).toMatchObject({ bytes: new Uint8Array([7, 7]) });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('keeps stored entries intact across wasm_oom, transient failures, corrupt rows, and archive_failed, and copies peer-held entries', async () => {
    const loadProjectArchive = vi.fn(async (): Promise<StructureReport> => {
      throw new QuireError('WASM memory exhausted', 'wasm_oom');
    });
    const mockClient = createMockClient({ loadProjectArchive });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-foreign', 'Foreign Book', new Uint8Array([1]), 1_700_000_003);
    browser.idb.seedEntry('doc-legacy', 'Legacy Book', new Uint8Array([2]), 1_700_000_002);
    browser.idb.seedRaw('drafts', { id: 'doc-corrupt', title: 'Corrupt Book', savedAtUnix: 'bad', bytes: new Uint8Array([4]) });
    browser.idb.seedRaw('draft_meta', { id: 'doc-corrupt', title: 'Corrupt Book', savedAtUnix: 1_700_000_001, sizeBytes: 1 });
    const peer = peerTab(browser);
    await peer.tryLockDoc('doc-peer');
    peer.activateDoc('doc-peer');
    await peer.save('doc-peer', 'Peer Book', new Uint8Array([3, 3]));
    const allIds = ['doc-corrupt', 'doc-foreign', 'doc-legacy', 'doc-peer'];

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(store.getState().bookshelf.map((d) => d.id).sort()).toEqual(allIds);

    // wasm_oom keeps the entry and releases the lock taken for the attempt.
    await store.getState().restoreDraft('doc-foreign');
    expect(browser.idb.ids()).toEqual(allIds);
    expect(store.getState().lastError).toContain('WASM memory exhausted');
    await settle();
    expect(browser.locks.holder(docLockName('doc-foreign'))).toBeUndefined();

    // A transient IndexedDB error keeps the entry too.
    browser.idb.failNext('get', 'error');
    store.setState({ lastError: null });
    await store.getState().restoreDraft('doc-foreign');
    expect(browser.idb.ids()).toEqual(allIds);
    expect(store.getState().lastError).not.toBeNull();

    // Corrupt storage records warn without silently deleting the stored row.
    await store.getState().openFromBookshelf('doc-corrupt');
    expect(browser.idb.ids()).toEqual(allIds);
    expect(store.getState().lastToast).toBe(
      defaultTranslator.t('toast.draftCorrupt', { title: 'Corrupt Book' }),
    );

    // archive_failed surfaces the error while preserving bytes so the user can download or delete explicitly.
    store.setState({ lastError: null });
    loadProjectArchive.mockRejectedValueOnce(new QuireError('corrupt zip archive', 'archive_failed'));
    await store.getState().restoreDraft('doc-legacy');
    expect(browser.idb.ids()).toEqual(allIds);
    expect(store.getState().lastError).toContain('corrupt zip archive');
    await settle();
    expect(browser.locks.holder(docLockName('doc-legacy'))).toBeUndefined();

    // Restoring an entry another tab holds opens a copy on a fresh document with a distinct title.
    loadProjectArchive.mockResolvedValueOnce(makeEpubReport({ title: 'Peer Book' }));
    await store.getState().restoreDraft('doc-peer');
    expect(store.getState().structure?.title).toBe('Peer Book (2)');
    const copyId = store.getState().activeShelfDocId;
    expect(copyId).not.toBeNull();
    expect(copyId).not.toBe('doc-peer');
    expect(browser.locks.holder(docLockName('doc-peer'))).toBe('peer');
    expect(await peer.read('doc-peer')).toMatchObject({ bytes: new Uint8Array([3, 3]) });

    handle.dispose();
  });

  it('keeps the last completed browser save on Home, replacement and reload, including a quick import', async () => {
    vi.useFakeTimers();
    let exportedBytes = new Uint8Array([9, 9]);
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Previous Tab Book' })),
      exportProjectArchive: vi.fn(async () => exportedBytes),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-prev', 'Previous Tab Book', new Uint8Array([1, 1]), 1_700_000_001);
    browser.idb.seedEntry('doc-unrelated', 'Unrelated Book', new Uint8Array([2, 2]), 1_699_999_000);

    let importedId: string;
    const handle1 = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const s1 = () => handle1.store.getState();
      await s1().connectClient();
      expect(s1().bookshelf.map((d) => d.id)).toEqual(['doc-prev', 'doc-unrelated']);

      await s1().restoreDraft('doc-prev');
      expect(s1().activeShelfDocId).toBe('doc-prev');
      expect(browser.locks.holder(docLockName('doc-prev'))).toBe('tab');

      exportedBytes = new Uint8Array([7, 7, 7]);
      await s1().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-prev')).toMatchObject({ bytes: new Uint8Array([7, 7, 7]) });

      s1().requestCloseProject();
      expect(s1().pendingReplace).toBeNull();
      await settle();
      expect(s1().structure).toBeNull();
      expect(browser.idb.ids()).toEqual(['doc-prev', 'doc-unrelated']);
      expect(browser.locks.holder(docLockName('doc-prev'))).toBeUndefined();
      expect(await browserDraftStore.read('doc-prev')).toMatchObject({ bytes: new Uint8Array([7, 7, 7]) });
      expect(s1().bookshelf.find((d) => d.id === 'doc-prev')?.lockState).toBe('idle');

      // An explicit save is superseded by the next completed edit.
      await s1().openFromBookshelf('doc-prev');
      exportedBytes = new Uint8Array([4, 4, 4, 4]);
      await s1().updateTypography({ font_size_pt: 14 }, false);
      expect(await s1().saveToBookshelf()).toBe(true);
      expect(await browserDraftStore.read('doc-prev')).toMatchObject({ bytes: new Uint8Array([4, 4, 4, 4]) });

      exportedBytes = new Uint8Array([8, 8]);
      await s1().updateTypography({ font_size_pt: 15 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-prev')).toMatchObject({ bytes: new Uint8Array([8, 8]) });

      expect(await s1().openFromBookshelf('doc-unrelated')).toBe(true);
      expect(s1().pendingReplace).toBeNull();
      expect(s1().activeShelfDocId).toBe('doc-unrelated');
      expect(await browserDraftStore.read('doc-prev')).toMatchObject({ bytes: new Uint8Array([8, 8]) });

      await s1().closeProject();
      await s1().importManuscript(makeFile('quick.epub', [0x50, 0x4b, 0x03, 0x04]));
      importedId = s1().activeShelfDocId!;
      expect(s1().browserSave).toBe('pending');
      expect(browser.idb.ids()).not.toContain(importedId);
      s1().requestCloseProject();
      await settle();
      expect(s1().structure).toBeNull();
      expect(s1().pendingReplace).toBeNull();
      expect(browser.idb.ids()).toContain(importedId);
    } finally {
      handle1.dispose();
      vi.useRealTimers();
    }

    const reloaded = peerTab(browser, 'tab-reloaded');
    const handle2 = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore: reloaded,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle2.store.getState().connectClient();
    expect(handle2.store.getState().bookshelf.map((d) => d.id)).toEqual([importedId, 'doc-prev', 'doc-unrelated']);
    handle2.dispose();
  });

  it('downloads the open book from the engine even when browser storage is behind or unavailable', async () => {
    const latest = new Uint8Array([8, 9, 10]);
    const client = createMockClient({
      exportProjectArchiveWithReport: async () => ({ bytes: latest, warnings: [], structured_warnings: [] }),
    });
    client.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    const old = new Uint8Array([1, 2, 3]);
    browser.idb.seedEntry('working', 'Open', old, 100);
    const download = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, triggerDownload: download,
      localStorage: null, sessionStorage: null,
    });
    const state = () => handle.store.getState();
    try {
      await state().connectClient();
      expect(await state().openFromBookshelf('working')).toBe(true);
      await state().updateTypography({ font_size_pt: 13 }, false);
      browser.idb.outage = 'throw';
      expect(await handle.flushBrowserSave()).toBe(false);
      expect(await state().downloadFromBookshelf('working')).toBe(true);
      expect(download.mock.calls[0]?.[0]).toEqual(latest);
      expect(state().browserSave).toBe('failed');
      expect(state().hasUnsavedChanges).toBe(true);
      state().requestCloseProject();
      await settle();
      expect(state().pendingReplace).toMatchObject({ browserReason: 'storage' });
      await state().confirmPendingReplace('discard');
      expect(state().structure).toBeNull();
      browser.idb.outage = null;
      expect(await browserDraftStore.read('working')).toMatchObject({ bytes: old });
    } finally {
      handle.dispose();
    }
  });

  it('keeps the engine and shelf identity together when a second import races an accepted file', async () => {
    let release!: (value: StructureReport) => void;
    const load = vi.fn(() => new Promise<StructureReport>((resolve) => { release = resolve; }));
    const client = createMockClient({ importManuscript: load });
    client.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('previous', 'Previous', new Uint8Array([7]), 100);
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, localStorage: null, sessionStorage: null,
    });
    const state = () => handle.store.getState();
    try {
      await state().connectClient();
      await state().openFromBookshelf('previous');
      const importing = state().importManuscript(makeFile('next.epub', [0x50, 0x4b, 0x03, 0x04]));
      await settle();
      expect(load).toHaveBeenCalledTimes(1);
      const extra = state().importManuscript(makeFile('invalid.epub', [0]));
      release(makeEpubReport({ title: 'Next' }));
      expect(await importing).toBe(true);
      expect(await extra).toBe(false);
      expect(load).toHaveBeenCalledTimes(1);
      expect(state().activeShelfDocId).not.toBe('previous');
      expect(await handle.flushBrowserSave()).toBe(true);
      expect(await browserDraftStore.read(state().activeShelfDocId!)).toMatchObject({ title: 'Next' });
      expect(await browserDraftStore.read('previous')).toMatchObject({ bytes: new Uint8Array([7]) });
    } finally {
      handle.dispose();
    }
  });

  it('keeps an entry on invalid_input and never deletes or overwrites an entry another live tab holds', async () => {
    const loadProjectArchive = vi.fn(async (): Promise<StructureReport> => {
      throw new QuireError('Upload token expired', 'invalid_input');
    });
    const mockClient = createMockClient({ loadProjectArchive });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-dead', 'Dead Tab Draft', new Uint8Array([1]), 1_700_000_000);
    const peer = peerTab(browser);
    await peer.tryLockDoc('doc-live');
    peer.activateDoc('doc-live');
    await peer.save('doc-live', 'Live Tab Draft', new Uint8Array([5, 5]));
    const allIds = ['doc-dead', 'doc-live'];

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(store.getState().bookshelf.find((d) => d.id === 'doc-live')?.lockState).toBe('other_tab');

    // invalid_input is not proof of corruption.
    await store.getState().restoreDraft('doc-dead');
    expect(browser.idb.ids()).toEqual(allIds);

    // Even archive_failed never deletes an entry a live peer holds; restoring it reads a copy.
    loadProjectArchive.mockRejectedValueOnce(new QuireError('corrupt archive', 'archive_failed'));
    await store.getState().restoreDraft('doc-live');
    expect(browser.idb.ids()).toEqual(allIds);

    loadProjectArchive.mockResolvedValueOnce(makeEpubReport({ title: 'Live Tab Draft' }));
    await store.getState().restoreDraft('doc-live');
    expect(store.getState().activeShelfDocId).not.toBe('doc-live');
    expect(browser.idb.ids()).toEqual(allIds);

    // Discarding a Browser Storage recovery draft never deletes the peer's entry.
    await store.getState().discardDraft('doc-live');
    expect(browser.idb.ids()).toEqual(allIds);
    expect(await peer.read('doc-live')).toMatchObject({ bytes: new Uint8Array([5, 5]) });

    handle.dispose();
  });

  it('starts a fresh document after a transient boot listing error, and restoring an own idle entry updates it in place', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Own Draft Book' })),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-own', 'Own Draft Book', new Uint8Array([9, 9]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      // Storage is unreadable at boot, so the shelf looks empty.
      browser.idb.outage = 'throw';
      await handle.store.getState().connectClient();
      expect(handle.store.getState().bookshelf).toEqual([]);
      browser.idb.outage = null;

      // Importing still writes a fresh document and leaves the unseen entry alone.
      await handle.store.getState().importManuscript(makeFile('rtl.epub', [0x50, 0x4b, 0x03, 0x04]));
      const fresh = handle.store.getState().activeShelfDocId;
      expect(fresh).not.toBe('doc-own');
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(browser.idb.ids()).toEqual([fresh, 'doc-own'].sort());
      expect(await browserDraftStore.read('doc-own')).toMatchObject({ bytes: new Uint8Array([9, 9]) });
    } finally {
      handle.dispose();
    }

    const handle2 = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore: peerTab(browser, 'tab-reloaded'),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const s2 = () => handle2.store.getState();
      await s2().connectClient();
      const before = browser.idb.ids();
      await s2().restoreDraft('doc-own');
      expect(s2().activeShelfDocId).toBe('doc-own');
      await s2().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(browser.idb.ids()).toEqual(before);
      expect(await browserDraftStore.read('doc-own')).toMatchObject({ bytes: new Uint8Array([1, 2, 3]) });
    } finally {
      handle2.dispose();
      vi.useRealTimers();
    }
  });

  it('warns on the first failed import save when the browser shelf is full without repeating on each edit', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    seedFullShelf(browser);
    const save = vi.spyOn(browserDraftStore, 'save');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(save).toHaveBeenCalledTimes(1);
      expect(await save.mock.results[0]!.value).toMatchObject({ kind: 'full', maxEntries: MAX_BROWSER_DRAFTS });
      expect(store.getState().browserSave).toBe('failed');
      expect(store.getState().toasts.some((t) => t.tone === 'warn')).toBe(true);

      await store.getState().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(save).toHaveBeenCalledTimes(2);
      const warnToasts = store.getState().toasts.filter((t) => t.tone === 'warn');
      expect(warnToasts).toHaveLength(1);
      expect(warnToasts[0]!.message).toContain(String(MAX_BROWSER_DRAFTS));

      // Further edits in the same project do not spam repeated full-storage toasts.
      store.getState().dismissToast(warnToasts[0]!.id);
      await store.getState().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(save).toHaveBeenCalledTimes(3);
      expect(store.getState().toasts.some((t) => t.tone === 'warn')).toBe(false);
      expect(browser.idb.ids()).toHaveLength(MAX_BROWSER_DRAFTS);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('opens the shelf from the storage-full toast without closing the book, and deleting an idle entry unblocks saving at once', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    seedFullShelf(browser);

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      const docId = state().activeShelfDocId;
      const gen = state().projectGen;
      const warn = state().toasts.find((t) => t.tone === 'warn');
      expect(warn?.action?.label).toBe(defaultTranslator.t('bookshelf.manage'));

      warn!.action!.onClick();
      expect(state().bookshelfOpen).toBe(true);
      expect(state().structure?.title).toBe('Bindery Test Book');
      expect(state().projectGen).toBe(gen);
      expect(state().activeShelfDocId).toBe(docId);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(browser.idb.ids()).not.toContain(docId);

      expect(await state().deleteFromBookshelf('seed-0')).toBe(true);
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(state().activeShelfDocId).toBe(docId);
      expect(browser.idb.ids()).toContain(docId);
      expect(browser.idb.ids()).toHaveLength(MAX_BROWSER_DRAFTS);
      expect(state().shelfUsage).toEqual({
        count: MAX_BROWSER_DRAFTS,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: expect.any(Number),
      });
      expect(state().bookshelf.find((e) => e.id === docId)?.lockState).toBe('this_tab');
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('downloads a Browser Storage entry as .quire without closing or disturbing the open book', async () => {
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-other', 'Other Book', new Uint8Array([7, 7]));
    const triggerDownload = vi.fn();

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload,
    });
    const state = () => handle.store.getState();
    await state().connectClient();
    await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await state().updateTypography({ font_size_pt: 13 }, false);
    const before = {
      title: state().structure?.title,
      gen: state().projectGen,
      docId: state().activeShelfDocId,
      unsaved: state().hasUnsavedChanges,
      locks: browser.locks.heldNames(),
    };

    expect(await state().downloadFromBookshelf('doc-other')).toBe(true);
    expect(triggerDownload).toHaveBeenCalledTimes(1);
    const [bytes, filename, mime] = triggerDownload.mock.calls[0]!;
    expect(bytes).toEqual(new Uint8Array([7, 7]));
    expect(filename).toMatch(/\.quire$/);
    expect(mime).toBe('application/octet-stream');
    await settle();
    expect({
      title: state().structure?.title,
      gen: state().projectGen,
      docId: state().activeShelfDocId,
      unsaved: state().hasUnsavedChanges,
      locks: browser.locks.heldNames(),
    }).toEqual(before);
    expect(browser.idb.ids()).toContain('doc-other');

    handle.dispose();
  });

  it('opens a copy of a peer-held entry on a fresh document, after protecting unapplied text, and leaves the peer intact', async () => {
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Peer Book' })),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    const peer = peerTab(browser);
    await peer.tryLockDoc('doc-peer');
    peer.activateDoc('doc-peer');
    await peer.save('doc-peer', 'Peer Book', new Uint8Array([3, 3]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const state = () => handle.store.getState();
    await state().connectClient();

    // Opening the peer's entry itself is refused.
    expect(await state().openFromBookshelf('doc-peer')).toBe(false);
    expect(state().lastToast).toBe(defaultTranslator.t('toast.draftOpenInAnotherTab'));
    expect(state().structure).toBeNull();

    await state().importManuscript(makeFile('mine.epub', [0x50, 0x4b, 0x03, 0x04]));
    await state().updateTypography({ font_size_pt: 13 }, false);
    const ownDocId = state().activeShelfDocId;

    state().setTextDraft('1:0', 'Text the engine cannot archive yet');
    expect(await state().openFromBookshelf('doc-peer', { asCopy: true })).toBe(false);
    expect(state().pendingReplace).toMatchObject({ kind: 'replace', incomingName: 'Peer Book' });
    expect(state().structure?.title).toBe('Bindery Test Book');
    expect(state().activeShelfDocId).toBe(ownDocId);

    await state().confirmPendingReplace('discard');
    expect(await browserDraftStore.read(ownDocId!)).toMatchObject({ kind: 'ok' });
    expect(state().structure?.title).toBe('Peer Book (2)');
    const copyId = state().activeShelfDocId;
    expect(copyId).not.toBeNull();
    expect(copyId).not.toBe('doc-peer');
    expect(copyId).not.toBe(ownDocId);
    expect(state().hasUnsavedChanges).toBe(true);
    expect(state().bookshelfOpen).toBe(false);
    expect(browser.locks.holder(docLockName(copyId!))).toBe('tab');
    expect(browser.locks.holder(docLockName('doc-peer'))).toBe('peer');
    expect(await peer.read('doc-peer')).toMatchObject({ title: 'Peer Book', bytes: new Uint8Array([3, 3]) });
    expect(state().bookshelf.find((e) => e.id === 'doc-peer')?.lockState).toBe('other_tab');

    handle.dispose();
  });

  it('warns on a stale editor and lets it back up without replacing the newer archive', async () => {
    const { browser, browserDraftStore } = browserStorage();
    const peer = peerTab(browser);
    browser.idb.seedEntry('book', 'Original', new Uint8Array([1]));
    const local = new Uint8Array([3]);
    const client = createMockClient({
      exportProjectArchive: async () => local,
      exportProjectArchiveWithReport: async () => ({ bytes: local, warnings: [], structured_warnings: [] }),
    });
    client.info.capabilities.draftRecovery = true;
    const download = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, triggerDownload: download,
      localStorage: null, sessionStorage: null,
    });
    const state = () => handle.store.getState();
    try {
      await state().connectClient();
      expect(await state().openFromBookshelf('book')).toBe(true);
      browser.locks.dropOwner('tab');
      await settle();
      expect((await peer.save('book', 'Newer', new Uint8Array([2]))).kind).toBe('saved');
      await state().updateTypography({ font_size_pt: 13 }, false);
      expect(await handle.flushBrowserSave()).toBe(false);
      expect(state().browserSave).toBe('failed');
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().lastToast).toBe(defaultTranslator.t('toast.browserSaveConflict'));
      expect(await state().saveToBookshelf()).toBe(false);
      expect(state().lastToast).toBe(defaultTranslator.t('toast.browserSaveConflict'));
      expect(await state().deleteFromBookshelf('book')).toBe(false);
      expect(state().lastToast).toBe(defaultTranslator.t('toast.browserSaveConflict'));

      state().requestCloseProject();
      await settle();
      expect(state().pendingReplace).toMatchObject({ browserReason: 'storage' });
      expect(await state().exportArchive()).toBe(true);
      expect(download.mock.calls[0]?.[0]).toEqual(local);
      await state().confirmPendingReplace('discard');
      expect(await peer.read('book')).toMatchObject({ title: 'Newer', bytes: new Uint8Array([2]) });
    } finally {
      handle.dispose();
    }
  });

  it('keeps a copy distinct through edits and reopens without renaming its source', async () => {
    const { browser, browserDraftStore } = browserStorage();
    const peer = peerTab(browser);
    await peer.tryLockDoc('original');
    peer.activateDoc('original');
    await peer.save('original', 'Book', new Uint8Array([1]));
    let title = 'Book';
    const client = createMockClient({
      loadProjectArchive: async () => makeEpubReport({ title }),
      inspectStructure: async () => makeEpubReport({ title }),
    });
    client.info.capabilities.draftRecovery = true;
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, localStorage: null, sessionStorage: null,
    });
    const state = () => handle.store.getState();
    try {
      await state().connectClient();
      expect(await state().openFromBookshelf('original', { asCopy: true })).toBe(true);
      const copy = state().activeShelfDocId!;
      expect(copy).not.toBe('original');
      for (const size of [13, 14]) {
        expect(state().structure?.title).toBe('Book (2)');
        await state().updateTypography({ font_size_pt: size }, false);
        expect(state().structure?.title).toBe('Book (2)');
        expect(await handle.flushBrowserSave()).toBe(true);
        expect(await browserDraftStore.read(copy)).toMatchObject({ title: 'Book (2)' });
        await state().closeProject();
        expect(await state().openFromBookshelf(copy)).toBe(true);
      }
      title = 'Replacement';
      await state().updateTypography({ font_size_pt: 15 }, false);
      expect(state().structure?.title).toBe(title);
      expect(await state().saveToBookshelf()).toBe(true);
      expect(await browserDraftStore.read(copy)).toMatchObject({ title });
      expect(await peer.read('original')).toMatchObject({ title: 'Book', bytes: new Uint8Array([1]) });
    } finally {
      handle.dispose();
    }
  });

  it('automatically retries autosave when closing Browser Storage after freeing a slot while blocked by full storage', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    seedFullShelf(browser);

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      const docId = state().activeShelfDocId!;
      expect(browser.idb.ids()).not.toContain(docId);

      // Open the shelf, delete one idle entry, and close without clicking Save: autosave retries.
      state().setBookshelfOpen(true);
      expect(await state().deleteFromBookshelf('seed-0')).toBe(true);
      state().setBookshelfOpen(false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      expect(browser.idb.ids()).toContain(docId);
      expect(browser.idb.ids()).toHaveLength(MAX_BROWSER_DRAFTS);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('warns once per dirty native book at the recovery limit and saves it to the Local Bookshelf', async () => {
    const limit = 4 * 1024 * 1024;
    let assetBytes = limit;
    const report = async () => makeEpubReport({ asset_bytes: assetBytes });
    const client = createShelfClient({
      openFromBookshelf: report, loadProjectArchive: report, inspectStructure: report,
    });
    const checkpoint = vi.spyOn(client, 'saveToBookshelf');
    client.info.capabilities.draftRecovery = true;
    const { browserDraftStore } = browserStorage();
    const handle = createStudioStore({ createClient: async () => client, browserDraftStore });
    const state = handle.store.getState;
    const warning = () => state().toasts.find((t) => t.tone === 'warn');
    try {
      await state().connectClient();
      const save = vi.spyOn(state(), 'saveToBookshelf');
      let gen = state().projectGen;
      for (const source of ['shelf', 'archive']) {
        if (source === 'shelf') expect(await state().openFromBookshelf('book')).toBe(true);
        else await state().loadArchive(makeFile('other.quire', [0x50, 0x4b, 3, 4]));
        expect(state().projectGen).toBeGreaterThan(gen);
        gen = state().projectGen;
        expect(state().hasUnsavedChanges).toBe(false);
        expect(warning()).toBeUndefined();
        await state().updateTypography({ font_size_pt: 13 }, false);
        const notice = warning()!;
        expect(notice, source).toMatchObject({
          message: defaultTranslator.t('toast.nativeLargeDraft', { limit: 4 }),
          action: { label: defaultTranslator.t('common.save') },
        });
        await state().updateTypography({ font_size_pt: 14 }, false);
        expect(warning()?.id).toBe(notice.id);
        state().dismissToast(notice.id);
        notice.action!.onClick();
        expect(await save.mock.results.at(-1)?.value).toBe(true);
        expect(state().hasUnsavedChanges).toBe(false);
        await state().updateTypography({ font_size_pt: 15 }, false);
        expect(warning()).toBeUndefined();
        await state().closeProject();
        assetBytes += 1;
      }
      expect(checkpoint).toHaveBeenCalledTimes(2);
      expect(client.exportProjectArchive).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it.each(['local_native', 'browser_wasm'])('keeps recovery without warnings for eligible %s books', async (mode) => {
    vi.useFakeTimers();
    const native = mode === 'local_native';
    const report = async () => makeEpubReport({ asset_bytes: 4 * 1024 * 1024 + (native ? -1 : 1) });
    const client = (native ? createShelfClient : createMockClient)({
      loadProjectArchive: report, inspectStructure: report,
    });
    client.info.capabilities.draftRecovery = true;
    const { browserDraftStore } = browserStorage();
    const handle = createStudioStore({ createClient: async () => client, browserDraftStore });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().loadArchive(makeFile('draft.quire', [0x50, 0x4b, 3, 4]));
      await state().updateTypography({ font_size_pt: 13 }, false);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(state().toasts.some((t) => t.tone === 'warn')).toBe(false);
      await vi.advanceTimersByTimeAsync(1400);
      expect(client.exportProjectArchive).toHaveBeenCalledOnce();
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('uses Native-specific full-storage copy without Manage action, cleans up ephemeral drafts across repeated opens/closes, and chains multi-draft discard', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.mode = 'local_native';
    mockClient.info.capabilities.bookshelf = true;
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('crash-1', 'Crash Draft One', new Uint8Array([1]), 1_700_000_002);
    browser.idb.seedEntry('crash-2', 'Crash Draft Two', new Uint8Array([2]), 1_700_000_001);

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      // Discarding one recovery draft immediately surfaces the next without reloading.
      expect(state().recoveredDraft?.id).toBe('crash-1');
      await state().discardDraft('crash-1');
      expect(state().recoveredDraft?.id).toBe('crash-2');
      await state().discardDraft('crash-2');
      expect(state().recoveredDraft).toBeNull();
      expect(browser.idb.ids()).toEqual([]);

      // Repeatedly importing, editing, replacing directly without closing, and closing leaves zero leaked drafts.
      for (let i = 0; i < MAX_BROWSER_DRAFTS + 3; i += 1) {
        await state().importManuscript(makeFile(`replace-${i}.epub`, [0x50, 0x4b, 0x03, 0x04]));
        await vi.advanceTimersByTimeAsync(1400);
        await settle();
        expect(browser.idb.ids().length).toBeLessThanOrEqual(1);
      }
      await state().closeProject();
      expect(browser.idb.ids()).toEqual([]);

      // When recovery storage is actually full, Native shows Native-specific copy with no Manage button.
      seedFullShelf(browser);
      await state().importManuscript(makeFile('native.epub', [0x50, 0x4b, 0x03, 0x04]));
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      const warn = state().toasts.find((t) => t.tone === 'warn');
      expect(warn?.message).toBe(
        defaultTranslator.t('toast.nativeDraftStorageFull', { count: MAX_BROWSER_DRAFTS }),
      );
      expect(warn?.action).toBeUndefined();
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('drops an in-flight autosave when superseded by deleting the open entry or saving explicitly', async () => {
    vi.useFakeTimers();
    let releaseFirstExport!: (bytes: Uint8Array) => void;
    let exportCalls = 0;
    const mockClient = createMockClient({
      exportProjectArchive: vi.fn(() => {
        exportCalls += 1;
        if (exportCalls === 1) {
          return new Promise<Uint8Array>((resolve) => {
            releaseFirstExport = resolve;
          });
        }
        return Promise.resolve(new Uint8Array([9, 9, 9]));
      }),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().importManuscript(makeFile('race.epub', [0x50, 0x4b, 0x03, 0x04]));
      const docId = state().activeShelfDocId!;
      await state().updateTypography({ font_size_pt: 13 }, false);

      // Fire autosave timer so its exportProjectArchive is now in flight.
      await vi.advanceTimersByTimeAsync(1400);
      expect(exportCalls).toBe(1);

      // Explicit save finishes while the earlier autosave export is still suspended.
      expect(await state().saveToBookshelf()).toBe(true);
      expect(await browserDraftStore.read(docId)).toMatchObject({ bytes: new Uint8Array([9, 9, 9]) });

      // Delete the open entry, then resolve the stale in-flight autosave: it must not resurrect the row.
      expect(await state().deleteFromBookshelf(docId)).toBe(true);
      expect(browser.idb.ids()).toEqual([]);
      releaseFirstExport(new Uint8Array([1, 1, 1]));
      await settle();
      expect(browser.idb.ids()).toEqual([]);

      // Only a new explicit save can restore the deleted working copy on exit.
      state().requestCloseProject();
      expect(state().pendingReplace?.browserReason).toBe('deleted');
      state().cancelPendingReplace();
      expect(browser.idb.ids()).toEqual([]);
      state().requestCloseProject();
      expect(await state().confirmPendingReplace('save')).toBe(true);
      expect(state().structure).toBeNull();
      expect(browser.idb.ids()).toEqual([docId]);
      expect(await browserDraftStore.read(docId)).toMatchObject({ bytes: new Uint8Array([9, 9, 9]) });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('keeps PDF edits and source metadata even after a failed initial compile', async () => {
    vi.useFakeTimers();
    const pdfReport = makeEpubReport({ title: 'Print-Ready PDF', source_kind: 'pdf' });
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => pdfReport),
      inspectStructure: vi.fn(async () => pdfReport),
      compileBook: vi.fn(async () => {
        throw new QuireError('PDF compile failed', 'compile_failed');
      }),
      exportProjectArchive: vi.fn(async () => new Uint8Array([9, 9])),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-pdf', 'Print-Ready PDF', new Uint8Array([3, 4, 5]), 1_700_000_000, 'pdf');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      // Opening returns false because compileBook threw, leaving the PDF open in compileState: 'error'.
      expect(await state().openFromBookshelf('doc-pdf')).toBe(false);
      expect(state().structure?.title).toBe('Print-Ready PDF');
      expect(state().compileState).toBe('error');

      await state().updateImposition({ sheet_margin_mm: 6 });
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      state().requestCloseProject();
      expect(state().pendingReplace).toBeNull();
      await settle();
      expect(browser.idb.ids()).toEqual(['doc-pdf']);
      expect(await browserDraftStore.read('doc-pdf')).toMatchObject({ bytes: new Uint8Array([9, 9]) });
      expect(state().bookshelf[0]).toMatchObject({ id: 'doc-pdf', sourceKind: 'pdf' });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('prevents an in-flight autosave of the previous book from writing copy bytes into the previous book during Open a copy', async () => {
    vi.useFakeTimers();
    let releaseExport!: (bytes: Uint8Array) => void;
    const mockClient = createMockClient({
      exportProjectArchive: vi.fn(
        () =>
          new Promise<Uint8Array>((resolve) => {
            releaseExport = resolve;
          }),
      ),
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Peer Book' })),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-a', 'Book A', new Uint8Array([1, 1]), 1_700_000_001);
    const peer = peerTab(browser);
    await peer.tryLockDoc('doc-peer');
    peer.activateDoc('doc-peer');
    await peer.save('doc-peer', 'Peer Book', new Uint8Array([5, 5]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().openFromBookshelf('doc-a');
      await state().updateTypography({ font_size_pt: 12 }, false);
      // Fire Book A's autosave so exportProjectArchive is suspended while we open a copy of Peer Book.
      await vi.advanceTimersByTimeAsync(1400);
      expect(mockClient.exportProjectArchive).toHaveBeenCalledTimes(1);

      const opening = state().openFromBookshelf('doc-peer', { asCopy: true });
      await settle();
      expect(state().activeShelfDocId).toBe('doc-a');
      expect(mockClient.loadProjectArchive).toHaveBeenCalledTimes(1);
      releaseExport(new Uint8Array([7, 7]));
      expect(await opening).toBe(true);
      expect(state().structure?.title).toBe('Peer Book (2)');
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: new Uint8Array([7, 7]) });
      expect(await peer.read('doc-peer')).toMatchObject({ bytes: new Uint8Array([5, 5]) });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('reports storage and server failures on explicit refreshBookshelf in both runtimes', async () => {
    // Browser Mode: IndexedDB failure surfaces draftStorageUnavailable warning toast.
    const browserClient = createMockClient();
    const { browser, browserDraftStore } = browserStorage();
    const h1 = createStudioStore({
      createClient: async () => browserClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await h1.store.getState().connectClient();
    browser.idb.outage = 'throw';
    await h1.store.getState().refreshBookshelf();
    expect(h1.store.getState().lastToast).toBe(defaultTranslator.t('toast.draftStorageUnavailable'));
    h1.dispose();

    // Local Native: listBookshelf error surfaces through reportProblem.
    const nativeClient = createMockClient({
      listBookshelf: vi.fn(async () => {
        throw new Error('Native bookshelf unreadable');
      }),
    });
    nativeClient.info.mode = 'local_native';
    nativeClient.info.capabilities.bookshelf = true;
    const h2 = createStudioStore({
      createClient: async () => nativeClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await h2.store.getState().connectClient();
    await h2.store.getState().refreshBookshelf();
    expect(h2.store.getState().lastError).toContain('Native bookshelf unreadable');
    h2.dispose();
  });

  it('marks the open book unsaved and saves to a new docId when bfcache thaw rotates the active document', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Frozen Book' })),
      exportProjectArchive: vi.fn(async () => new Uint8Array([6, 6])),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const browser = createVirtualBrowser();
    const ids = ['doc-rotated'];
    const tabEnv = browser.tabEnv('tab', { ids: () => ids.shift() ?? 'doc-extra' });
    const browserDraftStore = createBrowserDraftStore(tabEnv);
    browser.idb.seedEntry('doc-frozen', 'Frozen Book', new Uint8Array([1, 2]));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().openFromBookshelf('doc-frozen');
      expect(state().hasUnsavedChanges).toBe(false);

      // Browser drops this tab's lock during freeze and a peer takes doc-frozen.
      browser.locks.dropOwner('tab');
      await settle();
      const peer = peerTab(browser);
      await peer.tryLockDoc('doc-frozen');
      peer.activateDoc('doc-frozen');

      // Persisted pageshow triggers rotation onto doc-rotated and schedules a snapshot.
      tabEnv.window.dispatch('pageshow', { persisted: true });
      await settle();
      expect(state().activeShelfDocId).toBe('doc-rotated');
      expect(state().hasUnsavedChanges).toBe(true);

      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-rotated')).toMatchObject({ bytes: new Uint8Array([6, 6]) });
      expect(await peer.read('doc-frozen')).toMatchObject({ bytes: new Uint8Array([1, 2]) });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('preserves browser edits when opening a broken book or launching the tutorial', async () => {
    vi.useFakeTimers();
    let exportedBytes = new Uint8Array([7, 7, 7]);
    let failNextSettings = false;
    const pdfFailReport = makeEpubReport({ title: 'Broken PDF', source_kind: 'pdf' });
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async (_name: string, bytes: Uint8Array) =>
        bytes[0] === 9 ? pdfFailReport : makeEpubReport({ title: bytes[0] === 2 ? 'Book B' : 'Book A' }),
      ),
      compileBook: vi.fn(async () => {
        throw new QuireError('PDF compile failed', 'compile_failed');
      }),
      getVolumeSettings: vi.fn(async (volId: number) => {
        if (failNextSettings) {
          failNextSettings = false;
          throw new Error('Volume settings failed');
        }
        return createMockClient().getVolumeSettings(volId);
      }),
      exportProjectArchive: vi.fn(async () => exportedBytes),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-a', 'Book A', new Uint8Array([1, 1]), 1_700_000_003);
    browser.idb.seedEntry('doc-b', 'Book B', new Uint8Array([2, 2]), 1_700_000_002);
    browser.idb.seedEntry('doc-pdf-bad', 'Broken PDF', new Uint8Array([9, 9]), 1_700_000_001, 'pdf');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: async () => makeFile('tutorial.epub', [0x50, 0x4b, 0x03, 0x04]),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      // 1. Replacement fails PDF compileBook after engine swap.
      await state().openFromBookshelf('doc-a');
      exportedBytes = new Uint8Array([7, 7, 7]);
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: new Uint8Array([7, 7, 7]) });

      expect(await state().openFromBookshelf('doc-pdf-bad')).toBe(false);
      expect(state().pendingReplace).toBeNull();
      expect(state().compileState).toBe('error');
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: exportedBytes });

      // 2. Replacement fails EPUB getVolumeSettings after engine swap.
      await state().closeProject();
      await state().openFromBookshelf('doc-a');
      exportedBytes = new Uint8Array([8, 8, 8]);
      await state().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: new Uint8Array([8, 8, 8]) });

      failNextSettings = true;
      expect(await state().openFromBookshelf('doc-b')).toBe(false);
      expect(state().pendingReplace).toBeNull();
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: exportedBytes });

      // Switching to the tutorial takes the same path.
      await state().closeProject();
      await state().openFromBookshelf('doc-a');
      exportedBytes = new Uint8Array([6, 6, 6]);
      await state().updateTypography({ font_size_pt: 15 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: new Uint8Array([6, 6, 6]) });

      await state().startTutorial();
      expect(await browserDraftStore.read('doc-a')).toMatchObject({ bytes: exportedBytes });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('never deletes a book reopened from Browser Storage in the same session after clean close or in-tab OOM crash', async () => {
    vi.useFakeTimers();
    let fireFatal: ((rawError: string, code?: string) => void) | null = null;
    let exportedBytes = new Uint8Array([1, 2, 3]);
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Same-Tab Book' })),
      exportProjectArchive: vi.fn(async () => exportedBytes),
      onFatalReset: vi.fn((cb) => {
        fireFatal = cb;
        return () => {
          fireFatal = null;
        };
      }),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      // 1. Fresh import -> initial autosave -> clean close -> reopen in same tab -> edit -> Home.
      await state().importManuscript(makeFile('same-tab.epub', [0x50, 0x4b, 0x03, 0x04]));
      const docId = state().activeShelfDocId!;
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      await state().closeProject();

      expect(await state().openFromBookshelf(docId)).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
      exportedBytes = new Uint8Array([9, 9, 9]);
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      state().requestCloseProject();
      expect(state().pendingReplace).toBeNull();
      await settle();
      expect(browser.idb.ids()).toEqual([docId]);
      expect(await browserDraftStore.read(docId)).toMatchObject({ bytes: new Uint8Array([9, 9, 9]) });

      // 2. Fresh import -> initial autosave -> in-tab wasm_oom -> Restore -> edit -> Home.
      exportedBytes = new Uint8Array([4, 5, 6]);
      await state().importManuscript(makeFile('oom-book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const oomDocId = state().activeShelfDocId!;
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      fireFatal!('wasm memory exhausted', 'wasm_oom');
      await settle();
      expect(state().recoveredDraft?.id).toBe(oomDocId);

      await state().restoreDraft(oomDocId);
      exportedBytes = new Uint8Array([8, 8, 8]);
      await state().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      state().requestCloseProject();
      expect(state().pendingReplace).toBeNull();
      await settle();
      expect(browser.idb.ids()).toContain(oomDocId);
      expect(await browserDraftStore.read(oomDocId)).toMatchObject({ bytes: new Uint8Array([8, 8, 8]) });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('reopens the latest autosave as clean and keeps the book open if a later save fails', async () => {
    vi.useFakeTimers();
    let exportedBytes = new Uint8Array([1, 2, 3]);
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Committed Book' })),
      exportProjectArchive: vi.fn(async () => exportedBytes),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const browser = createVirtualBrowser();

    const tab1Store = createBrowserDraftStore(browser.tabEnv('tab-1'));
    const h1 = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore: tab1Store,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    let docId: string;
    try {
      const s1 = () => h1.store.getState();
      await s1().connectClient();
      await s1().importManuscript(makeFile('first.epub', [0x50, 0x4b, 0x03, 0x04]));
      docId = s1().activeShelfDocId!;
      expect(await s1().saveToBookshelf()).toBe(true);
      expect(browser.idb.ids('draft_snapshots')).toEqual([]);

      exportedBytes = new Uint8Array([5, 5, 5]);
      await s1().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(browser.idb.ids('draft_snapshots')).toEqual([]);
      expect(await tab1Store.read(docId)).toMatchObject({
        bytes: new Uint8Array([5, 5, 5]),
      });
    } finally {
      h1.dispose();
    }

    const tab2Store = createBrowserDraftStore(browser.tabEnv('tab-2'));
    const h2 = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore: tab2Store,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const s2 = () => h2.store.getState();
      await s2().connectClient();
      expect(await s2().openFromBookshelf(docId)).toBe(true);
      expect(s2().hasUnsavedChanges).toBe(false);
      expect(s2().browserSave).toBe('saved');
      exportedBytes = new Uint8Array([9, 9, 9]);
      await s2().updateTypography({ font_size_pt: 15 }, false);
      await closeBrowserDraftDb(browser.idb.asFactory);
      browser.idb.outage = 'throw';
      s2().requestCloseProject();
      await settle();
      expect(s2().lastToast).toBe(defaultTranslator.t('toast.browserSaveFailed'));
      expect(s2().pendingReplace).toMatchObject({ kind: 'close', browserReason: 'storage' });
      s2().cancelPendingReplace();
      expect(s2().structure).not.toBeNull();
      expect(s2().hasUnsavedChanges).toBe(true);
      browser.idb.outage = null;
      expect(await tab2Store.read(docId)).toMatchObject({ bytes: new Uint8Array([5, 5, 5]) });
      s2().requestCloseProject();
      await settle();
      expect(s2().structure).toBeNull();
      expect(browser.idb.ids()).toEqual([docId]);
      expect(await tab2Store.read(docId)).toMatchObject({ bytes: exportedBytes });
    } finally {
      h2.dispose();
      vi.useRealTimers();
    }
  });

  it('preserves Local Native clean state on bfcache rotation and restores listeners and reset lock registration across StrictMode dispose/activate', async () => {
    vi.useFakeTimers();
    const nativeClient = createMockClient({
      openFromBookshelf: vi.fn(async () => makeEpubReport({ title: 'Local Disk Book' })),
    });
    nativeClient.info.mode = 'local_native';
    nativeClient.info.capabilities.bookshelf = true;
    nativeClient.info.capabilities.draftRecovery = true;
    const browser = createVirtualBrowser();
    const ids = ['doc-native-1', 'doc-native-rotated'];
    const tabEnv = browser.tabEnv('tab', { ids: () => ids.shift() ?? 'doc-extra' });
    const browserDraftStore = createBrowserDraftStore(tabEnv);

    const handle = createStudioStore({
      createClient: async () => nativeClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      // Simulate React StrictMode unmount/remount cycle before connecting (including browserDraftStore disposal).
      handle.dispose();
      browserDraftStore.dispose();
      handle.activate();

      const state = () => handle.store.getState();
      await state().connectClient();
      await state().openFromBookshelf('disk-book-1');
      expect(state().hasUnsavedChanges).toBe(false);
      expect(state().activeShelfDocId).toBe('doc-native-1');

      // Peer takes the browser draft lock while frozen; Native rotation updates activeShelfDocId
      // WITHOUT marking the clean Local Bookshelf book unsaved.
      browser.locks.dropOwner('tab');
      await settle();
      const peer = peerTab(browser);
      await peer.tryLockDoc('doc-native-1');
      peer.activateDoc('doc-native-1');

      tabEnv.window.dispatch('pageshow', { persisted: true });
      await settle();
      expect(state().activeShelfDocId).toBe('doc-native-rotated');
      expect(state().hasUnsavedChanges).toBe(false);

      // Re-registered in activeStores so browser storage reset releases its held lock cleanly.
      expect(browser.locks.holder(docLockName('doc-native-rotated'))).toBe('tab');
      releaseAllBrowserDocLocks();
      await settle();
      expect(browser.locks.holder(docLockName('doc-native-rotated'))).toBeUndefined();
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });
});

describe('createStudioStore (guided tutorial progress)', () => {
  afterEach(() => {
    for (const store of draftStores.splice(0)) store.dispose();
  });

  function tutorialStore(storage: StorageLike, browserDraftStore: BrowserDraftStore, overrides: Partial<QuireClient> = {}) {
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Tutorial Book' })),
      ...overrides,
    });
    mockClient.info.capabilities.draftRecovery = true;
    return createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: storage,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: async () => makeFile('tutorial.epub', [0x50, 0x4b, 0x03, 0x04]),
    });
  }

  it('a tutorial step change leaves every notice its full reading time', () => {
    vi.useFakeTimers();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(memoryStorage(), browserDraftStore);
    try {
      const state = () => handle.store.getState();
      const notices = [['ok', 'Done'], ['neutral', 'Tightened spacing in chapter three to fix two short pages'], ['warn', 'Check settings']] as const;
      const shown = () => state().toasts.map((t) => t.message);
      state().setTutorialStep(0);
      for (const [tone, message] of notices) state().pushToast(tone, message);
      for (const step of [1, 2, 3]) state().setTutorialStep(step);
      expect(shown()).toEqual(notices.map(([, message]) => message));
      let elapsed = 0;
      for (const [tone, message] of notices) {
        const readMs = noticeReadMs(tone, readingLetters(message));
        vi.advanceTimersByTime(readMs - 1 - elapsed);
        expect(shown()).toContain(message);
        vi.advanceTimersByTime(1);
        expect(shown()).not.toContain(message);
        elapsed = readMs;
      }
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('persists an active record on start, follows the step, and marks it done on finish', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      expect(state().tutorialProgress).toBeNull();

      await state().startTutorial();
      // The guide itself confirms the sample opened. An import notice hides the first page.
      expect(state().toasts.filter((toast) => toast.tone === 'ok')).toEqual([]);
      expect(state().tutorialStep).toBe(0);
      expect(state().tutorialProgress).toMatchObject({
        status: 'active',
        step: 1,
        total: TUTORIAL_STEP_COUNT,
      });
      expect(readTutorialProgress(storage)).toEqual(state().tutorialProgress);

      state().setTutorialStep(3);
      expect(state().tutorialProgress?.step).toBe(4);
      expect(readTutorialProgress(storage)?.step).toBe(4);

      state().setTutorialStep(TUTORIAL_STEP_COUNT - 1);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', step: TUTORIAL_STEP_COUNT });

      state().setTutorialStep(null);
      expect(state().tutorialProgress?.status).toBe('active');

      state().finishTutorial();
      expect(state().tutorialStep).toBeNull();
      expect(state().tutorialProgress).toMatchObject({
        status: 'done',
        step: TUTORIAL_STEP_COUNT,
      });
      expect(readTutorialProgress(storage)?.status).toBe('done');
    } finally {
      handle.dispose();
    }
  });

  it('keeps the stored record untouched when the tutorial download fails', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: storage,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: async () => {
        throw new Error('offline');
      },
    });
    try {
      await handle.store.getState().connectClient();
      await handle.store.getState().startTutorial();
      expect(handle.store.getState().tutorialProgress).toBeNull();
      expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it('resumes an active record by reopening its shelf book at the saved step', async () => {
    const storage = memoryStorage();
    storage.setItem(
      TUTORIAL_PROGRESS_KEY,
      JSON.stringify({
        v: 3,
        bookId: 'tutorial-doc',
        step: 4,
        total: TUTORIAL_STEP_COUNT,
        status: 'active',
        updatedAt: 1,
      }),
    );
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('tutorial-doc', 'Tutorial Book', new Uint8Array([1, 1]), 1_700_000_000);
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      expect(state().tutorialProgress?.step).toBe(4);
      const runBefore = state().tutorialRunId;

      expect(await state().resumeTutorial()).toBe(true);
      expect(state().activeShelfDocId).toBe('tutorial-doc');
      expect(state().tutorialStep).toBe(3);
      expect(state().tutorialRunId).toBe(runBefore + 1);
      expect(state().tutorialProgress).toMatchObject({ bookId: 'tutorial-doc', step: 4 });
    } finally {
      handle.dispose();
    }
  });

  it('restarts from step 1 when the recorded book is no longer on the shelf', async () => {
    const storage = memoryStorage();
    storage.setItem(
      TUTORIAL_PROGRESS_KEY,
      JSON.stringify({
        v: 1,
        bookId: 'gone',
        step: 6,
        total: 7,
        status: 'active',
        updatedAt: 1,
      }),
    );
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      expect(await state().resumeTutorial()).toBe(true);
      expect(state().tutorialStep).toBe(0);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', step: 1 });
    } finally {
      handle.dispose();
    }
  });

  it('keeps one tutorial book on the browser shelf when the tutorial starts again', async () => {
    vi.useFakeTimers();
    const storage = memoryStorage();
    const { browser, browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    const startAndAutosave = async () => {
      await handle.store.getState().startTutorial();
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      return handle.store.getState().tutorialProgress?.bookId;
    };
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      const first = await startAndAutosave();
      expect(first).toBeTruthy();
      await state().closeProject();
      expect(browser.idb.ids()).toEqual([first]);

      // The fresh tutorial replaces the earlier tutorial book, so the empty shell asks first.
      state().requestTutorial();
      expect(state().activeModal).toEqual({ kind: 'tutorialConfirm' });
      state().setTutorialConfirmOpen(false);

      const second = await startAndAutosave();
      expect(second).toBeTruthy();
      expect(second).not.toBe(first);
      await state().closeProject();
      expect(browser.idb.ids()).toEqual([second]);
      expect(state().bookshelf.map((b) => b.id)).toEqual([second]);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('resumes a Local Native tutorial draft at its step and preserves its library checkpoint on restart', async () => {
    const storage = memoryStorage();
    storage.setItem(
      TUTORIAL_PROGRESS_KEY,
      JSON.stringify({
        v: 3,
        bookId: 'tutorial-draft',
        step: 3,
        total: TUTORIAL_STEP_COUNT,
        status: 'active',
        updatedAt: 1,
      }),
    );
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('tutorial-draft', 'Tutorial Book', new Uint8Array([1, 1]), 1_700_000_000);
    const libraryEntry = (project_id: string) => ({
      project_id,
      title: 'Tutorial Book',
      authors: [],
      volume_count: 1,
      total_words: 10,
      archive_bytes: 2048,
      saved_at_unix: 1_700_000_000,
      checkpoints: [],
    });
    let library: ReturnType<typeof libraryEntry>[] = [];
    const deleteFromBookshelf = vi.fn(async (id: string) => {
      library = library.filter((e) => e.project_id !== id);
      return true;
    });
    const nativeClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Tutorial Book' })),
      listBookshelf: vi.fn(async () => library),
      saveToBookshelf: vi.fn(async () => {
        const saved = libraryEntry('lib-tutorial');
        library = [saved];
        return saved;
      }),
      deleteFromBookshelf,
    });
    nativeClient.info.mode = 'local_native';
    nativeClient.info.capabilities.bookshelf = true;
    nativeClient.info.capabilities.draftRecovery = true;
    const handle = createStudioStore({
      createClient: async () => nativeClient,
      browserDraftStore,
      localStorage: storage,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: async () => makeFile('tutorial.epub', [0x50, 0x4b, 0x03, 0x04]),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      // The unsaved tutorial book comes back as the recovered draft, not as a library entry.
      expect(state().recoveredDraft?.id).toBe('tutorial-draft');
      expect(state().bookshelf).toEqual([]);

      expect(await state().resumeTutorial()).toBe(true);
      expect(state().tutorialStep).toBe(2);
      expect(state().activeShelfDocId).toBe('tutorial-draft');
      expect(state().tutorialProgress).toMatchObject({ bookId: 'tutorial-draft', step: 3 });

      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().tutorialProgress?.bookId).toBe('lib-tutorial');
      expect(readTutorialProgress(storage)?.bookId).toBe('lib-tutorial');

      await state().startTutorial();
      expect(deleteFromBookshelf).not.toHaveBeenCalled();
      expect(state().bookshelf.map((b) => b.id)).toEqual(['lib-tutorial']);
      expect(state().tutorialProgress?.bookId).not.toBe('lib-tutorial');
      expect(state().tutorialProgress).toMatchObject({ status: 'active', step: 1 });
    } finally {
      handle.dispose();
    }
  });

  /** Local Native with a library whose ids are title slugs, as `quire serve` names them. */
  function nativeTutorialStore(storage: StorageLike, browserDraftStore: BrowserDraftStore) {
    const entry = (project_id: string, book_key: string) => ({
      project_id,
      book_key,
      title: 'Tutorial Book',
      authors: [],
      volume_count: 1,
      total_words: 10,
      archive_bytes: 2048,
      saved_at_unix: 1_700_000_000,
      checkpoints: [],
    });
    let library: ReturnType<typeof entry>[] = [];
    const client = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Tutorial Book' })),
      openFromBookshelf: vi.fn(async () => makeEpubReport({ title: 'Tutorial Book' })),
      listBookshelf: vi.fn(async () => library),
      saveToBookshelf: vi.fn(async () => {
        const saved = entry(SLUG, 'tutorial');
        library = [...library.filter((e) => e.project_id !== SLUG), saved];
        return saved;
      }),
      deleteFromBookshelf: vi.fn(async (id: string) => {
        library = library.filter((e) => e.project_id !== id);
        return true;
      }),
    });
    client.info.mode = 'local_native';
    client.info.capabilities.bookshelf = true;
    client.info.capabilities.draftRecovery = true;
    const handle = createStudioStore({
      createClient: async () => client,
      browserDraftStore,
      localStorage: storage,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      fetchTutorialFile: async () => makeFile('tutorial.epub', [0x50, 0x4b, 0x03, 0x04]),
    });
    return {
      handle,
      client,
      /** Another book saved under the same slug, e.g. the learner's own copy of the title. */
      saveOtherBook: () => {
        library = [entry(SLUG, 'replacement')];
      },
    };
  }
  const SLUG = 'the-canterville-ghost';

  it.each(['browser', 'native'])('resumes the old Sheets lesson and saves the new Endings step in %s', async (runtime) => {
    const storage = memoryStorage();
    const { browser, browserDraftStore } = browserStorage();
    const bookKey = runtime === 'native' ? 'tutorial' : undefined;
    const legacy = JSON.stringify({
      v: 1, bookId: SLUG, bookKey, step: 5, total: 7, status: 'active', updatedAt: 1,
    });
    storage.setItem(TUTORIAL_PROGRESS_KEY, legacy);
    const library = runtime === 'native' ? nativeTutorialStore(storage, browserDraftStore) : null;
    const handle = library?.handle ?? tutorialStore(storage, browserDraftStore);
    const state = handle.store.getState;
    try {
      if (library) await library.client.saveToBookshelf!();
      else browser.idb.seedEntry(SLUG, 'Tutorial Book', new Uint8Array([1]), 1_700_000_000);
      await state().connectClient();
      expect(state().tutorialProgress).toMatchObject({ v: 3, step: 7, updatedAt: 1 });
      expect(await state().resumeTutorial()).toBe(true);
      expect(state().tutorialStep).toBe(6);
      expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(legacy);

      state().setTutorialStep(4);
      expect(readTutorialProgress(storage)).toMatchObject({ v: 3, bookId: SLUG, bookKey, step: 5 });
      await state().closeProject();
      expect(await state().resumeTutorial()).toBe(true);
      expect(state().tutorialStep).toBe(4);
    } finally {
      handle.dispose();
    }
  });

  it.each(['save', 'reopen'])('a reused library slug cannot detach the open tutorial after %s', async (action) => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle, client, saveOtherBook } = nativeTutorialStore(storage, browserDraftStore);
    const state = handle.store.getState;
    try {
      await state().connectClient();
      // Save as soon as the sample is published, before its first preview arrives.
      let saving: Promise<boolean> | undefined;
      const stop = handle.store.subscribe((s, prev) => {
        if (s.structure && !prev.structure) saving = s.saveToBookshelf();
      });
      await state().startTutorial();
      stop();
      expect(await saving).toBe(true);
      if (action === 'reopen') {
        await state().closeProject();
        expect(await state().openFromBookshelf(SLUG)).toBe(true);
      }
      saveOtherBook();
      await state().refreshBookshelf();
      expect(await state().deleteFromBookshelf(SLUG)).toBe(true);
      expect(client.deleteFromBookshelf).toHaveBeenCalledWith(SLUG, 'replacement');
      expect(state().hasUnsavedChanges).toBe(false);
      expect(readTutorialProgress(storage)).toMatchObject({ bookId: SLUG, bookKey: 'tutorial' });
    } finally {
      handle.dispose();
    }
  });

  it('keeps another book at a reused slug out of the guide on direct open and Continue', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle, client, saveOtherBook } = nativeTutorialStore(storage, browserDraftStore);
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().startTutorial();
      state().setTutorialStep(3);
      expect(await state().saveToBookshelf()).toBe(true);
      await state().closeProject();
      expect(readTutorialProgress(storage)).toMatchObject({ bookId: SLUG, bookKey: 'tutorial', step: 4 });
      saveOtherBook();
      await state().refreshBookshelf();
      expect(await state().openFromBookshelf(SLUG)).toBe(true);
      expect(onTutorialBook(state())).toBe(false);
      await state().closeProject();

      // As for any missing tutorial, Continue starts a fresh sample.
      expect(await state().resumeTutorial()).toBe(true);
      expect(client.openFromBookshelf).toHaveBeenCalledTimes(1);
      expect(state().tutorialStep).toBe(0);
      expect(state().tutorialProgress?.bookKey).toBeUndefined();
      expect(state().tutorialProgress?.bookId).not.toBe(SLUG);
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['open sample', 'applied'],
    ['open sample', 'draft'],
    ['ordinary book', 'applied'],
    ['ordinary book', 'draft'],
    ['ordinary book with a library sample', 'draft'],
  ])('uses one prompt to replace a native %s with %s edits', async (book, change) => {
    const { browserDraftStore } = browserStorage();
    const { handle, client } = nativeTutorialStore(memoryStorage(), browserDraftStore);
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const librarySample = book === 'ordinary book with a library sample';
      if (book === 'open sample' || librarySample) await state().startTutorial();
      if (librarySample) expect(await state().saveToBookshelf()).toBe(true);
      if (book !== 'open sample') {
        await state().importManuscript(makeFile('proof.md', [65]));
        expect(onTutorialBook(state())).toBe(false);
      }
      const before = state().tutorialRunId;
      if (change === 'draft') state().setTextDraft('1:0', 'In progress');
      else await state().updateTypography({ font_size_pt: 15 }, false);
      state().requestTutorial();
      await settle();
      expect(state().activeModal).toBeNull();
      expect(state().pendingReplace?.kind).toBe('replace');
      expect(await state().confirmPendingReplace('save')).toBe(change === 'applied');
      if (change === 'draft') {
        expect(state().tutorialRunId).toBe(before);
        expect(state().textDrafts['1:0'].value).toBe('In progress');
        expect(await state().confirmPendingReplace('discard')).toBe(true);
      }
      expect(state().tutorialRunId).toBe(before + 1);
      expect(client.saveToBookshelf).toHaveBeenCalledTimes(Number(librarySample) + Number(change === 'applied'));
      if (librarySample) expect(state().bookshelf.map((b) => b.id)).toContain(SLUG);
      expect(client.deleteFromBookshelf).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it.each(['before the request', 'during Save & Open'])(
    'only replaces a separate native recovery draft with consent when it appears %s',
    async (when) => {
      const storage = memoryStorage();
      const draft = 'earlier-sample';
      storage.setItem(TUTORIAL_PROGRESS_KEY, JSON.stringify({
        v: 1, bookId: draft, step: 3, total: 7, status: 'active', updatedAt: 1,
      }));
      const { browser, browserDraftStore } = browserStorage();
      browser.idb.seedEntry(draft, 'Tutorial Book', new Uint8Array([1]), 1_700_000_000);
      const { handle } = nativeTutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('proof.md', [65]));
        // A library save refreshes the list of other recovery drafts.
        const warned = when === 'before the request';
        if (warned) expect(await state().saveToBookshelf()).toBe(true);
        expect(state().recoveredDraft?.id).toBe(warned ? draft : undefined);
        await state().updateTypography({ font_size_pt: 15 }, false);
        state().requestTutorial();
        if (warned) {
          expect(state().activeModal?.kind).toBe('tutorialConfirm');
          expect(state().pendingReplace).toBeNull();
          await state().startTutorial();
        }
        await settle();
        expect(state().activeModal).toBeNull();
        expect(state().pendingReplace?.kind).toBe('replace');
        expect(browser.idb.ids()).toContain(draft);
        expect(await state().confirmPendingReplace('save')).toBe(true);
        expect(state().tutorialRunId).toBe(1);
        expect(browser.idb.ids().includes(draft)).toBe(!warned);
      } finally {
        handle.dispose();
      }
    },
  );

  it.each(['active', 'done'])('preserves reused native slugs when the tutorial is %s', async (status) => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle, client, saveOtherBook } = nativeTutorialStore(storage, browserDraftStore);
    const state = handle.store.getState;
    try {
      await state().connectClient();
      await state().startTutorial();
      expect(await state().saveToBookshelf()).toBe(true);
      if (status === 'done') state().finishTutorial();
      await state().closeProject();

      // Another native session deleted the tutorial and saved a different book with the same title.
      await client.deleteFromBookshelf!(SLUG);
      saveOtherBook();
      await state().refreshBookshelf();
      expect(state().tutorialProgress).toMatchObject({ status, bookId: SLUG });
      state().requestTutorial();
      expect(state().activeModal?.kind).toBe('tutorialConfirm');
      await state().startTutorial();
      expect(state().tutorialProgress?.bookId).not.toBe(SLUG);
      expect(client.deleteFromBookshelf).toHaveBeenCalledTimes(1);
      expect((await client.listBookshelf!()).map((entry) => entry.project_id)).toEqual([SLUG]);
    } finally {
      handle.dispose();
    }
  });

  it('marks the record done on reaching the finish card, which stays open until closed', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();

      state().setTutorialStep(TUTORIAL_STEP_COUNT);
      expect(state().tutorialStep).toBe(TUTORIAL_STEP_COUNT);
      expect(state().tutorialProgress).toMatchObject({ status: 'done', step: TUTORIAL_STEP_COUNT });
      expect(readTutorialProgress(storage)?.status).toBe('done');

      // Back from the finish card, then closing it, never makes the record active again.
      state().setTutorialStep(TUTORIAL_STEP_COUNT - 1);
      state().setTutorialStep(null);
      expect(readTutorialProgress(storage)).toMatchObject({ status: 'done', step: TUTORIAL_STEP_COUNT });
    } finally {
      handle.dispose();
    }
  });

  it('lets go of a deleted done tutorial book, so a fresh tutorial never deletes a later book under the same id', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle, client, saveOtherBook } = nativeTutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().tutorialProgress?.bookId).toBe(SLUG);
      state().finishTutorial();
      await state().closeProject();

      expect(await state().deleteFromBookshelf(SLUG)).toBe(true);
      expect(state().tutorialProgress).toMatchObject({ status: 'done', bookId: '' });
      expect(state().tutorialProgress?.bookKey).toBeUndefined();
      expect(readTutorialProgress(storage)).toMatchObject({ status: 'done', bookId: '' });

      saveOtherBook();
      await state().refreshBookshelf();
      expect(state().bookshelf.map((b) => b.id)).toEqual([SLUG]);
      // Nothing left to replace, so the empty shell starts the tutorial without asking.
      state().requestTutorial();
      expect(state().activeModal).toBeNull();
      await vi.waitFor(() => expect(state().tutorialStep).toBe(0));
      expect(client.deleteFromBookshelf).toHaveBeenCalledTimes(1);
      expect(state().bookshelf.map((b) => b.id)).toEqual([SLUG]);
    } finally {
      handle.dispose();
    }
  });

  it('clears an active record whose book is deleted from the shelf', async () => {
    vi.useFakeTimers();
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      const bookId = state().tutorialProgress?.bookId ?? '';
      expect(bookId).not.toBe('');
      await state().closeProject();
      expect(state().tutorialProgress?.status).toBe('active');

      expect(await state().deleteFromBookshelf(bookId)).toBe(true);
      expect(state().tutorialProgress).toBeNull();
      expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('keeps the tutorial record coherent when deleting the open tutorial book from the shelf mid-tutorial', async () => {
    vi.useFakeTimers();
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      const bookId = state().tutorialProgress?.bookId ?? '';
      expect(bookId).not.toBe('');
      expect(state().tutorialBookOpen).toBe(true);

      // Deleting the open tutorial entry detaches the shelf id without wiping progress.
      expect(await state().deleteFromBookshelf(bookId)).toBe(true);
      expect(state().tutorialBookOpen).toBe(true);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: '', step: 1 });
      expect(onTutorialBook(state())).toBe(true);

      // Stepping forward and finishing continue to persist cleanly while the book stays open.
      state().setTutorialStep(2);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: '', step: 3 });
      expect(readTutorialProgress(storage)).toMatchObject({ status: 'active', bookId: '', step: 3 });

      // Closing the detached open tutorial book without saving clears the unresumable active record.
      await state().closeProject();
      expect(state().tutorialBookOpen).toBe(false);
      expect(state().tutorialProgress).toBeNull();
      expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('re-attaches a detached open tutorial record when saved back to the shelf', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle } = nativeTutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().tutorialProgress?.bookId).toBe(SLUG);

      // Delete the saved library copy while the tutorial book stays open.
      expect(await state().deleteFromBookshelf(SLUG)).toBe(true);
      expect(state().tutorialBookOpen).toBe(true);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: '' });

      // Stepping still works, and saving back to the library re-attaches the record.
      state().setTutorialStep(3);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: '', step: 4 });
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: SLUG, step: 4 });
    } finally {
      handle.dispose();
    }
  });

  it('keeps the open Local Native tutorial book known as such after Save to Library moves the record', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle, client } = nativeTutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      expect(state().tutorialBookOpen).toBe(true);
      state().setTutorialStep(2);

      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().tutorialProgress?.bookId).toBe(SLUG);
      expect(state().activeShelfDocId).not.toBe(SLUG);
      // Closing the guide leaves the top-bar toggle a book to reopen it on, at the same step.
      state().setTutorialStep(null);
      expect(onTutorialBook(state())).toBe(true);
      expect(state().tutorialProgress).toMatchObject({ status: 'active', step: 3 });

      await state().closeProject();
      expect(state().tutorialBookOpen).toBe(false);
      expect(state().tutorialProgress?.bookId).toBe(SLUG);

      // Opening the library copy any way other than Continue still knows it.
      expect(await state().openFromBookshelf(SLUG)).toBe(true);
      expect(onTutorialBook(state())).toBe(true);
      expect(await state().resumeTutorial()).toBe(true);
      expect(client.openFromBookshelf).toHaveBeenLastCalledWith(SLUG, undefined, 'tutorial');
      expect(readTutorialProgress(storage)?.bookKey).toBe('tutorial');
      expect(state().tutorialStep).toBe(2);
      expect(onTutorialBook(state())).toBe(true);
    } finally {
      handle.dispose();
    }
  });

  it('clears the active record when Close Book deletes the unsaved Local Native tutorial draft', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle } = nativeTutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      expect(state().tutorialProgress?.status).toBe('active');

      await state().closeProject();
      expect(state().recoveredDraft).toBeNull();
      expect(state().tutorialProgress).toBeNull();
      expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
    } finally {
      handle.dispose();
    }
  });

  it('keeps the active record when Close Book leaves a saved Local Native copy', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const { handle } = nativeTutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      expect(await state().saveToBookshelf()).toBe(true);

      await state().closeProject();
      expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: SLUG });
    } finally {
      handle.dispose();
    }
  });

  it('keeps a browser tutorial resumable when Home saves its last edit', async () => {
    vi.useFakeTimers();
    const storage = memoryStorage();
    const { browser, browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().startTutorial();
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      const bookId = state().tutorialProgress?.bookId ?? '';
      expect(browser.idb.ids()).toEqual([bookId]);

      await state().updateTypography({ font_size_pt: 13 }, false);
      state().requestCloseProject();
      await settle();
      expect(state().pendingReplace).toBeNull();
      expect(state().structure).toBeNull();
      expect(state().bookshelf.some((b) => b.id === bookId)).toBe(true);
      expect(readTutorialProgress(storage)).toMatchObject({ bookId, status: 'active' });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  describe('removeTutorial', () => {
    const record = (bookId: string, over: Record<string, unknown> = {}) => JSON.stringify({
      v: 3, bookId, step: 1, total: TUTORIAL_STEP_COUNT, status: 'active', updatedAt: 1, ...over,
    });
    const seeded = (over?: Record<string, unknown>) => {
      const storage = memoryStorage();
      storage.setItem(TUTORIAL_PROGRESS_KEY, record('sample', over));
      const { browser, browserDraftStore } = browserStorage();
      browser.idb.seedEntry('sample', 'Tutorial Book', new Uint8Array([1]), 1_700_000_000);
      browser.idb.seedEntry('mine', 'My Book', new Uint8Array([2]), 1_700_000_001);
      return { storage, browser, browserDraftStore };
    };

    it('deletes the sample and its progress from the browser shelf, and nothing else', async () => {
      const { storage, browser, browserDraftStore } = seeded();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        expect(await state().removeTutorial()).toBe(true);
        expect(browser.idb.ids()).toEqual(['mine']);
        expect(state().bookshelf.map((b) => b.id)).toEqual(['mine']);
        expect(state().tutorialProgress).toBeNull();
        expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
      } finally {
        handle.dispose();
      }
    });

    it('never touches a finished tutorial, or an active one behind another open book', async () => {
      for (const over of [{ status: 'done' }, {}]) {
        const { storage, browser, browserDraftStore } = seeded(over);
        const handle = tutorialStore(storage, browserDraftStore);
        const state = handle.store.getState;
        try {
          await state().connectClient();
          if (!over.status) expect(await state().openFromBookshelf('mine')).toBe(true);
          const before = storage.map.get(TUTORIAL_PROGRESS_KEY);
          expect(await state().removeTutorial()).toBe(false);
          expect(browser.idb.ids().sort()).toEqual(['mine', 'sample']);
          expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(before);
        } finally {
          handle.dispose();
        }
      }
    });

    it.each(['finished', 'restarted', 'detached', 'while-locking'])('refuses a stale removal when another tab changed the tutorial (%s)', async (when) => {
      const { storage, browser, browserDraftStore } = seeded();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      const newer = when === 'restarted' ? record('new') : record('sample', { status: 'done' });
      try {
        await state().connectClient();
        const change = () => when === 'detached'
          ? storage.removeItem(TUTORIAL_PROGRESS_KEY)
          : storage.setItem(TUTORIAL_PROGRESS_KEY, newer);
        if (when === 'while-locking') {
          const remove = browserDraftStore.delete;
          vi.spyOn(browserDraftStore, 'delete').mockImplementationOnce((id, current) => {
            change();
            return remove(id, current);
          });
        } else change();
        expect(await state().removeTutorial()).toBe(false);
        expect(browser.idb.ids()).toContain('sample');
        expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(when === 'detached' ? undefined : newer);
        expect(state().tutorialProgress).toEqual(when === 'detached' ? null : JSON.parse(newer));
        expect(state().toasts.filter((toast) => toast.tone === 'warn')).toHaveLength(1);
      } finally {
        handle.dispose();
      }
    });

    it.each([{ v: 1, step: 7, total: 7, live: 8 }, { v: 2, step: 6, total: 7, live: 7 }])(
      'a peer change to v$v step $step invalidates removal even with a shared timestamp',
      async ({ live, ...peer }) => {
        const { storage, browser, browserDraftStore } = seeded({ v: 1, step: 6, total: 7 });
        const handle = tutorialStore(storage, browserDraftStore);
        const state = handle.store.getState;
        try {
          await state().connectClient();
          expect(state().tutorialProgress?.step).toBe(8);
          const newer = record('sample', peer);
          storage.setItem(TUTORIAL_PROGRESS_KEY, newer);
          expect(await state().removeTutorial()).toBe(false);
          expect(browser.idb.ids()).toContain('sample');
          expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(newer);
          expect(state().tutorialProgress).toMatchObject({ v: 3, step: live });
          expect(state().toasts.at(-1)?.tone).toBe('warn');
        } finally {
          handle.dispose();
        }
      },
    );

    it.each(['startTutorial', 'resumeTutorial'] as const)(
      'a stale %s cannot reclaim a manuscript that replaced the sample in another tab',
      async (action) => {
        const { storage, browser, browserDraftStore } = seeded();
        const handle = tutorialStore(storage, browserDraftStore);
        const state = handle.store.getState;
        try {
          await state().connectClient();
          storage.removeItem(TUTORIAL_PROGRESS_KEY);
          await state()[action]();
          expect(state().tutorialProgress).toBeNull();
          expect(state().tutorialStep).toBeNull();
          expect(state().structure).toBeNull();
          expect(browser.idb.ids().sort()).toEqual(['mine', 'sample']);
          expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
        } finally {
          handle.dispose();
        }
      },
    );

    it.each(['deleted', 'unavailable'])('checks deletion directly when the shelf cannot be listed (%s)', async (outcome) => {
      const { storage, browser, browserDraftStore } = seeded();
      vi.spyOn(browserDraftStore, 'list').mockResolvedValue({ kind: 'transient_error' });
      if (outcome === 'unavailable') vi.spyOn(browserDraftStore, 'delete').mockResolvedValue({ kind: 'error' });
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        expect(state().bookshelf).toHaveLength(0);
        expect(await state().removeTutorial()).toBe(outcome === 'deleted');
        expect(browser.idb.ids().includes('sample')).toBe(outcome !== 'deleted');
        expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(outcome !== 'deleted');
      } finally {
        handle.dispose();
      }
    });

    const replacement = { stage_id: 'replace-1', expected_state_version: 1, source_digest: 'a'.repeat(64) };
    for (const native of [false, true]) {
      it.each(['accepted', 'lost reply', 'partial open', 'refused'])(
        `retires only a possibly replaced sample in ${native ? 'native' : 'browser'} (%s)`,
        async (outcome) => {
          const { storage, browser, browserDraftStore } = seeded();
          const client = createMockClient();
          client.info.mode = native ? 'local_native' : 'browser_wasm';
          client.info.capabilities.bookshelf = native;
          let changed = false;
          let failRead = outcome === 'partial open';
          const handle = tutorialStore(storage, browserDraftStore, {
            info: client.info,
            listBookshelf: async () => [],
            inspectImages: (...args) => {
              if (failRead) throw new Error('image read failed');
              return client.inspectImages(...args);
            },
            applyReplaceManuscript: async () => {
              if (outcome === 'refused') throw new QuireError('stale', 'stale_preview');
              changed = true;
              if (outcome === 'lost reply') throw new QuireError('lost', 'network_error');
              return makeEpubReport({ title: 'My manuscript', state_version: 2, undo_depth: 1 });
            },
            inspectStructure: async () => makeEpubReport(changed
              ? { title: 'My manuscript', state_version: 2, undo_depth: 1 } : {}),
          });
          const state = handle.store.getState;
          try {
            await state().connectClient();
            expect(await state().resumeTutorial()).toBe(!failRead);
            expect(state().tutorialBookOpen).toBe(true);
            failRead = false;
            const result = await state().applyReplaceManuscript(replacement);
            if (outcome === 'refused') {
              expect(result.ok).toBe(false);
              expect(state().tutorialBookOpen).toBe(true);
              expect(readTutorialProgress(storage)?.bookId).toBe('sample');
              return;
            }
            expect(result.ok).toBe(outcome !== 'lost reply');
            expect(state().structure?.title).toBe('My manuscript');
            expect(state().tutorialBookOpen).toBe(false);
            expect(state().tutorialStep).toBeNull();
            expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
            expect(await state().removeTutorial()).toBe(false);
            if (!native) {
              expect(await handle.flushBrowserSave()).toBe(true);
              await state().closeProject();
              await state().startTutorial();
              expect(browser.idb.ids()).toContain('sample');
            }
          } finally {
            handle.dispose();
          }
        },
      );
    }

    for (const native of [false, true]) {
      it.each(['directly', 'after warning'])(
        `replacing the same ${native ? 'library book' : 'browser book'} retires a peer's newer step %s`,
        async (when) => {
          const storage = memoryStorage();
          const id = native ? SLUG : 'sample';
          const key = native ? { bookKey: 'tutorial' } : {};
          storage.setItem(TUTORIAL_PROGRESS_KEY, record(id, key));
          const { browser, browserDraftStore } = browserStorage();
          const library = native ? nativeTutorialStore(storage, browserDraftStore) : null;
          if (library) await library.client.saveToBookshelf!();
          else browser.idb.seedEntry(id, 'Tutorial Book', new Uint8Array([1]), 1_700_000_000);
          const handle = library?.handle ?? tutorialStore(storage, browserDraftStore);
          const state = handle.store.getState;
          try {
            await state().connectClient();
            expect(await state().resumeTutorial()).toBe(true);
            // A second native reader or a thawed tab can publish progress on this same book.
            storage.setItem(TUTORIAL_PROGRESS_KEY, record(id, { ...key, step: 5 }));
            if (when === 'after warning') {
              state().setTutorialStep(2);
              expect(state().tutorialStep).toBeNull();
              expect(state().toasts.at(-1)?.tone).toBe('warn');
              expect(readTutorialProgress(storage)?.step).toBe(5);
            }
            expect((await state().applyReplaceManuscript(replacement)).ok).toBe(true);
            expect(readTutorialProgress(storage)).toBeNull();
            expect(state().tutorialBookOpen).toBe(false);
            expect(await (native ? state().saveToBookshelf(id) : handle.flushBrowserSave())).toBe(true);
            await state().closeProject();
            expect(await state().removeTutorial()).toBe(false);
            expect(await state().resumeTutorial()).toBe(false);
            await state().startTutorial();
            expect(state().bookshelf.map((b) => b.id)).toContain(id);
          } finally {
            handle.dispose();
          }
        },
      );
    }

    it.each(['tutorial', 'replacement'])('deleting the sample respects a newer step on the %s library identity', async (bookKey) => {
      const storage = memoryStorage();
      const { browserDraftStore } = browserStorage();
      const { handle } = nativeTutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().startTutorial();
        expect(await state().saveToBookshelf()).toBe(true);
        storage.setItem(TUTORIAL_PROGRESS_KEY, record(SLUG, { bookKey, step: 5 }));
        expect(await state().deleteFromBookshelf(SLUG, 'tutorial')).toBe(true);
        const sameBook = bookKey === 'tutorial';
        expect(state().tutorialBookOpen).toBe(sameBook);
        expect(state().tutorialStep).toBeNull();
        expect(state().toasts.filter((toast) => toast.tone === 'warn')).toHaveLength(1);
        expect(readTutorialProgress(storage)).toMatchObject({ bookId: sameBook ? '' : SLUG, step: 5 });
        await state().closeProject();
        if (sameBook) expect(readTutorialProgress(storage)).toBeNull();
        else expect(readTutorialProgress(storage)).toMatchObject({ bookId: SLUG, bookKey, step: 5 });
      } finally {
        handle.dispose();
      }
    });

    it('a thawed copy cannot remove, advance or replace the original lesson', async () => {
      const { storage, browser } = seeded({ step: 3 });
      const env = browser.tabEnv('frozen', { ids: () => 'rotated' });
      const frozen = createBrowserDraftStore(env);
      draftStores.push(frozen);
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      const client = createMockClient();
      const first = tutorialStore(storage, frozen, {
        setTypography: async (...args) => {
          await gate;
          return client.setTypography(...args);
        },
      });
      const second = tutorialStore(storage, peerTab(browser));
      const a = first.store.getState;
      const b = second.store.getState;
      try {
        await a().connectClient();
        await b().connectClient();
        expect(await a().resumeTutorial()).toBe(true);
        browser.locks.dropOwner('frozen');
        await settle();
        expect(await b().resumeTutorial()).toBe(true);
        // While removal waits for a write, waking this tab gives it a different copy.
        const edit = a().updateTypography({ font_size_pt: 14 }, false);
        const removal = a().removeTutorial();
        await settle();
        env.window.dispatch('pageshow', { persisted: true });
        await settle();
        expect(a().activeShelfDocId).toBe('rotated');
        release();
        await edit;
        expect(await removal).toBe(false);
        expect(a().tutorialBookOpen).toBe(false);
        expect(a().tutorialStep).toBeNull();
        expect((await a().applyReplaceManuscript(replacement)).ok).toBe(true);
        expect(await first.flushBrowserSave()).toBe(true);
        expect(readTutorialProgress(storage)).toMatchObject({ bookId: 'sample', step: 3 });
        b().setTutorialStep(4);
        expect(readTutorialProgress(storage)).toMatchObject({ bookId: 'sample', step: 5 });
        expect(await b().removeTutorial()).toBe(true);
        expect(browser.idb.ids().sort()).toEqual(['mine', 'rotated']);
      } finally {
        release();
        first.dispose();
        second.dispose();
      }
    });

    it.each(['remove', 'restart', 'advance'])('a stale shelf cannot reclaim a personal manuscript via %s', async (action) => {
      const { storage, browser, browserDraftStore } = seeded();
      const first = tutorialStore(storage, browserDraftStore);
      const other = tutorialStore(storage, peerTab(browser));
      const a = first.store.getState;
      const b = other.store.getState;
      try {
        await a().connectClient();
        await b().connectClient();
        expect(await a().resumeTutorial()).toBe(true);
        expect((await a().applyReplaceManuscript(replacement)).ok).toBe(true);
        expect(await first.flushBrowserSave()).toBe(true);
        await a().closeProject();
        expect(await b().openFromBookshelf('sample')).toBe(true);
        expect(onTutorialBook(b())).toBe(false);
        if (action === 'advance') b().setTutorialStep(3);
        expect(readTutorialProgress(storage)).toBeNull();
        if (action === 'remove') expect(await b().removeTutorial()).toBe(false);
        else await b().startTutorial();
        expect(browser.idb.ids()).toContain('sample');
      } finally {
        first.dispose();
        other.dispose();
      }
    });

    it.each(['retry', 'unavailable', 'late save'])('Continue never deletes a missing shelf entry (%s)', async (scenario) => {
      const { storage, browser, browserDraftStore } = seeded({ step: 4 });
      const listing = vi.spyOn(browserDraftStore, 'list');
      if (scenario === 'unavailable') listing.mockResolvedValue({ kind: 'transient_error' });
      if (scenario === 'retry') listing.mockResolvedValueOnce({ kind: 'transient_error' });
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        if (scenario === 'late save') handle.store.setState({ bookshelf: [] });
        const deletion = vi.spyOn(browserDraftStore, 'delete');
        expect(await state().resumeTutorial()).toBe(scenario !== 'unavailable');
        expect(deletion).not.toHaveBeenCalled();
        expect(browser.idb.ids()).toContain('sample');
        expect(readTutorialProgress(storage)).toMatchObject({ bookId: 'sample', step: 4 });
        if (scenario === 'unavailable') expect(state().toasts.at(-1)?.tone).toBe('warn');
        else expect(state().tutorialStep).toBe(3);
      } finally {
        handle.dispose();
      }
    });

    it.each(['advance', 'finish', 'restart', 'remove'])('a stale %s leaves the newer run intact with an explanation', async (action) => {
      const { storage, browserDraftStore } = seeded();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        if (action === 'advance' || action === 'finish') expect(await state().resumeTutorial()).toBe(true);
        const newer = record('new-sample');
        storage.setItem(TUTORIAL_PROGRESS_KEY, newer);
        if (action === 'advance') state().setTutorialStep(3);
        if (action === 'finish') state().finishTutorial();
        if (action === 'restart') await state().startTutorial();
        if (action === 'remove') expect(await state().removeTutorial()).toBe(false);
        expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(newer);
        expect(state().tutorialProgress?.bookId).toBe('new-sample');
        expect(state().tutorialBookOpen).toBe(false);
        expect(state().toasts.at(-1)?.tone).toBe('warn');
      } finally {
        handle.dispose();
      }
    });

    it.each(['unlisted', 'resaved'])('closing a saved %s sample keeps its progress', async (scenario) => {
      const storage = memoryStorage();
      const { browser, browserDraftStore } = browserStorage();
      const listing = vi.spyOn(browserDraftStore, 'list');
      if (scenario === 'unlisted') listing.mockResolvedValue({ kind: 'transient_error' });
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().startTutorial();
        state().setTutorialStep(4);
        const bookId = state().activeShelfDocId!;
        expect(await handle.flushBrowserSave()).toBe(true);
        if (scenario === 'resaved') {
          expect(await state().deleteFromBookshelf(bookId)).toBe(true);
          expect(state().tutorialProgress?.bookId).toBe('');
          await state().updateTypography({ font_size_pt: 13 }, false);
          expect(await handle.flushBrowserSave()).toBe(true);
        }
        await state().closeProject();
        expect(browser.idb.ids()).toContain(bookId);
        expect(readTutorialProgress(storage)).toMatchObject({ bookId, step: 5 });
        listing.mockRestore();
        expect(await state().resumeTutorial()).toBe(true);
        expect(state().tutorialStep).toBe(4);
      } finally {
        handle.dispose();
      }
    });

    it.each([true, false])('Continue preserves the lesson when a peer holds its copy (native %s)', async (native) => {
      const { storage, browser, browserDraftStore } = seeded({ step: 3 });
      expect(await peerTab(browser).tryLockDoc('sample')).toBe('acquired');
      const handle = native ? nativeTutorialStore(storage, browserDraftStore).handle : tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        expect(await state().resumeTutorial()).toBe(false);
        expect(state().structure).toBeNull();
        expect(state().toasts.at(-1)?.tone).toBe('warn');
        expect(readTutorialProgress(storage)).toMatchObject({ bookId: 'sample', step: 3 });
      } finally {
        handle.dispose();
      }
    });

    it.each(['new', 'migrated'])('keeps a %s lesson resumable when writing progress is blocked', async (kind) => {
      const { storage, browserDraftStore } = kind === 'migrated'
        ? seeded({ v: 1, step: 5, total: 7 })
        : { storage: memoryStorage(), ...browserStorage() };
      const original = storage.map.get(TUTORIAL_PROGRESS_KEY);
      storage.setItem = () => { throw new Error('quota'); };
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        if (kind === 'migrated') expect(await state().resumeTutorial()).toBe(true);
        else await state().startTutorial();
        state().setTutorialStep(4);
        expect(await handle.flushBrowserSave()).toBe(true);
        await state().closeProject();
        expect(await state().resumeTutorial()).toBe(true);
        expect(state().tutorialStep).toBe(4);
        expect(state().tutorialProgress).toMatchObject({ v: 3, step: 5 });
        expect(storage.map.get(TUTORIAL_PROGRESS_KEY)).toBe(original);
      } finally {
        handle.dispose();
      }
    });

    it('keeps the sample and its progress while another tab has it open', async () => {
      const { storage, browser, browserDraftStore } = seeded();
      expect(await peerTab(browser).tryLockDoc('sample')).toBe('acquired');
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        expect(await state().removeTutorial()).toBe(false);
        expect(browser.idb.ids()).toContain('sample');
        expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: 'sample' });
        expect(state().toasts.at(-1)?.tone).toBe('warn');
      } finally {
        handle.dispose();
      }
    });

    it.each(['before', 'after'])('cancels an open browser tutorial %s its first autosave', async (when) => {
      vi.useFakeTimers();
      const storage = memoryStorage();
      const { browser, browserDraftStore } = browserStorage();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().startTutorial();
        if (when === 'after') {
          await vi.advanceTimersByTimeAsync(1400);
          await settle();
          expect(browser.idb.ids()).toHaveLength(1);
        }
        state().setTutorialRemoveOpen(true);
        expect(await state().removeTutorial()).toBe(true);
        expect(state()).toMatchObject({
          structure: null, tutorialStep: null, tutorialProgress: null, activeModal: null, pendingReplace: null,
        });
        await vi.advanceTimersByTimeAsync(5000);
        await settle();
        expect(browser.idb.ids()).toEqual([]);
        expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
      } finally {
        handle.dispose();
        vi.useRealTimers();
      }
    });

    it.each(['refused', 'edited'])('keeps the open tutorial when the delete is %s', async (outcome) => {
      vi.useFakeTimers();
      const storage = memoryStorage();
      const { browserDraftStore } = browserStorage();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().startTutorial();
        await vi.advanceTimersByTimeAsync(1400);
        await settle();
        const remove = browserDraftStore.delete;
        vi.spyOn(browserDraftStore, 'delete').mockImplementationOnce(async (id) => {
          if (outcome === 'refused') return { kind: 'conflict' };
          state().setTextDraft('1:0', 'Typed after the confirmation.');
          return remove(id);
        });
        expect(await state().removeTutorial()).toBe(false);
        expect(state().structure).not.toBeNull();
        expect(state().tutorialBookOpen).toBe(true);
        expect(state().tutorialProgress?.status).toBe('active');
        if (outcome === 'refused') expect(state().toasts.at(-1)?.tone).toBe('warn');
        if (outcome === 'edited') {
          expect(state().textDrafts['1:0']).toBeDefined();
          await vi.advanceTimersByTimeAsync(1400);
          await settle();
          expect(state().bookshelf).toHaveLength(1);
          const bookId = state().bookshelf[0].id;
          expect(state().tutorialProgress?.bookId).toBe(bookId);
          await state().closeProject();
          expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId });
          expect(await state().resumeTutorial()).toBe(true);
          expect(state().activeShelfDocId).toBe(bookId);
        }
      } finally {
        handle.dispose();
        vi.useRealTimers();
      }
    });

    it('a replaced working copy never takes the record of the run that replaced it', async () => {
      const { storage, browserDraftStore } = seeded();
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        const remove = browserDraftStore.delete;
        vi.spyOn(browserDraftStore, 'delete').mockImplementationOnce(async (id) => {
          await state().startTutorial();
          return remove(id);
        });
        expect(await state().removeTutorial()).toBe(false);
        expect(state().structure).not.toBeNull();
        expect(state().tutorialProgress?.status).toBe('active');
        expect(state().tutorialProgress?.bookId).not.toBe('sample');
      } finally {
        handle.dispose();
      }
    });

    it.each(['before opening', 'while deleting'])('deletion clears progress created %s only on the deleted book', async (timing) => {
      const { storage, browserDraftStore } = seeded();
      if (timing === 'while deleting') storage.removeItem(TUTORIAL_PROGRESS_KEY);
      const handle = tutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        const remove = browserDraftStore.delete;
        vi.spyOn(browserDraftStore, 'delete').mockImplementationOnce(async (id) => {
          await state().openFromBookshelf('mine');
          if (timing === 'while deleting') storage.setItem(TUTORIAL_PROGRESS_KEY, record(id));
          return remove(id);
        });
        await state().deleteFromBookshelf('sample');
        expect(state().structure).not.toBeNull();
        expect(state().browserSave).toBe('saved');
        expect(state().tutorialProgress).toBeNull();
        expect(readTutorialProgress(storage)).toBeNull();
        expect(state().toasts.filter((toast) => toast.tone === 'warn')).toHaveLength(0);
        expect(state().bookshelf.map((b) => b.id)).toEqual(['mine']);
      } finally {
        handle.dispose();
      }
    });

    it.each(['remove', 'edit'] as const)('keeps an accepted native library copy visible across %s during Save', async (action) => {
      const storage = memoryStorage();
      const { browserDraftStore } = browserStorage();
      const { handle, client } = nativeTutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      let release!: () => void;
      const gate = new Promise<void>((resolve) => { release = resolve; });
      const save = vi.mocked(client.saveToBookshelf!);
      const write = save.getMockImplementation()!;
      save.mockImplementationOnce(async (...args) => {
        await gate;
        return write(...args);
      });
      try {
        await state().connectClient();
        await state().startTutorial();
        state().setTutorialStep(4);
        const pending = state().saveProject();
        await vi.waitFor(() => expect(save).toHaveBeenCalled());
        const removal = action === 'remove' ? state().removeTutorial() : null;
        if (!removal) await state().updateTypography({ font_size_pt: 14 }, false);
        release();
        expect(await pending).toBe(action === 'remove');
        if (removal) {
          expect(await removal).toBe(true);
          expect(state().tutorialProgress).toBeNull();
        } else {
          expect(state().hasUnsavedChanges).toBe(true);
          state().requestCloseProject();
          await vi.waitFor(() => expect(state().pendingReplace).not.toBeNull());
          await state().confirmPendingReplace('discard');
          expect(readTutorialProgress(storage)).toMatchObject({ bookId: SLUG, bookKey: 'tutorial', step: 5 });
          expect(await state().resumeTutorial()).toBe(true);
          expect(state().tutorialStep).toBe(4);
        }
        expect(client.deleteFromBookshelf).not.toHaveBeenCalled();
        expect(state().bookshelf.map((b) => b.id)).toEqual([SLUG]);
      } finally {
        release();
        handle.dispose();
      }
    });

    it('keeps the native library save and clears only the progress', async () => {
      for (const open of [true, false]) {
        const storage = memoryStorage();
        const { browser, browserDraftStore } = browserStorage();
        const { handle, client } = nativeTutorialStore(storage, browserDraftStore);
        const state = handle.store.getState;
        try {
          await state().connectClient();
          await state().startTutorial();
          expect(await state().saveToBookshelf()).toBe(true);
          if (!open) await state().closeProject();
          expect(await state().removeTutorial()).toBe(true);
          expect(client.deleteFromBookshelf).not.toHaveBeenCalled();
          expect(state().bookshelf.map((b) => b.id)).toEqual([SLUG]);
          expect(browser.idb.ids()).toEqual([]);
          expect(state().structure).toBeNull();
          expect(state().tutorialProgress).toBeNull();
        } finally {
          handle.dispose();
        }
      }
    });

    it('deletes the native recovery draft, never a book under a reused slug', async () => {
      for (const target of ['sample', SLUG]) {
        const { storage, browser, browserDraftStore } = seeded();
        if (target === SLUG) {
          storage.setItem(TUTORIAL_PROGRESS_KEY, record(SLUG, { bookKey: 'tutorial' }));
        }
        const { handle, client, saveOtherBook } = nativeTutorialStore(storage, browserDraftStore);
        saveOtherBook();
        const state = handle.store.getState;
        try {
          await state().connectClient();
          expect(await state().removeTutorial()).toBe(true);
          expect(client.deleteFromBookshelf).not.toHaveBeenCalled();
          expect(state().bookshelf.map((b) => b.id)).toEqual([SLUG]);
          expect(browser.idb.ids().sort()).toEqual(target === SLUG ? ['mine', 'sample'] : ['mine']);
          expect(state().recoveredDraft?.id).toBe('mine');
          expect(state().tutorialProgress).toBeNull();
        } finally {
          handle.dispose();
        }
      }
    });

    it('cancels an open native tutorial when recovery storage does not work at all', async () => {
      const storage = memoryStorage();
      const { browserDraftStore } = browserStorage();
      const { handle } = nativeTutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        await state().startTutorial();
        vi.spyOn(browserDraftStore, 'delete').mockResolvedValue({ kind: 'error' });
        vi.spyOn(browserDraftStore, 'list').mockResolvedValue({ kind: 'transient_error' });
        expect(await state().removeTutorial()).toBe(true);
        expect(state().structure).toBeNull();
        expect(state().tutorialProgress).toBeNull();
      } finally {
        handle.dispose();
      }
    });

    it('keeps the native card when its draft cannot be deleted', async () => {
      const { storage, browser, browserDraftStore } = seeded();
      const { handle } = nativeTutorialStore(storage, browserDraftStore);
      const state = handle.store.getState;
      try {
        await state().connectClient();
        vi.spyOn(browserDraftStore, 'delete').mockResolvedValue({ kind: 'error' });
        expect(await state().removeTutorial()).toBe(false);
        expect(browser.idb.ids()).toContain('sample');
        expect(state().tutorialProgress).toMatchObject({ status: 'active', bookId: 'sample' });
        expect(state().toasts).toHaveLength(1);
      } finally {
        handle.dispose();
      }
    });
  });

  it.each([
    ['active', 'deleted', null],
    ['done', 'deleted', { status: 'done', bookId: '' }],
    ['active', 'error', { status: 'active', bookId: 'draft' }],
  ])('discarding the native %s tutorial draft (%s) leaves no record of a missing book', async (status, kind, expected) => {
    const storage = memoryStorage();
    storage.setItem(TUTORIAL_PROGRESS_KEY, JSON.stringify({
      v: 1, bookId: 'draft', step: 2, total: 7, status, updatedAt: 1,
    }));
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('draft', 'Tutorial Book', new Uint8Array([1]), 1_700_000_000);
    const { handle } = nativeTutorialStore(storage, browserDraftStore);
    const state = handle.store.getState;
    try {
      await state().connectClient();
      if (kind === 'error') vi.spyOn(browserDraftStore, 'delete').mockResolvedValue({ kind: 'error' });
      await state().discardDraft('draft');
      if (expected) expect(readTutorialProgress(storage)).toMatchObject(expected);
      else expect(storage.map.has(TUTORIAL_PROGRESS_KEY)).toBe(false);
      expect(state().recoveredDraft?.id ?? null).toBe(kind === 'error' ? 'draft' : null);
    } finally {
      handle.dispose();
    }
  });

  it('refuses to resume without an active record', async () => {
    const storage = memoryStorage();
    const { browserDraftStore } = browserStorage();
    const handle = tutorialStore(storage, browserDraftStore);
    try {
      await handle.store.getState().connectClient();
      expect(await handle.store.getState().resumeTutorial()).toBe(false);
      expect(handle.store.getState().tutorialStep).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('keeps the saved book on the shelf when a browser recovery draft is discarded', async () => {
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('crash-1', 'Crash Draft', new Uint8Array([1]), 1_700_000_002);
    const handle = tutorialStore(memoryStorage(), browserDraftStore);
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      const entry = state().bookshelf.find((b) => b.id === 'crash-1');
      expect(entry).toBeDefined();
      handle.store.setState({ recoveredDraft: entry ?? null });

      await state().discardDraft('crash-1');
      expect(state().recoveredDraft).toBeNull();
      expect(browser.idb.ids()).toEqual(['crash-1']);
      expect(state().bookshelf.map((b) => b.id)).toEqual(['crash-1']);
    } finally {
      handle.dispose();
    }
  });
});

describe('createStudioStore (edits, navigation and selection while a book opens or switches)', () => {
  afterEach(() => {
    for (const store of draftStores.splice(0)) store.dispose();
  });

  const EPUB_BYTES = [0x50, 0x4b, 0x03, 0x04];

  /**
   * Lets every call of `target[key]` run at once, but keeps back the reply of the first call that
   * `matches` accepts until `release()`, the way a slow engine reply lands after a later request's.
   */
  function holdFirstReply(target: object, key: string, matches: (args: unknown[]) => boolean) {
    const slot = target as Record<string, (...args: unknown[]) => Promise<unknown>>;
    const original = slot[key];
    let markEntered!: () => void;
    let release!: () => void;
    const entered = new Promise<void>((resolve) => {
      markEntered = resolve;
    });
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    let armed = true;
    slot[key] = async (...args: unknown[]) => {
      const reply = original.apply(target, args);
      if (armed && matches(args)) {
        armed = false;
        markEntered();
        await gate;
      }
      return reply;
    };
    return { entered, release };
  }

  function transactionStore(mode: 'browser_wasm' | 'local_native', overrides?: Partial<QuireClient>) {
    const client = createMockClient({ listBookshelf: async () => [], ...overrides });
    client.info.mode = mode;
    client.info.capabilities.bookshelf = mode === 'local_native';
    client.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('book', 'Book', new Uint8Array([1]));
    const triggerDownload = vi.fn();
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, triggerDownload,
      localStorage: null, sessionStorage: null,
    });
    return { handle, client, state: handle.store.getState, browserDraftStore, triggerDownload };
  }

  const WRITES: Array<[keyof QuireClient, (s: StudioStore) => Promise<unknown>]> = [
    ['appendManuscript', (s) => s.appendManuscript(makeFile('extra.epub', EPUB_BYTES))],
    ['ungroupLiterary', (s) => s.ungroupLiterary(3)],
    ['editBlock', (s) => s.editBlock(1, 0, { align: 'right' })],
    ['updateNode', (s) => s.updateNode(1, 'Revised')],
  ];

  it.each([
    ['browser_wasm', 'autosave'],
    ['browser_wasm', 'explicit save'],
    ['local_native', 'recovery'],
  ] as const)('waits for the incoming document identity before %s %s', async (mode, save) => {
    vi.useFakeTimers();
    const latest = new Uint8Array([2]);
    const { handle, state, browserDraftStore } = transactionStore(mode, {
      exportProjectArchive: async () => latest,
      openFromBookshelf: async () => makeEpubReport(),
    });
    let release!: () => void;
    const lock = new Promise<void>((resolve) => { release = resolve; });
    try {
      await state().connectClient();
      const browser = mode === 'browser_wasm';
      if (browser) await state().openFromBookshelf('book');
      else await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      const previous = state().activeShelfDocId!;
      const start = browserDraftStore.startNewDoc;
      // Hold the lock acquisition itself. A delayed reply alone already activated the new ID.
      vi.spyOn(browserDraftStore, 'startNewDoc').mockImplementationOnce(async (current) => {
        await lock;
        return start(current);
      });
      const opening = browser
        ? state().importManuscript(makeFile('next.epub', EPUB_BYTES))
        : state().openFromBookshelf('next');
      await settle();
      expect(state().activeShelfDocId).toBeNull();
      expect(browserDraftStore.getActiveDocId()).toBe(previous);
      await state().selectNode(1, true);
      await state().editBlock(1, 0, { align: 'right' });
      const explicit = save === 'explicit save' ? state().saveToBookshelf() : null;
      await vi.advanceTimersByTimeAsync(1400);
      expect(await browserDraftStore.read(previous)).toMatchObject(
        browser ? { bytes: new Uint8Array([1]) } : { kind: 'missing' },
      );
      release();
      expect(await opening).toBe(true);
      if (explicit) expect(await explicit).toBe(true);
      await vi.advanceTimersByTimeAsync(1400);
      expect(state().activeShelfDocId).not.toBe(previous);
      expect(await browserDraftStore.read(state().activeShelfDocId!)).toMatchObject({ bytes: latest });
    } finally {
      release();
      handle.dispose();
      vi.useRealTimers();
    }
  });

  for (const mode of ['browser_wasm', 'local_native'] as const) {
    it.each(['success', 'failure'])(`freezes outgoing drafts only until replacement %s in ${mode}`, async (result) => {
      const { handle, state } = transactionStore(mode, {
        importManuscript: async (name) => {
          if (name === 'next.epub' && result === 'failure') throw new Error('Malformed EPUB');
          return makeEpubReport({ title: name });
        },
      });
      const file = makeFile('next.epub', EPUB_BYTES);
      const hold = holdFirstReply(file, 'arrayBuffer', () => true);
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
        state().switchCanvasView('edit');
        state().setTextDraft('1:0', 'Before opening');
        await state().importDroppedFile(file);
        expect(state().pendingReplace?.kind).toBe('replace');
        const opening = state().confirmPendingReplace('discard');
        await hold.entered;
        expect(state().openingProject).toBe(true);
        state().setTextDraft('1:0', null);
        state().setTextDraft('1:1', 'While opening');
        expect(Object.keys(state().textDrafts)).toEqual(['1:0']);
        hold.release();
        await opening;
        expect(state().openingProject).toBe(false);
        expect(state().structure?.title).toBe(result === 'success' ? 'next.epub' : 'book.epub');
        expect(state().textDrafts['1:0']?.value).toBe(result === 'success' ? undefined : 'Before opening');
        state().setTextDraft('1:1', 'After opening');
        expect(state().textDrafts['1:1']?.value).toBe('After opening');
      } finally {
        hold.release();
        handle.dispose();
      }
    });

    it.each(['dialog', 'newer file'])(`rechecks a file after a pending write and a %s in ${mode}`, async (change) => {
      const { client, handle, state } = transactionStore(mode);
      const hold = holdFirstReply(client, 'editBlock', () => true);
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('open.md', 'Original'));
        const editing = state().editBlock(1, 0, 'Saved text');
        await hold.entered;
        let allowed = true;
        const opening = state().importDroppedFiles([makeFile('first.md', 'First')], () => allowed);
        await settle();
        if (change === 'dialog') allowed = false;
        const later = allowed ? state().importDroppedFile(makeFile('next.md', 'Next')) : null;
        await settle();
        hold.release();
        await Promise.all([editing, opening, later]);
        const native = mode === 'local_native';
        expect(state().pendingReplace?.incomingName).toBe(native && allowed ? 'next.md' : undefined);
        const opened = vi.mocked(client.importManuscript).mock.calls.map(([name]) => name);
        expect(opened).toEqual(!native && allowed ? ['open.md', 'next.md'] : ['open.md']);
      } finally {
        hold.release();
        handle.dispose();
      }
    });

    it(`lets a modal veto an append still reading local bytes in ${mode}`, async () => {
      const { client, handle, state } = transactionStore(mode);
      const file = makeFile('extra.md', 'Extra');
      const hold = holdFirstReply(file, 'arrayBuffer', () => true);
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('open.md', 'Original'));
        let allowed = true;
        const appending = state().appendManuscript(file, undefined, () => allowed);
        await hold.entered;
        allowed = false;
        hold.release();
        expect(await appending).toBe(false);
        expect(client.appendManuscript).not.toHaveBeenCalled();
        expect(state().structuralBusy).toBe(false);
      } finally {
        hold.release();
        handle.dispose();
      }
    });

    it.each(WRITES)(`protects a submitted %s before Home in ${mode}`, async (key, change) => {
      const latest = new Uint8Array([2]);
      const { client, browserDraftStore, handle, state } = transactionStore(mode, {
        exportProjectArchive: async () => latest,
      });
      const hold = holdFirstReply(client, key, () => true);
      try {
        await state().connectClient();
        if (mode === 'browser_wasm') await state().openFromBookshelf('book');
        else await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
        const editing = change(state());
        await hold.entered;
        state().requestCloseProject();
        await settle();
        expect(state().structure).not.toBeNull();
        hold.release();
        await editing;
        await settle();
        if (mode === 'browser_wasm') {
          expect(state().structure).toBeNull();
          expect(await browserDraftStore.read('book')).toMatchObject({ bytes: latest });
        } else {
          expect(state().pendingReplace?.kind).toBe('close');
          expect(state().hasUnsavedChanges).toBe(true);
        }
      } finally {
        hold.release();
        handle.dispose();
      }
    });

    it(`never downloads an incoming archive under the previous title in ${mode}`, async () => {
      const { client, handle, state, triggerDownload } = transactionStore(mode, {
        importManuscript: async (name) => makeEpubReport({ title: name }),
      });
      const hold = holdFirstReply(client, 'importManuscript', (args) => args[0] === 'next.epub');
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('previous.epub', EPUB_BYTES));
        const opening = state().importManuscript(makeFile('next.epub', EPUB_BYTES));
        await hold.entered;
        const exporting = state().exportArchive();
        await settle();
        hold.release();
        await Promise.all([opening, exporting]);
        expect(triggerDownload).not.toHaveBeenCalled();
        expect(state().structure?.title).toBe('next.epub');
        expect(await state().exportArchive()).toBe(true);
        expect(triggerDownload).toHaveBeenCalledTimes(1);
      } finally {
        hold.release();
        handle.dispose();
      }
    });
  }

  it.each([
    ['importManuscript', (s: StudioStore) => s.importManuscript(makeFile('next.epub', EPUB_BYTES))],
    ['openFromBookshelf', (s: StudioStore) => s.openFromBookshelf('next')],
  ] as const)('keeps %s and the native engine together during overlapping opens', async (key, open) => {
    let engineTitle = 'Previous';
    const load = async (name: string) => {
      if (name === 'bad.epub') throw new Error('Malformed EPUB');
      engineTitle = 'Next';
      return makeEpubReport({ title: engineTitle });
    };
    const { client, handle, state } = transactionStore('local_native', {
      loadProjectArchive: async () => makeEpubReport({ title: engineTitle }),
      importManuscript: load,
      openFromBookshelf: load,
    });
    const hold = holdFirstReply(client, key, () => true);
    try {
      await state().connectClient();
      await state().loadArchive(makeFile('previous.quire', [1]));
      const opening = open(state());
      await hold.entered;
      const overlapping = state().importManuscript(makeFile('bad.epub', [0]));
      hold.release();
      await Promise.all([opening, overlapping]);
      expect(state().structure?.title).toBe(engineTitle);
    } finally {
      hold.release();
      handle.dispose();
    }
  });

  it.each([
    ...WRITES,
    ['setTypography', (s: StudioStore) => s.updateTypography({ font_size_pt: 16 })],
    ['setImposition', (s: StudioStore) => s.updateImposition({ sheet_margin_mm: 4 })],
    ['undo', (s: StudioStore) => s.undo()],
  ] as const)('does not send %s from the outgoing book to the incoming session', async (key, change) => {
    const { client, handle, state } = transactionStore('local_native');
    const hold = holdFirstReply(client, 'importManuscript', (args) => args[0] === 'next.epub');
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      const opening = state().importManuscript(makeFile('next.epub', EPUB_BYTES));
      await hold.entered;
      const editing = change(state());
      await settle();
      hold.release();
      await Promise.all([opening, editing]);
      expect(client[key]).not.toHaveBeenCalled();
      expect(state().hasUnsavedChanges).toBe(false);
      await change(state());
      expect(client[key]).toHaveBeenCalledTimes(1);
    } finally {
      hold.release();
      handle.dispose();
    }
  });

  it.each(['scheduled', 'in flight'])('preserves native recovery across a library conflict while the draft is %s', async (phase) => {
    vi.useFakeTimers();
    const bytes = new Uint8Array([42]);
    let conflict = true;
    const { client, handle, state, browserDraftStore } = transactionStore('local_native', {
      openFromBookshelf: async () => makeEpubReport(),
      exportProjectArchive: async () => bytes,
      saveToBookshelf: async () => {
        if (conflict) throw new QuireError('Book changed on disk', 'bookshelf_changed');
        return {
          project_id: 'native', title: 'Book', authors: [], volume_count: 1, total_words: 12,
          archive_bytes: bytes.length, saved_at_unix: 1, checkpoints: [],
        };
      },
    });
    const hold = holdFirstReply(client, 'exportProjectArchive', () => true);
    try {
      await state().connectClient();
      await state().openFromBookshelf('native');
      const id = state().activeShelfDocId!;
      await state().updateTypography({ font_size_pt: 16 }, false);
      if (phase === 'in flight') {
        await vi.advanceTimersByTimeAsync(1400);
        await hold.entered;
      }
      expect(await state().saveToBookshelf()).toBe(false);
      hold.release();
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(await browserDraftStore.read(id)).toMatchObject({ kind: 'ok', bytes });
      expect(state().hasUnsavedChanges).toBe(true);

      conflict = false;
      expect(await state().saveToBookshelf()).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);
      expect((await browserDraftStore.read(id)).kind).toBe('missing');
    } finally {
      hold.release();
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each([
    ['save', 'network_error'],
    ['save', 'io_error'],
    ['save', 'recovery_required'],
    ['save as', 'request_timeout'],
    ['delete', 'network_error'],
    ['delete other', 'network_error'],
  ])('protects the native working copy after %s returns %s', async (action, code) => {
    vi.useFakeTimers();
    const failure = new QuireError('Shelf unavailable', code);
    const entry = await createShelfClient().saveToBookshelf!();
    const save = vi.fn(async () => entry);
    const { state, handle, browserDraftStore } = transactionStore('local_native', {
      saveToBookshelf: save,
      deleteFromBookshelf: async () => { throw failure; },
    });
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      expect(await state().saveToBookshelf()).toBe(true);
      const draft = state().activeShelfDocId!;
      if (action.startsWith('save')) {
        await state().updateTypography({ font_size_pt: 15 }, false);
        save.mockRejectedValueOnce(failure);
        const target = action === 'save as' ? 'copy' : undefined;
        expect(await state().saveToBookshelf(target, 'proof')).toBe(false);
        expect(save).toHaveBeenCalledTimes(2);
        await state().undo();
        expect(state().structure?.undo_depth).toBe(0);
      } else {
        const id = action === 'delete' ? entry.project_id : 'another';
        expect(await state().deleteFromBookshelf(id)).toBe(false);
      }
      const atRisk = action !== 'delete other';
      expect(state().hasUnsavedChanges).toBe(atRisk);
      await vi.advanceTimersByTimeAsync(1400);
      expect((await browserDraftStore.read(draft)).kind).toBe(atRisk ? 'ok' : 'missing');
      state().requestCloseProject();
      await settle();
      expect(state().pendingReplace?.kind).toBe(atRisk ? 'close' : undefined);
      if (atRisk) {
        state().cancelPendingReplace();
        expect(await state().saveToBookshelf()).toBe(true);
        expect(state().hasUnsavedChanges).toBe(false);
      }
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each([
    ['browser_wasm', 'Combine'],
    ['browser_wasm', 'Format Guide'],
    ['local_native', 'Combine'],
    ['local_native', 'Format Guide'],
  ] as const)('a late Save in %s cannot dismiss a newly opened %s', async (mode, dialog) => {
    const { client, handle, state } = transactionStore(mode, {
      saveToBookshelf: createShelfClient().saveToBookshelf,
    });
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      const gen = state().projectGen;
      const hold = holdFirstReply(client, mode === 'browser_wasm' ? 'exportProjectArchive' : 'saveToBookshelf', () => true);
      const save = state().saveProject();
      await hold.entered;
      state().requestCloseProject();
      const files = ['one.epub', 'two.epub'].map((name) => makeFile(name, EPUB_BYTES));
      if (dialog === 'Combine') state().openCombineImport(files);
      else state().setFormatGuideOpen(true);
      hold.release();
      expect(await save).toBe(true);
      await settle();
      expect(state().pendingCombineFiles).toEqual(dialog === 'Combine' ? files : null);
      expect(state().formatGuideOpen).toBe(dialog === 'Format Guide');
      expect(state().pendingReplace).toBeNull();
      expect(state().projectGen).toBe(gen);
    } finally {
      handle.dispose();
    }
  });

  it.each([
    ['open', 'book', false],
    ['open', 'peer', true],
    ['import', 'peer', true],
    ['deleted', 'peer', true],
    ['unconfirmed', 'peer', false],
  ] as const)('checks save eligibility for a %s book before restoring a checkpoint of %s', async (source, target, canSave) => {
    const { client, handle, state } = transactionStore('local_native', {
      saveToBookshelf: vi.fn(createShelfClient().saveToBookshelf!),
      openFromBookshelf: vi.fn(async () => makeEpubReport()),
      deleteFromBookshelf: async () => true,
    });
    try {
      await state().connectClient();
      if (source === 'open' || source === 'deleted') await state().openFromBookshelf('book');
      else await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      await state().updateTypography({ font_size_pt: 14 }, false);
      if (source === 'deleted') expect(await state().deleteFromBookshelf('book')).toBe(true);
      const save = vi.mocked(client.saveToBookshelf!);
      if (source === 'unconfirmed') {
        save.mockRejectedValueOnce(new QuireError('Reply lost', 'network_error'));
        expect(await state().saveProject()).toBe(false);
        save.mockClear();
      }
      const prompt = state().openFromBookshelf(target, { checkpoint: 'first.quire' });
      expect(await prompt).toBe(false);
      expect(state().pendingReplace?.restoringCheckpoint).toBe(!canSave);
      expect(await state().confirmPendingReplace('save')).toBe(canSave);
      expect(save).toHaveBeenCalledTimes(canSave ? 1 : 0);
      if (!canSave) {
        expect(await state().confirmPendingReplace('discard')).toBe(true);
      }
      expect(client.openFromBookshelf).toHaveBeenLastCalledWith(target, 'first.quire', undefined);
    } finally {
      handle.dispose();
    }
  });

  it('retains native recovery when the tab exits before a checkpoint is acknowledged', async () => {
    vi.useFakeTimers();
    const { client, handle, state, browserDraftStore } = transactionStore('local_native', {
      saveToBookshelf: createShelfClient().saveToBookshelf,
    });
    const hold = holdFirstReply(client, 'saveToBookshelf', () => true);
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      await state().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      const id = state().activeShelfDocId!;
      const recovery = await browserDraftStore.read(id);
      expect(recovery.kind).toBe('ok');
      state().requestCloseProject();
      const leaving = state().confirmPendingReplace('save');
      await hold.entered;
      handle.dispose();
      hold.release();
      expect(await leaving).toBe(false);
      expect(await browserDraftStore.read(id)).toEqual(recovery);
      expect(client.closeProject).not.toHaveBeenCalled();
    } finally {
      hold.release();
      vi.useRealTimers();
    }
  });

  it.each(['Home', 'Open'] as const)('%s waits for one acknowledged project save, including the focused draft', async (leave) => {
    const { client, handle, state, triggerDownload } = transactionStore('local_native', {
      saveToBookshelf: createShelfClient().saveToBookshelf,
    });
    const save = vi.spyOn(client, 'saveToBookshelf');
    const hold = holdFirstReply(client, 'editBlock', () => true);
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      await state().selectNode(1, true);
      state().setCanvasView('edit');
      state().setTextDraft('1:0', 'Revised');
      const gen = state().projectGen;
      const saving = state().saveProject('1:0');
      await hold.entered;
      const leaving = leave === 'Home'
        ? state().requestCloseProject()
        : state().importManuscript(makeFile('next.epub', EPUB_BYTES));
      expect(await state().saveProject('1:0')).toBe(false);
      expect(handle.hasPendingPatches()).toBe(true);
      expect(state().projectGen).toBe(gen);
      expect(save).not.toHaveBeenCalled();
      hold.release();
      expect(await saving).toBe(true);
      await leaving;
      await settle();
      expect(state().projectGen).not.toBe(gen);
      expect(state().pendingReplace).toBeNull();
      expect(save).toHaveBeenCalledTimes(1);
      expect(triggerDownload).not.toHaveBeenCalled();
    } finally {
      hold.release();
      handle.dispose();
    }
  });

  it.each(['retained', 'retyped', 'another chapter', 'discarded'])('cannot acknowledge a %s draft after a delayed paragraph reply', async (change) => {
    const { client, handle, state } = transactionStore('local_native', {
      saveToBookshelf: createShelfClient().saveToBookshelf,
    });
    const save = vi.spyOn(client, 'saveToBookshelf');
    const hold = holdFirstReply(client, 'editBlock', () => true);
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      await state().selectNode(1, true);
      state().setCanvasView('edit');
      state().setTextDraft('1:0', 'First');
      if (change === 'another chapter') state().setTextDraft('2:0', 'Second');
      const saving = state().saveProject('1:0');
      await hold.entered;
      if (change === 'retyped') state().setTextDraft('1:0', 'First');
      if (change === 'retained') state().setTextDraft('1:0', 'More edits');
      if (change === 'discarded') state().setTextDraft('1:0', null);
      const key = change === 'another chapter' ? '2:0' : '1:0';
      const draft = state().textDrafts[key];
      hold.release();
      expect(await saving).toBe(false);
      expect(state().textDrafts[key]).toBe(draft);
      expect(state().hasUnsavedChanges).toBe(true);
      expect(save).not.toHaveBeenCalled();
      if (change === 'discarded') {
        expect(state().toasts.at(-1)?.message).toBe(defaultTranslator.t('toast.saveSuperseded'));
      } else {
        expect(state().toasts.at(-1)?.action).toBeTruthy();
      }
    } finally {
      hold.release();
      handle.dispose();
    }
  });

  it.each(['Home', 'Open', 'background', 'Save'] as const)(
    '%s waits for a browser deletion before deciding whether to write the open book', async (action) => {
      vi.useFakeTimers();
      const bytes = new Uint8Array([2]);
      const { state, handle, browserDraftStore } = transactionStore('browser_wasm', {
        exportProjectArchive: async () => bytes,
      });
      const hold = holdFirstReply(browserDraftStore, 'delete', () => true);
      try {
        await state().connectClient();
        await state().openFromBookshelf('book');
        await state().updateTypography({ font_size_pt: 14 }, false);
        const deleting = state().deleteFromBookshelf('book');
        await hold.entered;
        await settle();
        expect((await browserDraftStore.read('book')).kind).toBe('missing');
        const gen = state().projectGen;
        const next = action === 'Home' ? state().requestCloseProject()
          : action === 'Open' ? state().importManuscript(makeFile('next.epub', EPUB_BYTES))
          : action === 'Save' ? state().saveProject()
          : handle.flushBrowserSave();
        await settle();
        expect((await browserDraftStore.read('book')).kind).toBe('missing');
        hold.release();
        expect(await deleting).toBe(true);
        const result = await next;
        await settle();
        expect(state().projectGen).toBe(gen);
        if (action === 'Save') {
          expect(result).toBe(true);
          expect(await browserDraftStore.read('book')).toMatchObject({ bytes });
          expect(state().hasUnsavedChanges).toBe(false);
        } else {
          expect((await browserDraftStore.read('book')).kind).toBe('missing');
          expect(state().browserSave).toBe('deleted');
          if (action !== 'background') expect(state().pendingReplace?.browserReason).toBe('deleted');
        }
      } finally {
        hold.release();
        handle.dispose();
        vi.useRealTimers();
      }
    },
  );

  for (const leave of ['Home', 'Open', 'background'] as const) {
    it.each(['saved', 'later edit', 'refused', 'lost reply'] as const)(
      `browser ${leave} waits for Save and checks the latest working copy (%s)`, async (outcome) => {
        vi.useFakeTimers();
        let bytes = new Uint8Array([2]);
        const { client, handle, state, browserDraftStore } = transactionStore('browser_wasm', {
          exportProjectArchive: async () => bytes,
        });
        const hold = holdFirstReply(client, 'exportProjectArchive', () => true);
        try {
          await state().connectClient();
          await state().openFromBookshelf('book');
          await state().updateTypography({ font_size_pt: 14 }, false);
          const gen = state().projectGen;
          const write = browserDraftStore.save;
          const writes = vi.spyOn(browserDraftStore, 'save');
          const failed = outcome === 'refused' || outcome === 'lost reply';
          if (failed) writes.mockImplementationOnce(async (...args) => {
            if (outcome === 'lost reply') await write(...args);
            return { kind: 'error', error: new Error('Storage did not confirm') };
          });
          const saving = state().saveProject();
          await hold.entered;
          if (outcome === 'later edit') {
            await state().updateTypography({ font_size_pt: 15 }, false);
            bytes = new Uint8Array([3]);
          }
          const leaving = leave === 'Home' ? state().requestCloseProject()
            : leave === 'Open' ? state().importManuscript(makeFile('next.epub', EPUB_BYTES))
            : handle.flushBrowserSave();
          hold.release();
          expect(await saving).toBe(outcome === 'saved');
          const result = await leaving;
          if (leave === 'background') expect(result).toBe(!failed);
          await settle();
          expect(writes).toHaveBeenCalledTimes(1);
          expect(await browserDraftStore.read('book')).toMatchObject({
            bytes: outcome === 'refused' ? new Uint8Array([1]) : bytes,
          });
          const stay = failed || leave === 'background';
          expect(state().projectGen === gen).toBe(stay);
          expect(state().pendingReplace?.browserReason).toBe(failed && leave !== 'background' ? 'storage' : undefined);
          if (stay) expect(state().browserSave).toBe(failed ? 'failed' : 'saved');
        } finally {
          hold.release();
          handle.dispose();
          vi.useRealTimers();
        }
      },
    );
  }

  it.each(['typing', 'another draft'])('background Save stores just the applied paragraph while %s remains', async (change) => {
    vi.useFakeTimers();
    const bytes = new Uint8Array([2]);
    const { client, handle, state, browserDraftStore } = transactionStore('browser_wasm', {
      exportProjectArchive: async () => bytes,
    });
    const hold = holdFirstReply(client, 'editBlock', () => true);
    try {
      await state().connectClient();
      await state().openFromBookshelf('book');
      await state().selectNode(1, true);
      state().setCanvasView('edit');
      state().setTextDraft('1:0', 'Submitted');
      const saving = state().saveProject('1:0');
      await hold.entered;
      const key = change === 'typing' ? '1:0' : '2:0';
      state().setTextDraft(key, 'Not submitted');
      const flush = handle.flushBrowserSave();
      hold.release();
      expect(await saving).toBe(false);
      expect(await flush).toBe(true);
      expect(await browserDraftStore.read('book')).toMatchObject({ bytes });
      expect(state().textDrafts[key].value).toBe('Not submitted');
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      hold.release();
      handle.dispose();
      vi.useRealTimers();
    }
  });

  for (const leave of ['close', 'replace'] as const) {
    const requestExit = async (state: () => StudioStore) => {
      if (leave === 'close') state().requestCloseProject();
      else await state().importManuscript(makeFile('next.epub', EPUB_BYTES));
      await settle();
      expect(state().pendingReplace?.kind).toBe(leave);
      return state().pendingReplace;
    };

    it.each([
      ['saveToBookshelf', 'undo'],
      ['saveToBookshelf', 'cancel'],
      ['saveToBookshelf', 'draft'],
      ['delete', 'edit'],
      ['listBookshelf', 'draft'],
    ])(`${leave} refuses a delayed %s reply after a later %s`, async (phase, change) => {
      const { client, handle, state, browserDraftStore } = transactionStore('local_native', {
        saveToBookshelf: createShelfClient().saveToBookshelf,
      });
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
        await state().updateTypography({ font_size_pt: 14 }, false);
        const gen = state().projectGen;
        const prompt = await requestExit(state);
        const hold = holdFirstReply(phase === 'delete' ? browserDraftStore : client, phase, () => true);
        const saving = state().confirmPendingReplace('save');
        try {
          await hold.entered;
          expect(await state().confirmPendingReplace('discard')).toBe(false);
          expect(await state().confirmPendingReplace('save')).toBe(false);
          if (change === 'undo') await state().undo();
          if (change === 'cancel') state().cancelPendingReplace();
          if (change === 'draft') state().setTextDraft('1:0', 'Later draft');
          if (change === 'edit') await state().updateTypography({ font_size_pt: 15 }, false);
        } finally {
          hold.release();
        }
        expect(await saving).toBe(false);
        expect(state().projectGen).toBe(gen);
        expect(state().pendingReplace).toBe(change === 'cancel' ? null : prompt);
        if (change !== 'cancel') expect(state().hasUnsavedChanges).toBe(true);
        if (change === 'draft') {
          expect(state().textDrafts['1:0'].value).toBe('Later draft');
          state().setTextDraft('1:0', null);
          expect(state().hasUnsavedChanges).toBe(false);
        }
      } finally {
        handle.dispose();
      }
    });

    it.each(['network_error', 'bookshelf_changed'])(`${leave} preserves recovery until a confirmed retry after %s`, async (code) => {
      vi.useFakeTimers();
      const entry = await createShelfClient().saveToBookshelf!();
      let checkpoints = 0;
      const save = vi.fn(async () => { checkpoints += 1; return entry; });
      save.mockImplementationOnce(async () => {
        if (code === 'network_error') checkpoints += 1;
        throw new QuireError('Could not confirm the save', code);
      });
      const { handle, state, browserDraftStore } = transactionStore('local_native', { saveToBookshelf: save });
      try {
        await state().connectClient();
        await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
        await state().updateTypography({ font_size_pt: 14 }, false);
        const id = state().activeShelfDocId!;
        await vi.advanceTimersByTimeAsync(1400);
        const recovery = await browserDraftStore.read(id);
        expect(recovery.kind).toBe('ok');
        const gen = state().projectGen;
        const prompt = await requestExit(state);
        expect(await state().confirmPendingReplace('save')).toBe(false);
        expect(state().projectGen).toBe(gen);
        expect(state().pendingReplace).toBe(prompt);
        expect(state().hasUnsavedChanges).toBe(true);
        expect(await browserDraftStore.read(id)).toEqual(recovery);
        expect(save).toHaveBeenCalledTimes(1);
        expect(checkpoints).toBe(code === 'network_error' ? 1 : 0);
        expect(await state().confirmPendingReplace('save')).toBe(true);
        expect(state().projectGen).not.toBe(gen);
        expect(state().pendingReplace).toBeNull();
        expect((await browserDraftStore.read(id)).kind).toBe('missing');
      } finally {
        handle.dispose();
        vi.useRealTimers();
      }
    });

    it.each(['lost reply', 'new edit', 'new draft'])(`${leave} rechecks browser storage after a committed write with a %s`, async (change) => {
      const updated = new Uint8Array([2]);
      const { handle, state, browserDraftStore } = transactionStore('browser_wasm', {
        exportProjectArchive: async () => updated,
      });
      const write = browserDraftStore.save;
      const rejected = { kind: 'error', error: new Error('Storage unavailable') } as const;
      try {
        await state().connectClient();
        await state().openFromBookshelf('book');
        await state().updateTypography({ font_size_pt: 14 }, false);
        vi.spyOn(browserDraftStore, 'save').mockResolvedValueOnce(rejected).mockImplementationOnce(async (...args) => {
          const result = await write(...args);
          return change === 'lost reply' ? rejected : result;
        });
        const prompt = await requestExit(state);
        expect(prompt?.browserReason).toBe('storage');
        const hold = holdFirstReply(browserDraftStore, 'save', () => true);
        const saving = state().confirmPendingReplace('save');
        try {
          await hold.entered;
          await settle();
          expect(await browserDraftStore.read('book')).toMatchObject({ bytes: updated });
          if (change === 'new edit') await state().updateTypography({ font_size_pt: 15 }, false);
          if (change === 'new draft') state().setTextDraft('1:0', 'Later');
        } finally {
          hold.release();
        }
        expect(await saving).toBe(false);
        expect(state().pendingReplace).toBe(prompt);
        expect(state().activeShelfDocId).toBe('book');
        expect(state().hasUnsavedChanges).toBe(true);
        if (change === 'new draft') state().setTextDraft('1:0', null);
        expect(await state().confirmPendingReplace('save')).toBe(true);
        expect(state().activeShelfDocId).not.toBe('book');
        expect(state().pendingReplace).toBeNull();
      } finally {
        handle.dispose();
      }
    });
  }

  it.each(['saveToBookshelf', 'delete'])('keeps a later undo dirty across native %s', async (key) => {
    const { client, handle, state, browserDraftStore } = transactionStore('local_native', {
      saveToBookshelf: async () => ({
        project_id: 'book', title: 'Book', authors: [], volume_count: 1, total_words: 12,
        archive_bytes: 128, saved_at_unix: 1, checkpoints: [],
      }),
    });
    const hold = holdFirstReply(key === 'delete' ? browserDraftStore : client, key, () => true);
    try {
      await state().connectClient();
      await state().importManuscript(makeFile('book.epub', EPUB_BYTES));
      await state().updateTypography({ font_size_pt: 14 }, false);
      const saving = state().saveToBookshelf();
      await hold.entered;
      await state().undo();
      expect(state().structure?.undo_depth).toBe(0);
      hold.release();
      expect(await saving).toBe(false);
      expect(state().hasUnsavedChanges).toBe(true);
      state().requestCloseProject();
      expect(state().pendingReplace?.kind).toBe('close');
    } finally {
      hold.release();
      handle.dispose();
    }
  });

  for (const leave of ['Home', 'Open'] as const) {
    it.each([
      ['setTypography', 'editBlock'],
      ['setTypography', 'updateNode'],
      ['exportProjectArchive', 'editBlock'],
      ['exportProjectArchive', 'updateNode'],
    ])(`saves a change during %s followed by %s before ${leave}`, async (first, second) => {
      let bytes = new Uint8Array([2]);
      const { client, handle, state, browserDraftStore } = transactionStore('browser_wasm', {
        exportProjectArchive: async () => bytes,
      });
      const early = holdFirstReply(client, first, () => true);
      const late = holdFirstReply(client, second, () => true);
      try {
        await state().connectClient();
        await state().openFromBookshelf('book');
        const patching = state().updateTypography({ font_size_pt: 16 }, false);
        const leaving = leave === 'Home'
          ? state().requestCloseProject()
          : state().importManuscript(makeFile('next.epub', EPUB_BYTES));
        await early.entered;
        const editing = second === 'editBlock'
          ? state().editBlock(1, 0, { align: 'right' })
          : state().updateNode(1, 'Revised');
        await late.entered;
        early.release();
        await settle();
        expect(state().activeShelfDocId).toBe('book');
        bytes = new Uint8Array([3]);
        late.release();
        await Promise.all([patching, editing, leaving]);
        await settle();
        expect(state().activeShelfDocId).not.toBe('book');
        expect(state().pendingReplace).toBeNull();
        expect(await browserDraftStore.read('book')).toMatchObject({ bytes });
      } finally {
        early.release();
        late.release();
        handle.dispose();
      }
    });
  }

  type Hold = ReturnType<typeof holdFirstReply>;
  type Pick = (s: StudioStore, nodeId: number) => Promise<unknown>;

  const PICKS: Array<[string, Pick]> = [
    ['a tree click', (s, nodeId) => s.selectNode(nodeId)],
    ['a Find result', (s, nodeId) => s.jumpToBlock(nodeId, 0)],
  ];

  /**
   * While `hold` keeps a reply of `work` back, the user picks `nodeId`. Once the reply lands, the
   * chapter, the preview and its page are what the pick left, and Text opens on the pick.
   */
  async function expectPickSurvives(
    store: ReturnType<typeof createStudioStore>['store'],
    hold: Hold,
    work: Promise<unknown>,
    pick: Pick,
    nodeId: number,
    shownBeforePick: number,
  ) {
    await hold.entered;
    expect(store.getState().structure).not.toBeNull();
    expect(store.getState().selectedNodeId).toBe(shownBeforePick);
    await pick(store.getState(), nodeId);
    const picked = store.getState();
    expect(picked.activeChapter?.node_id).toBe(nodeId);
    const shown = (s: StudioStore) => ({
      selected: s.selectedNodeId,
      chapter: s.activeChapter?.node_id ?? null,
      preview: s.chapterPreview?.node_id ?? null,
      previewPage: s.previewSpreadPage,
    });
    const afterPick = shown(picked);
    hold.release();
    await work;
    expect(shown(store.getState())).toEqual(afterPick);
    store.getState().switchCanvasView('edit');
    await settle();
    expect(store.getState().activeChapter?.node_id).toBe(nodeId);
  }

  interface OpenPath {
    name: string;
    shelf: 'browser' | 'browser_with_drafts' | 'native';
    startsDraft: boolean;
    open: (s: StudioStore) => Promise<unknown>;
  }

  const OPEN_PATHS: OpenPath[] = [
    {
      name: 'an EPUB import',
      shelf: 'browser',
      startsDraft: false,
      open: (s) => s.importManuscript(makeFile('book.epub', EPUB_BYTES)),
    },
    {
      name: 'a combined import',
      shelf: 'browser',
      startsDraft: false,
      open: (s) =>
        s.importManuscripts([makeFile('a.epub', EPUB_BYTES), makeFile('b.epub', EPUB_BYTES)]),
    },
    {
      name: 'a .quire archive',
      shelf: 'browser',
      startsDraft: false,
      open: (s) => s.loadArchive(makeFile('book.quire', [1, 2, 3])),
    },
    {
      name: 'an import that starts a browser draft',
      shelf: 'browser_with_drafts',
      startsDraft: true,
      open: (s) => s.importManuscript(makeFile('book.epub', EPUB_BYTES)),
    },
    {
      name: 'a restored browser draft',
      shelf: 'browser_with_drafts',
      startsDraft: false,
      open: (s) => s.restoreDraft('doc-saved'),
    },
    {
      name: 'a Local Native bookshelf book',
      shelf: 'native',
      startsDraft: true,
      open: (s) => s.openFromBookshelf('shelf-book'),
    },
  ];

  it.each(OPEN_PATHS)('retires both editor and engine when the reply for $name is lost', async (path) => {
    vi.useFakeTimers();
    const native = path.shelf === 'native';
    const mode = native ? 'local_native' : 'browser_wasm';
    const before = new Uint8Array([1]);
    const incoming = new Uint8Array([2]);
    let bytes = before;
    const { client, handle, state, browserDraftStore } = transactionStore(mode, {
      exportProjectArchive: async () => bytes,
    });
    try {
      await browserDraftStore.save('doc-saved', 'Incoming', incoming);
      await state().connectClient();
      await state().importManuscript(makeFile('previous.epub', EPUB_BYTES));
      await vi.advanceTimersByTimeAsync(1400);
      const previous = state().activeShelfDocId!;
      const generation = state().projectGen;
      const lost = vi.fn(async () => {
        bytes = incoming;
        throw new QuireError('Lost reply', native ? 'network_error' : 'internal');
      });
      Object.assign(client, {
        importManuscript: lost, importManuscripts: lost, loadProjectArchive: lost, openFromBookshelf: lost,
      });
      await path.open(state());
      expect(lost).toHaveBeenCalledOnce();
      expect(client.closeProject).toHaveBeenCalledOnce();
      expect(state()).toMatchObject({
        projectGen: generation + 1, structure: null, volumeSettings: null, activeShelfDocId: null,
        activeChapter: null, chapterPreview: null, openingProject: false, lastError: 'Lost reply',
      });
      expect(browserDraftStore.getActiveDocId()).toBeNull();
      if (native) expect(state().recoveredDraft?.id).toBe(previous);
      await vi.advanceTimersByTimeAsync(1400);
      expect(await browserDraftStore.read(previous)).toMatchObject({ bytes: before });
      expect(await browserDraftStore.read('doc-saved')).toMatchObject({ bytes: incoming });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it.each([
    new BeforeCommandError(new QuireError('Upload failed', 'network_error')),
    new QuireError('Invalid file', 'invalid_input'),
  ])('keeps the editor and draft when the engine could not replace the book ($code)', async (error) => {
    const { client, handle, state } = transactionStore('local_native');
    try {
      await state().connectClient();
      const book = makeFile('book.epub', EPUB_BYTES);
      await state().importManuscript(book);
      state().setTextDraft('1:0', 'Editing');
      const previous = state();
      vi.mocked(client.importManuscript).mockRejectedValueOnce(error);
      await state().importManuscript(book);
      await state().confirmPendingReplace('discard');
      expect(state().structure).toBe(previous.structure);
      expect(state().activeShelfDocId).toBe(previous.activeShelfDocId);
      expect(state().textDrafts).toBe(previous.textDrafts);
      expect(client.closeProject).not.toHaveBeenCalled();
    } finally {
      handle.dispose();
    }
  });

  it.each([
    'getVolumeSettings', 'inspectImages', 'listLocalAssets', 'readChapter', 'previewChapterSvg',
  ] as const)('retries a lost %s read without replaying the accepted import', async (key) => {
    const { client, handle, state } = transactionStore('browser_wasm');
    try {
      await state().connectClient();
      const read = vi.mocked(client[key]);
      read.mockClear().mockRejectedValueOnce(new QuireError('Timeout', 'request_timeout'));
      expect(await state().importManuscript(makeFile('next.epub', EPUB_BYTES))).toBe(true);
      expect(read).toHaveBeenCalledTimes(2);
      expect(client.importManuscript).toHaveBeenCalledOnce();
      expect(client.closeProject).not.toHaveBeenCalled();
      expect(state().volumeSettings).not.toBeNull();
      expect(state().activeChapter).not.toBeNull();
      expect(state().chapterPreview).not.toBeNull();
    } finally {
      handle.dispose();
    }
  });

  const LOAD_STEPS: Array<[string, string, (args: unknown[]) => boolean]> = [
    ['the settings read', 'getVolumeSettings', () => true],
    ['the image scan', 'inspectImages', () => true],
    ['the asset list', 'listLocalAssets', () => true],
    ["the first chapter's text", 'readChapter', (args) => args[0] === 1],
    ["the first chapter's preview", 'previewChapterSvg', (args) => args[1] === 1],
  ];

  it.each(LOAD_STEPS)('honors Home during %s without changing the reopened book', async (_, key, matches) => {
    const client = createMockClient();
    client.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-saved', 'Saved Book', new Uint8Array([7, 7]), 123);
    const handle = createStudioStore({
      createClient: async () => client, browserDraftStore, localStorage: null, sessionStorage: null,
    });
    const state = handle.store.getState;
    try {
      await state().connectClient();
      const hold = holdFirstReply(client, key, matches);
      const opening = state().openFromBookshelf('doc-saved');
      await hold.entered;
      expect(state().structure).not.toBeNull();
      state().requestCloseProject();
      hold.release();
      await opening;
      await settle();
      expect(state().pendingReplace).toBeNull();
      expect(state().structure).toBeNull();
      expect(state().bookshelf).toMatchObject([{ id: 'doc-saved', savedAtUnix: 123 }]);
      expect(await browserDraftStore.read('doc-saved')).toMatchObject({ bytes: new Uint8Array([7, 7]) });
    } finally {
      handle.dispose();
    }
  });

  it.each(LOAD_STEPS)('keeps a new Combine batch opened while %s is pending', async (_, key, matches) => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
    });
    const { store } = handle;
    try {
      await store.getState().connectClient();
      const hold = holdFirstReply(client, key, matches);
      const first = [makeFile('a.epub', EPUB_BYTES), makeFile('b.epub', EPUB_BYTES)];
      const next = [makeFile('c.epub', EPUB_BYTES), makeFile('d.epub', EPUB_BYTES)];
      store.getState().openCombineImport(first);
      const importing = store.getState().importManuscripts(first);
      await hold.entered;
      expect(store.getState().pendingCombineFiles).toBeNull();
      store.getState().openCombineImport(next);
      const batch = store.getState().pendingCombineFiles;
      hold.release();
      expect(await importing).toBe(true);
      expect(store.getState().pendingCombineFiles).toBe(batch);
    } finally {
      handle.dispose();
    }
  });

  const openCases = OPEN_PATHS.flatMap((path) =>
    [
      ...(path.startsDraft ? [['the new draft', 'startNewDoc', () => true] as const] : []),
      ...LOAD_STEPS,
    ].flatMap(([stepName, key, matches]) =>
      PICKS.map(([pickName, pick]) => ({ path, stepName, key, matches, pickName, pick })),
    ),
  );

  it.each(openCases)(
    '$path.name: $pickName made while $stepName is pending keeps its chapter',
    async ({ path, key, matches, pick }) => {
      const client = createMockClient(
        path.shelf === 'native'
          ? {
              listBookshelf: vi.fn(async () => []),
              openFromBookshelf: vi.fn(async () => makeEpubReport()),
            }
          : undefined,
      );
      client.info.capabilities.bookshelf = path.shelf === 'native';
      client.info.capabilities.draftRecovery = path.shelf !== 'browser';
      const { browser, browserDraftStore } = browserStorage();
      if (path.name === 'a restored browser draft') {
        browser.idb.seedEntry('doc-saved', 'Saved Book', new Uint8Array([7, 7]));
      }
      const handle = createStudioStore({
        createClient: async () => client,
        browserDraftStore,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      try {
        const { store } = handle;
        await store.getState().connectClient();
        const hold = holdFirstReply(key === 'startNewDoc' ? browserDraftStore : client, key, matches);
        const opening = path.open(store.getState());
        await expectPickSurvives(store, hold, opening, pick, 2, 1);
        expect(await opening).not.toBe(false);
      } finally {
        handle.dispose();
      }
    },
  );

  /** Book 1 holds chapter 1; book 2 holds chapters 2 and 3. */
  function twoBookReport(): StructureReport {
    const base = makeEpubReport();
    return makeEpubReport({
      total_nodes: 3,
      chapter_count: 3,
      tree: [...base.tree, { ...base.tree[1], id: 3, title: 'Chapter 3' }],
      volumes: [
        { ...base.volumes[0], first_node: 1, last_node: 1, node_ids: [1] },
        {
          ...base.volumes[0],
          volume_id: 2,
          title: 'Book Two',
          first_node: 2,
          last_node: 3,
          node_ids: [2, 3],
        },
      ],
    });
  }

  const SWITCH_STEPS: Array<[string, string, (args: unknown[]) => boolean]> = [
    ['the settings read', 'getVolumeSettings', (args) => args[0] === 2],
    ['the image scan', 'inspectImages', (args) => args[0] === 2],
    ["the first chapter's text", 'readChapter', (args) => args[0] === 2],
    ["the first chapter's preview", 'previewChapterSvg', (args) => args[0] === 2 && args[1] === 2],
  ];

  const switchCases = [
    ...SWITCH_STEPS.map(([stepName, key, matches]) => ({
      name: 'a switch to another book',
      stepName,
      key,
      matches,
      compiledOnBookTwo: false,
    })),
    {
      name: 'a click on the open, typeset book',
      stepName: "the first chapter's text",
      key: 'readChapter',
      matches: (args: unknown[]) => args[0] === 2,
      compiledOnBookTwo: true,
    },
  ].flatMap((c) => PICKS.map(([pickName, pick]) => ({ ...c, pickName, pick })));

  it.each(switchCases)(
    '$name: $pickName made while $stepName is pending keeps its chapter',
    async ({ key, matches, compiledOnBookTwo, pick }) => {
      const client = createMockClient({ importManuscript: vi.fn(async () => twoBookReport()) });
      const handle = createStudioStore({
        createClient: async () => client,
        localStorage: null,
        sessionStorage: null,
        triggerDownload: vi.fn(),
      });
      try {
        const { store } = handle;
        await store.getState().connectClient();
        await store.getState().importManuscript(makeFile('two.epub', EPUB_BYTES));
        if (compiledOnBookTwo) {
          await store.getState().selectVolume(2);
          await store.getState().compileActiveVolume();
          expect(store.getState().compiledPdfBytes).not.toBeNull();
        }
        const hold = holdFirstReply(client, key, matches);
        const switching = store.getState().selectVolume(2);
        await expectPickSurvives(store, hold, switching, pick, 3, 2);
        expect(store.getState().activeVolumeId).toBe(2);
      } finally {
        handle.dispose();
      }
    },
  );
});

describe('createStudioStore (boot concurrency & PDF fetch elision)', () => {
  it('overlaps post-init boot fetches, skips default balanced memory sync, and skips reading PDF download on PDF import', async () => {
    let releaseAssets!: () => void;
    let releaseShelf!: () => void;
    let releaseRecovery!: () => void;
    const defaultAssets = {
      fonts: [],
      initials: [],
      ornaments: [],
      pages: [],
      loaded_font_families: ['Liberation Serif'],
      quarantined_fonts: [],
    };
    const setMemoryProfile = vi.fn(async () => undefined);
    const listLocalAssets = vi
      .fn<QuireClient['listLocalAssets']>(async () => defaultAssets)
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            releaseAssets = () => resolve(defaultAssets);
          }),
      );
    const listBookshelf = vi
      .fn<NonNullable<QuireClient['listBookshelf']>>(async () => [])
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            releaseShelf = () => resolve([]);
          }),
      );
    const mockClient = createMockClient({
      info: {
        mode: 'local_native',
        version: '2026.12.01',
        capabilities: {
          bookshelf: true,
          localAssets: true,
          localMcp: true,
          customThemeCss: false,
          canShutdown: true,
          draftRecovery: true,
        },
      },
      setMemoryProfile,
      listLocalAssets,
      listBookshelf,
    });
    const { browserDraftStore } = browserStorage();
    const listDrafts = vi.spyOn(browserDraftStore, 'list').mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          releaseRecovery = () =>
            resolve({
              kind: 'ok',
              entries: [],
              usage: { count: 0, maxEntries: MAX_BROWSER_DRAFTS, totalBytes: 0 },
            });
        }),
    );

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const { store } = handle;
      const connecting = store.getState().connectClient();
      await Promise.resolve();
      await Promise.resolve();

      // All three post-init fetches are already in flight together before any resolves.
      expect(listLocalAssets).toHaveBeenCalledTimes(1);
      expect(listBookshelf).toHaveBeenCalledTimes(1);
      expect(listDrafts).toHaveBeenCalledTimes(1);
      expect(setMemoryProfile).not.toHaveBeenCalled();

      releaseAssets();
      releaseShelf();
      releaseRecovery();
      await connecting;
      expect(store.getState().ready).toBe(true);

      await store.getState().importPdf(makeFile('print.pdf', [0x25, 0x50, 0x44, 0x46]));
      expect(mockClient.compileBook).toHaveBeenCalledWith(1, { fetchPdf: false });
      expect(store.getState().compiledPdfBytes).toBeNull();
      expect(store.getState().imposedOutput).not.toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('updates browser bookshelf incrementally on autosave without rescanning IDB, and falls back to full list when shelfUsage is null', async () => {
    vi.useFakeTimers();
    let exportedBytes = new Uint8Array([1, 2, 3, 4]);
    const mockClient = createMockClient({
      exportProjectArchive: vi.fn(async () => exportedBytes),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-older', 'Older Book', new Uint8Array([9, 9]), 1_600_000_000);
    const listSpy = vi.spyOn(browserDraftStore, 'list');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      expect(listSpy).toHaveBeenCalledTimes(1);
      expect(state().shelfUsage).toEqual({
        count: 1,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: 2,
      });

      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const docId = state().activeShelfDocId!;
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      // Incremental upsert updated bookshelf and shelfUsage without calling list() again.
      expect(listSpy).toHaveBeenCalledTimes(1);
      expect(state().bookshelf.map((e) => e.id)).toEqual([docId, 'doc-older']);
      expect(state().shelfUsage).toEqual({
        count: 2,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: 6,
      });

      // Subsequent edit autosave replaces the same entry in place and updates totalBytes.
      exportedBytes = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
      await state().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(listSpy).toHaveBeenCalledTimes(1);
      expect(state().bookshelf.map((e) => e.id)).toEqual([docId, 'doc-older']);
      expect(state().shelfUsage).toEqual({
        count: 2,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: 10,
      });

      // If shelfUsage is null (e.g. boot outage), autosave falls back to refreshShelfState().
      handle.store.setState({ shelfUsage: null });
      await state().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      await settle();
      expect(listSpy).toHaveBeenCalledTimes(2);
      expect(state().shelfUsage).toEqual({
        count: 2,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: 10,
      });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('falls back to full shelf refresh when a concurrent refreshShelfState runs during autosave', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient({
      exportProjectArchive: vi.fn(async () => new Uint8Array([1, 2, 3, 4])),
    });
    mockClient.info.capabilities.draftRecovery = true;
    const { browser, browserDraftStore } = browserStorage();
    browser.idb.seedEntry('doc-older', 'Older Book', new Uint8Array([9, 9]), 1_600_000_000);

    let pauseSave = false;
    let releaseSave!: () => void;
    const origSave = browserDraftStore.save.bind(browserDraftStore);
    vi.spyOn(browserDraftStore, 'save').mockImplementation(async (...args) => {
      if (pauseSave) {
        pauseSave = false;
        await new Promise<void>((resolve) => {
          releaseSave = resolve;
        });
      }
      return origSave(...args);
    });
    const listSpy = vi.spyOn(browserDraftStore, 'list');

    const handle = createStudioStore({
      createClient: async () => mockClient,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      expect(listSpy).toHaveBeenCalledTimes(1);

      await state().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
      const docId = state().activeShelfDocId!;
      pauseSave = true;
      await vi.advanceTimersByTimeAsync(1400);
      await settle();

      // While autosave's browserDraftStore.save() is paused, delete doc-older from a peer tab and
      // run a concurrent refreshBookshelf() so rt.shelfRefreshSeq advances.
      await peerTab(browser, 'peer-delete').delete('doc-older');
      await state().refreshBookshelf();
      expect(state().bookshelf).toEqual([]);
      expect(listSpy).toHaveBeenCalledTimes(2);

      // Letting autosave finish must NOT apply a stale incremental patch over the refreshed shelf;
      // it falls through to refreshShelfState and reflects both the deletion and the saved doc.
      releaseSave();
      await settle();
      expect(listSpy).toHaveBeenCalledTimes(3);
      expect(state().bookshelf.map((e) => e.id)).toEqual([docId]);
      expect(state().shelfUsage).toEqual({
        count: 1,
        maxEntries: MAX_BROWSER_DRAFTS,
        totalBytes: 4,
      });
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('caps compiledByVol total cached PDF bytes per memory profile in cacheCompiledVolume and trims caches on memory profile downgrade', async () => {
    const mib = 1024 * 1024;
    const makeEntry = (sizeMib: number): CachedVolumeCompile => ({
      diagnostics: {
        total_pages: 10,
        blank_verso_pages: [],
        estimated_spine_mm: 1.0,
        chapters: [],
        short_trailing_pages: [],
        widows_and_orphans: [],
        image_warnings: [],
        signature_plan: BASE_SIGNATURE_PLAN,
        warnings: [],
        structured_warnings: [],
      },
      compiledPdfBytes: { byteLength: sizeMib * mib } as unknown as Uint8Array,
      activeSpreadPage: 1,
    });

    expect(COMPILED_PDF_CACHE_BYTE_CAP).toEqual({
      low_memory: 64 * mib,
      balanced: 192 * mib,
      fast: 384 * mib,
    });

    // Balanced (192 MiB): two 100 MiB volumes exceed budget, so oldest vol 1 is evicted while current vol 2 stays.
    const balancedCache = new Map<number, CachedVolumeCompile>();
    cacheCompiledVolume(balancedCache, 1, makeEntry(100), 'balanced', false);
    expect(Array.from(balancedCache.keys())).toEqual([1]);
    cacheCompiledVolume(balancedCache, 2, makeEntry(100), 'balanced', false);
    expect(Array.from(balancedCache.keys())).toEqual([2]);

    // Fast (384 MiB): three 100 MiB volumes fit; adding a fourth evicts oldest vol 1.
    const fastCache = new Map<number, CachedVolumeCompile>();
    cacheCompiledVolume(fastCache, 1, makeEntry(100), 'fast', false);
    cacheCompiledVolume(fastCache, 2, makeEntry(100), 'fast', false);
    cacheCompiledVolume(fastCache, 3, makeEntry(100), 'fast', false);
    expect(Array.from(fastCache.keys())).toEqual([1, 2, 3]);
    cacheCompiledVolume(fastCache, 4, makeEntry(100), 'fast', false);
    expect(Array.from(fastCache.keys())).toEqual([2, 3, 4]);

    // Downgrading from fast -> balanced trims oldest non-active volumes down to 192 MiB while keeping active vol 4.
    trimCompiledVolumeCache(fastCache, 'balanced', 4);
    expect(Array.from(fastCache.keys())).toEqual([4]);

    // A single volume larger than the cap evicts all older entries while retaining the active volume.
    cacheCompiledVolume(fastCache, 5, makeEntry(400), 'fast', false);
    expect(Array.from(fastCache.keys())).toEqual([5]);

    // End-to-end store check: compiling vol 1, switching to vol 2, compiling vol 2, then switching
    // to low_memory immediately releases vol 1 from compiledByVol so switching back does not reuse it.
    const baseReport = makeEpubReport();
    const baseVol = baseReport.volumes[0]!;
    const twoVolReport: StructureReport = {
      ...baseReport,
      volumes: [
        {
          ...baseVol,
          volume_id: 1,
          title: 'Vol 1',
          chapter_count: 1,
          word_count: 100,
          estimated_pages: 4,
          first_node: 1,
          node_ids: [1],
        },
        {
          ...baseVol,
          volume_id: 2,
          title: 'Vol 2',
          chapter_count: 1,
          word_count: 100,
          estimated_pages: 4,
          first_node: 2,
          node_ids: [2],
        },
      ],
    };
    const mockClient = createMockClient({
      importManuscript: vi.fn(async () => twoVolReport),
      getVolumeSettings: vi.fn(async (volId: number) => ({
        ...makeTestVolumeSettings(),
        volume_id: volId,
        compiled_signature_plan: BASE_SIGNATURE_PLAN,
      })),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();
      await state().importManuscript(makeFile('two-vols.epub', [0x50, 0x4b, 0x03, 0x04]));

      await state().compileActiveVolume();
      expect(state().diagnostics).not.toBeNull();
      await state().selectVolume(2);
      await state().compileActiveVolume();
      expect(state().activeVolumeId).toBe(2);
      expect(state().diagnostics).not.toBeNull();

      // Switching to low_memory clears cached non-active volumes immediately while keeping active vol 2 live.
      state().setMemoryProfile('low_memory');
      expect(state().diagnostics).not.toBeNull();

      // Even after switching back to balanced, vol 1 was evicted and is not restored from stale cache.
      state().setMemoryProfile('balanced');
      await state().selectVolume(1);
      expect(state().activeVolumeId).toBe(1);
      expect(state().diagnostics).toBeNull();
      expect(state().compiledPdfBytes).toBeNull();
    } finally {
      handle.dispose();
    }
  });

  it('preserves structured QuireError codes on initError so session_limit localizes cleanly', async () => {
    const err = new QuireError('HTTP 503: maximum active MCP sessions', 'session_limit');
    const handle = createStudioStore({
      createClient: async () => {
        throw err;
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      await handle.store.getState().connectClient();
      const stored = handle.store.getState().initError;
      expect(stored).toBe(err);
      expect(stored).toBeInstanceOf(QuireError);
      const human = humanizeError(stored, defaultTranslator.t);
      expect(human.localized).toBe(true);
      expect(human.message).toBe(defaultTranslator.t('errors.serverBusy'));
    } finally {
      handle.dispose();
    }
  });

  it('re-enables native crash-recovery drafts when Replace Source shrinks a 33 MiB book to a small manuscript', async () => {
    vi.useFakeTimers();
    const { browserDraftStore } = browserStorage('native-replace-recovery');
    const saveDraftSpy = vi.spyOn(browserDraftStore, 'save');
    const smallReport = makeEpubReport({ title: 'Compact Revision', asset_bytes: 0, state_version: 2 });
    const client = createShelfClient({
      importManuscript: vi.fn(async () => makeEpubReport({ title: 'Heavy Original', asset_bytes: 33 * 1024 * 1024, state_version: 1 })),
      applyReplaceManuscript: vi.fn(async () => smallReport),
      inspectStructure: vi.fn(async () => smallReport),
      exportProjectArchive: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x05, 0x06])),
    });
    client.info.capabilities.draftRecovery = true;
    const handle = createStudioStore({
      createClient: async () => client,
      browserDraftStore,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const state = () => handle.store.getState();
      await state().connectClient();

      // 1. Open a 33 MiB native manuscript -> crash-recovery IndexedDB autosave stays suppressed.
      const largeFile = makeFile('heavy.epub', [0x50, 0x4b, 0x03, 0x04]);
      Object.defineProperty(largeFile, 'size', { value: 33 * 1024 * 1024 });
      await state().importManuscript(largeFile);
      await vi.advanceTimersByTimeAsync(6000);
      expect(saveDraftSpy).not.toHaveBeenCalled();

      // 2. Replace manuscript in place with a small text revision -> openedSourceBytes resets
      //    and crash-recovery snapshots immediately resume.
      const res = await state().applyReplaceManuscript({
        stage_id: 'replace-1',
        expected_state_version: 1,
        source_digest: 'a'.repeat(64),
      });
      expect(res.ok).toBe(true);
      await vi.advanceTimersByTimeAsync(2000);
      expect(saveDraftSpy).toHaveBeenCalled();
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('re-enables native crash-recovery drafts after lost-reply Replace Source reconciliation and Undo', async () => {
    vi.useFakeTimers();
    try {
      // 1. Lost-reply Replace Source reconciling 33 MiB -> 0 B re-enables recovery drafts.
      for (const code of ['network_error', 'request_timeout', 'invalid_response', 'internal'] as const) {
        const { browserDraftStore } = browserStorage(`lost-replace-${code}`);
        const saveSpy = vi.spyOn(browserDraftStore, 'save');
        const smallReport = makeEpubReport({ title: 'Compact After Lost Reply', asset_bytes: 0, state_version: 2 });
        const client = createShelfClient({
          importManuscript: vi.fn(async () => makeEpubReport({ title: 'Heavy Original', asset_bytes: 33 * 1024 * 1024, state_version: 1 })),
          applyReplaceManuscript: vi.fn(async () => {
            throw new QuireError('Reply lost', code);
          }),
          inspectStructure: vi.fn(async () => smallReport),
          exportProjectArchive: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x05, 0x06])),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          const heavyFile = makeFile('heavy.epub', [0x50, 0x4b, 0x03, 0x04]);
          Object.defineProperty(heavyFile, 'size', { value: 33 * 1024 * 1024 });
          await state().importManuscript(heavyFile);
          await vi.advanceTimersByTimeAsync(6000);
          expect(saveSpy).not.toHaveBeenCalled();

          await state().applyReplaceManuscript({
            stage_id: 'replace-lost',
            expected_state_version: 1,
            source_digest: 'b'.repeat(64),
          });
          await vi.advanceTimersByTimeAsync(2000);
          expect(saveSpy, `recovery draft must resume after ${code} reconciliation`).toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 2. Replacing a small manuscript with a 67 MiB revision suppresses drafts (cancelling any
      //    armed pre-enlargement timer), and Undo immediately re-enables recovery drafts.
      for (const delayMs of [0, 700, 1399]) {
        const { browserDraftStore } = browserStorage(`enlarge-undo-${delayMs}`);
        const saveSpy = vi.spyOn(browserDraftStore, 'save');
        const smallInitial = makeEpubReport({ title: 'Small 2 MiB', asset_bytes: 2 * 1024 * 1024, state_version: 1, undo_depth: 0 });
        const enlarged = makeEpubReport({ title: 'Huge 67 MiB', asset_bytes: 67 * 1024 * 1024, state_version: 2, undo_depth: 1 });
        const undone = makeEpubReport({ title: 'Small 2 MiB', asset_bytes: 2 * 1024 * 1024, state_version: 3, undo_depth: 0 });
        let current = smallInitial;
        const client = createShelfClient({
          importManuscript: vi.fn(async () => {
            current = smallInitial;
            return current;
          }),
          applyReplaceManuscript: vi.fn(async () => {
            current = enlarged;
            return current;
          }),
          undo: vi.fn(async () => {
            current = undone;
            return {
              reverted_action: 'replace_manuscript_source',
              remaining_undo_depth: 0,
              redo_depth: 1,
              scope: { affects_text: true, node_ids: null },
              warnings: [],
              structured_warnings: [],
            };
          }),
          inspectStructure: vi.fn(async () => current),
          exportProjectArchive: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x05, 0x06])),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          const smallFile = makeFile('small.epub', [0x50, 0x4b, 0x03, 0x04]);
          Object.defineProperty(smallFile, 'size', { value: 2 * 1024 * 1024 });
          await state().importManuscript(smallFile);

          // Advance part of the 1,400 ms timer, then enlarge via Replace Source.
          await vi.advanceTimersByTimeAsync(delayMs);
          await state().applyReplaceManuscript({
            stage_id: 'replace-big',
            expected_state_version: 1,
            source_digest: 'c'.repeat(64),
          });
          await vi.advanceTimersByTimeAsync(6000);
          expect(
            saveSpy,
            `armed timer at delay=${delayMs}ms must be cancelled instead of exporting 67 MiB book`,
          ).not.toHaveBeenCalled();

          // Undo restores the 8 MiB book and immediately re-enables crash-recovery drafts.
          await state().undo();
          await vi.advanceTimersByTimeAsync(2000);
          expect(saveSpy, `undo after delay=${delayMs}ms must re-enable recovery`).toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it('preserves pending initial browser autosave when append or Replace Source is rejected or stale', async () => {
    vi.useFakeTimers();
    try {
      for (const profile of ['balanced', 'low_memory'] as const) {
        for (const op of ['append', 'replace', 'stale'] as const) {
          const { browserDraftStore } = browserStorage(`browser-fail-${profile}-${op}`);
          const saved = vi.spyOn(browserDraftStore, 'save');
          const fail = vi.fn(async () => {
            throw new QuireError('rejected', op === 'stale' ? 'stale_preview' : 'import_failed');
          });
          const client = createMockClient({
            appendManuscript: fail,
            applyReplaceManuscript: fail,
          });
          client.info.capabilities.draftRecovery = true;
          const handle = createStudioStore({
            createClient: async () => client,
            browserDraftStore,
            localStorage: null,
            sessionStorage: null,
            triggerDownload: vi.fn(),
          });
          try {
            const state = () => handle.store.getState();
            await state().connectClient();
            handle.store.setState({ memoryProfile: profile });
            await state().importManuscript(makeFile('ok.md', [66]));
            await vi.advanceTimersByTimeAsync(profile === 'low_memory' ? 1000 : 400);
            expect(state().browserSave).toBe('pending');
            expect(state().hasUnsavedChanges).toBe(false);

            if (op === 'append') {
              await state().appendManuscript(makeFile('bad.md', [99]));
            } else {
              await state().applyReplaceManuscript({
                stage_id: 's',
                expected_state_version: 0,
                source_digest: 'a'.repeat(64),
              });
            }
            expect(fail).toHaveBeenCalled();
            await vi.advanceTimersByTimeAsync(15000);
            expect(state().browserSave, `${profile}/${op} must finish initial autosave`).toBe('saved');
            expect(saved).toHaveBeenCalled();
          } finally {
            handle.dispose();
          }
        }
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it('never exports an enlarged native book while Undo or structure inspection is in flight or fails after append', async () => {
    vi.useFakeTimers();
    try {
      // 1. Undo restoring 34 / 67 / 101 MiB during an armed timer (delayed undo or delayed inspectStructure).
      for (const phase of ['undo', 'inspect'] as const) {
        for (const [delayMs, sizeMib] of [[0, 34], [700, 67], [1399, 101]] as const) {
          const { browserDraftStore } = browserStorage(`native-undo-${phase}-${delayMs}`);
          const saved = vi.spyOn(browserDraftStore, 'save');
          const orig = makeEpubReport({
            title: 'Big Original',
            asset_bytes: sizeMib * 1024 * 1024,
            state_version: 1,
            undo_depth: 0,
          });
          const small = makeEpubReport({
            title: 'Compact Revision',
            asset_bytes: 0,
            state_version: 2,
            undo_depth: 1,
          });
          let live = orig;
          let entered!: () => void;
          let release!: () => void;
          const inside = new Promise<void>((resolve) => { entered = resolve; });
          const hold = new Promise<void>((resolve) => { release = resolve; });
          const exported: string[] = [];
          const client = createShelfClient({
            importManuscript: async () => orig,
            applyReplaceManuscript: async () => {
              live = small;
              return small;
            },
            undo: async () => {
              live = { ...orig, state_version: 3 };
              if (phase === 'undo') {
                entered();
                await hold;
              }
              return {
                reverted_action: 'replace_manuscript_source',
                scope: { affects_text: true },
                remaining_undo_depth: 0,
                redo_depth: 1,
                warnings: [],
                structured_warnings: [],
              };
            },
            inspectStructure: async () => {
              if (phase === 'inspect' && live.state_version === 3) {
                entered();
                await hold;
              }
              return live;
            },
            exportProjectArchive: async () => {
              exported.push(live.title);
              return new Uint8Array([42]);
            },
          });
          client.info.capabilities.draftRecovery = true;
          const handle = createStudioStore({
            createClient: async () => client,
            browserDraftStore,
            localStorage: null,
            sessionStorage: null,
            triggerDownload: vi.fn(),
          });
          try {
            const state = () => handle.store.getState();
            await state().connectClient();
            await state().importManuscript(makeFile('heavy.epub', [66]));
            await state().applyReplaceManuscript({
              stage_id: 's',
              expected_state_version: 1,
              source_digest: 'a'.repeat(64),
            });
            await vi.advanceTimersByTimeAsync(delayMs);
            const pendingUndo = state().undo();
            await inside;
            // Advance past the 1,400 ms recovery debounce while undo/inspect is still paused.
            await vi.advanceTimersByTimeAsync(1500 - delayMs);
            release();
            await pendingUndo;
            await vi.advanceTimersByTimeAsync(6000);
            expect(exported, `phase=${phase} delay=${delayMs}ms must not export enlarged book`).toEqual([]);
            expect(saved).not.toHaveBeenCalled();
          } finally {
            handle.dispose();
          }
        }
      }

      // 2. Successful 67 MiB append followed by failed inspectStructure never exports under stale title.
      for (const code of ['network_error', 'request_timeout', 'internal'] as const) {
        const { browserDraftStore } = browserStorage(`native-append-stale-${code}`);
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'Original', asset_bytes: 0, state_version: 1, undo_depth: 0 });
        const big = makeEpubReport({
          title: 'After Append',
          asset_bytes: 67 * 1024 * 1024,
          state_version: 2,
          undo_depth: 1,
        });
        let live = orig;
        const exported: string[] = [];
        const client = createShelfClient({
          importManuscript: async () => orig,
          appendManuscript: async () => {
            live = big;
            return big;
          },
          inspectStructure: async () => {
            throw new QuireError('unavailable', code);
          },
          exportProjectArchive: async () => {
            exported.push(live.title);
            return new Uint8Array([42]);
          },
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('orig.epub', [66]));
          await vi.advanceTimersByTimeAsync(1500);
          exported.length = 0;
          saved.mockClear();

          await state().appendManuscript(makeFile('extra.epub', [88]));
          expect(live.title).toBe('After Append');
          await vi.advanceTimersByTimeAsync(6000);
          expect(exported, `append with failed inspect (${code}) must not export 67 MiB book`).toEqual([]);
          expect(saved).not.toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it('retains native crash recovery across overlapping rejected/read-only actions, below-threshold appends/shrinks, and recovered structure reads', async () => {
    vi.useFakeTimers();
    const MIB = 1024 * 1024;
    try {
      // 1. Overlapping rejected mutation or read-only Find dry run during an in-flight native
      //    recovery export retries once settled instead of silently stranding recovery.
      for (const kind of ['rejectedAppend', 'rejectedReplace', 'staleReplace', 'failedDelete', 'findDryRun'] as const) {
        const { browserDraftStore } = browserStorage(`native-overlap-${kind}`);
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'Book', asset_bytes: 0, state_version: 1, undo_depth: 0 });
        const edited = makeEpubReport({ title: 'Book', asset_bytes: 0, state_version: 2, undo_depth: 1 });
        let live = orig;
        let exports = 0;
        const slowReject = (code: 'import_failed' | 'stale_preview' = 'import_failed') => async () => {
          await new Promise((r) => setTimeout(r, 800));
          throw new QuireError('refused', code);
        };
        const client = createShelfClient({
          importManuscript: async () => orig,
          inspectStructure: async () => live,
          joinParagraph: async () => ({
            node_id: 1,
            block_index: 0,
            state_version: 2,
            total_blocks: 1,
            warnings: [],
            structured_warnings: [],
          }),
          appendManuscript: slowReject(),
          applyReplaceManuscript: slowReject(kind === 'staleReplace' ? 'stale_preview' : 'import_failed'),
          deleteBlock: slowReject(),
          replaceText: async () => {
            await new Promise((r) => setTimeout(r, 800));
            return {
              dry_run: true,
              matches: 0,
              replacements: 0,
              affected_nodes: [],
              by_node: [],
              samples: [],
              samples_total: 0,
              state_version: 2,
            };
          },
          exportProjectArchive: async () => {
            exports += 1;
            await new Promise((r) => setTimeout(r, 500));
            return new Uint8Array([1, 2, 3]);
          },
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('orig.epub', [1]));
          await vi.advanceTimersByTimeAsync(2500);
          saved.mockClear();
          live = edited;
          await state().joinParagraph(1, 1, 1);
          exports = 0;
          // Fire the 1,400 ms recovery debounce so exportProjectArchive is mid-flight.
          await vi.advanceTimersByTimeAsync(1450);
          expect(exports).toBe(1);
          const overlapping =
            kind === 'rejectedAppend'
              ? state().appendManuscript(makeFile('bad.epub', [2]))
              : kind === 'rejectedReplace' || kind === 'staleReplace'
                ? state().applyReplaceManuscript({
                    stage_id: 's',
                    expected_state_version: 2,
                    source_digest: 'a'.repeat(64),
                  })
                : kind === 'failedDelete'
                  ? state().deleteBlock(1, 0)
                  : state().replaceText({ find: 'a', replace: '', caseSensitive: false, includeTitles: false, dryRun: true });
          await vi.advanceTimersByTimeAsync(2500);
          await overlapping;
          await vi.advanceTimersByTimeAsync(10000);
          expect(saved, `${kind} overlapping native recovery export must still save`).toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 2. Appending or replacing assets below 4 MiB never double-counts bytes, and shrinking
      //    from 30 MiB to 3 MiB keeps recovery enabled.
      for (const [fromMib, toMib, mode] of [
        [0, 2.5, 'append'],
        [0, 3, 'append'],
        [1, 2.5, 'append'],
        [1.5, 3, 'append'],
        [0, 3, 'replace'],
        [30, 3, 'replace'],
      ] as const) {
        const { browserDraftStore } = browserStorage(`native-size-${mode}-${fromMib}-${toMib}`);
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'O', asset_bytes: fromMib * MIB, state_version: 1, undo_depth: 0 });
        const next = makeEpubReport({ title: 'O', asset_bytes: toMib * MIB, state_version: 2, undo_depth: 1 });
        let live = orig;
        const client = createShelfClient({
          importManuscript: async () => orig,
          appendManuscript: async () => (live = next),
          applyReplaceManuscript: async () => (live = next),
          inspectStructure: async () => live,
          exportProjectArchive: async () => new Uint8Array([7]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('o.epub', [1]));
          await vi.advanceTimersByTimeAsync(1500);
          expect(saved).toHaveBeenCalledTimes(fromMib < 4 ? 1 : 0);
          saved.mockClear();

          if (mode === 'append') {
            expect(await state().appendManuscript(makeFile('x.epub', [2]))).toBe(true);
          } else {
            const res = await state().applyReplaceManuscript({
              stage_id: 's',
              expected_state_version: 1,
              source_digest: 'b'.repeat(64),
            });
            expect(res.ok).toBe(true);
          }
          await vi.advanceTimersByTimeAsync(6000);
          expect(saved, `${mode} ${fromMib}->${toMib} MiB must keep native recovery enabled`).toHaveBeenCalledTimes(1);
        } finally {
          handle.dispose();
        }
      }

      // 3. When a failed post-append structure read later recovers, unsaved edits get a recovery draft.
      {
        const { browserDraftStore } = browserStorage('native-recover-after-inspect-fail');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'O', asset_bytes: 0, state_version: 1, undo_depth: 0 });
        const next = makeEpubReport({ title: 'O', asset_bytes: MIB, state_version: 2, undo_depth: 1 });
        let live = orig;
        let down = false;
        const client = createShelfClient({
          importManuscript: async () => orig,
          appendManuscript: async () => {
            down = true;
            return (live = next);
          },
          inspectStructure: async () => {
            if (down) throw new QuireError('down', 'internal');
            return live;
          },
          exportProjectArchive: async () => new Uint8Array([9]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('o.epub', [1]));
          await vi.advanceTimersByTimeAsync(1500);
          saved.mockClear();

          await state().appendManuscript(makeFile('x.epub', [2]));
          await vi.advanceTimersByTimeAsync(3000);
          expect(saved).not.toHaveBeenCalled();

          down = false;
          const compile = state().compileActiveVolume();
          await vi.advanceTimersByTimeAsync(10000);
          await compile;
          expect(state().structure?.state_version).toBe(2);
          expect(saved, 'recovered structure read must schedule deferred native recovery draft').toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 4. Overwriting 37 MiB embedded craft artwork with 3 MiB immediately schedules native
      //    recovery once the refreshed structure report arrives.
      {
        const { browserDraftStore } = browserStorage('native-craft-shrink-recovery');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const heavy = makeEpubReport({ title: 'Art Book', asset_bytes: 37 * MIB, state_version: 1 });
        const shrunk = makeEpubReport({ title: 'Art Book', asset_bytes: 3 * MIB, state_version: 2 });
        let live = heavy;
        const client = createShelfClient({
          importManuscript: async () => heavy,
          listLocalAssets: async () => ({
            library_revision: 'rev-1',
            fonts: [],
            initials: [],
            ornaments: [],
            pages: ['hero.png'],
            loaded_font_families: ['EB Garamond'],
            quarantined_fonts: [],
          }),
          registerCraftAsset: async () => {
            live = shrunk;
            return { asset_id: 'hero.png', project_changed: true };
          },
          inspectStructure: async () => live,
          exportProjectArchive: async () => new Uint8Array([11]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('art.epub', [1]));
          await vi.advanceTimersByTimeAsync(3000);
          expect(saved).not.toHaveBeenCalled();

          expect(await state().registerCraftAsset('pages', 'hero.png', makeFile('small.png', [2]), true)).toBe(true);
          expect(state().structure?.asset_bytes).toBe(3 * MIB);
          await vi.advanceTimersByTimeAsync(6000);
          expect(saved, 'embedded craft artwork shrink must resume native recovery').toHaveBeenCalledTimes(1);
        } finally {
          handle.dispose();
        }
      }

      // 5. Failed post-typography inspection suppresses native recovery (preventing stale-size
      //    downloads after assigning 40 MiB title art), AND a subsequent successful typography
      //    inspection clears unknown structure state left by a failed image-replace inspection.
      {
        const { browserDraftStore } = browserStorage('native-layout-inspect-fail');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'Small', asset_bytes: 0, state_version: 1, undo_depth: 0 });
        const baseSettings = makeTestVolumeSettings();
        const withTitleArt = {
          ...baseSettings,
          state_version: 2,
          layout: { ...baseSettings.layout, title_page_asset: 'giant-40mib.png' },
        };
        let failInspect = false;
        const client = createShelfClient({
          importManuscript: async () => orig,
          getVolumeSettings: async () => baseSettings,
          setTypography: async () => withTitleArt,
          inspectStructure: async () => {
            if (failInspect) throw new QuireError('inspect down', 'internal');
            return orig;
          },
          exportProjectArchive: async () => new Uint8Array([12]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('small.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          saved.mockClear();

          failInspect = true;
          await state().updateTypography({ title_page_asset: 'giant-40mib.png' }, false);
          await vi.advanceTimersByTimeAsync(6000);
          expect(saved, 'failed inspectAfterWrite must suppress stale-size native recovery').not.toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      {
        const { browserDraftStore } = browserStorage('native-image-fail-typo-recovers');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const orig = makeEpubReport({ title: 'Book', asset_bytes: 35 * MIB, state_version: 1, undo_depth: 0 });
        const afterTypo = makeEpubReport({ title: 'Book', asset_bytes: 3 * MIB, state_version: 3, undo_depth: 2 });
        const baseSettings = makeTestVolumeSettings();
        const updatedSettings = {
          ...baseSettings,
          state_version: 3,
          layout: { ...baseSettings.layout, font_size_pt: 12 },
        };
        let failInspect = true;
        const client = createShelfClient({
          importManuscript: async () => orig,
          getVolumeSettings: async () => baseSettings,
          replaceBookAsset: async () => ({
            role: 'illustration',
            asset_id: 'fig.png',
            mime: 'image/png',
            size_bytes: 3 * MIB,
            width_px: 100,
            height_px: 100,
            placement: 'inline',
            grayscale: false,
            contrast: 1,
            brightness: 0,
            width_percent: 85,
            cap_to_natural_size: true,
            rotation: 'deg0',
            alignment: 'center',
            plate_fit: 'margins',
            zoom: 1,
            offset_x: 0,
            offset_y: 0,
            effective_dpi: 300,
            severity: 'ok',
          }),
          setTypography: async () => updatedSettings,
          inspectStructure: async () => {
            if (failInspect) throw new QuireError('down', 'internal');
            return afterTypo;
          },
          exportProjectArchive: async () => new Uint8Array([13]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('book.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          expect(saved).not.toHaveBeenCalled();

          // Image replacement fails inspectStructure -> unknown structure suppresses recovery.
          await state().replaceBookAsset('fig.png', makeFile('small.png', [1]));
          await vi.advanceTimersByTimeAsync(3000);
          expect(saved).not.toHaveBeenCalled();

          // Subsequent typography inspection succeeds reading 3 MiB -> clears unknown state & saves.
          failInspect = false;
          await state().updateTypography({ font_size_pt: 12 }, false);
          await vi.advanceTimersByTimeAsync(6000);
          expect(saved, 'successful typography inspection must clear unknown structure and resume recovery').toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 6. Clearing 40 MiB title art in Spread view with live preview (genuinely exercising
      //    deferred `spreadRefreshes`) resumes recovery once the deferred inspection publishes
      //    the smaller report.
      {
        const { browserDraftStore } = browserStorage('native-spread-shrink-recovery');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const heavy = makeEpubReport({ title: 'Spread Book', asset_bytes: 40 * MIB, state_version: 1, undo_depth: 0 });
        const shrunk = makeEpubReport({ title: 'Spread Book', asset_bytes: 1 * MIB, state_version: 2, undo_depth: 1 });
        const baseSettings = makeTestVolumeSettings();
        const cleared = {
          ...baseSettings,
          state_version: 2,
          layout: { ...baseSettings.layout, title_page_asset: null },
        };
        let live = heavy;
        const callOrder: string[] = [];
        const client = createShelfClient({
          importManuscript: async () => heavy,
          getVolumeSettings: async () => baseSettings,
          setTypography: async () => {
            live = shrunk;
            callOrder.push('setTypography');
            return cleared;
          },
          previewChapterSvg: async (_volId, nodeId) => {
            callOrder.push('previewChapter');
            return {
              node_id: nodeId ?? 1,
              title: 'Ch 1',
              format: 'svg',
              page_offset: 0,
              rendered_pages: 1,
              total_chapter_pages: 1,
              total_pages_estimated: false,
              truncated: false,
              svgs: ['<svg></svg>'],
              warnings: [],
            };
          },
          inspectStructure: async () => {
            callOrder.push('inspectStructure');
            return live;
          },
          exportProjectArchive: async () => new Uint8Array([14]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('spread.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          expect(saved).not.toHaveBeenCalled();
          expect(state().canvasView).toBe('spread');
          callOrder.length = 0;

          // Passing `autoPreview = true` enters the deferred `spreadRefreshes` path (preview runs
          // before the deferred `inspectStructure`).
          await state().updateTypography({ title_page_asset: null }, true);
          await vi.advanceTimersByTimeAsync(6000);
          expect(callOrder.indexOf('previewChapter')).toBeGreaterThan(-1);
          expect(callOrder.indexOf('inspectStructure')).toBeGreaterThan(callOrder.indexOf('previewChapter'));
          expect(state().structure?.asset_bytes).toBe(1 * MIB);
          expect(saved, 'deferred spread inspection shrinking below 32 MiB must resume native recovery').toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 7. An already-armed native recovery timer firing while a non-deferred typography write
      //    and its delayed `inspectAfterWrite` assign 38 MiB title art must wait for the
      //    in-flight typography patch to settle and never export the oversized book.
      {
        const { browserDraftStore } = browserStorage('native-armed-timer-during-typo-inspect');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const small = makeEpubReport({ title: 'Small', asset_bytes: 0, state_version: 1, undo_depth: 0 });
        const enlarged = makeEpubReport({ title: 'Small', asset_bytes: 38 * MIB, state_version: 2, undo_depth: 1 });
        const baseSettings = makeTestVolumeSettings();
        const withBigArt = {
          ...baseSettings,
          state_version: 2,
          layout: { ...baseSettings.layout, title_page_asset: 'huge-38mib.png' },
        };
        let live = small;
        let enteredInspect!: () => void;
        let releaseInspect!: () => void;
        const inInspect = new Promise<void>((resolve) => { enteredInspect = resolve; });
        const holdInspect = new Promise<void>((resolve) => { releaseInspect = resolve; });
        const exportedBytes: number[] = [];
        const client = createShelfClient({
          importManuscript: async () => small,
          getVolumeSettings: async () => baseSettings,
          setTypography: async () => {
            live = enlarged;
            return withBigArt;
          },
          inspectStructure: async () => {
            if (live.state_version === 2) {
              enteredInspect();
              await holdInspect;
            }
            return live;
          },
          exportProjectArchive: async () => {
            exportedBytes.push(live.asset_bytes);
            return new Uint8Array([15]);
          },
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('small.epub', [1]));
          // Arm recovery timer, advance 900 ms, then start non-deferred typography write.
          await vi.advanceTimersByTimeAsync(900);
          const pendingTypo = state().updateTypography({ title_page_asset: 'huge-38mib.png' }, false);
          await inInspect;
          // Advance past the 1,400 ms timer while `inspectAfterWrite` is still paused.
          await vi.advanceTimersByTimeAsync(1000);
          releaseInspect();
          await pendingTypo;
          await vi.advanceTimersByTimeAsync(6000);
          expect(exportedBytes, 'armed timer must wait for in-flight typography inspection instead of exporting 38 MiB').toEqual([]);
          expect(saved).not.toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 8. After a failed `replaceBookAsset` inspection leaves structure unknown, a subsequent
      //    `configureImage` (grayscale / width / brightness) that publishes a fresh 3 MiB report
      //    immediately clears unknown state and writes a native recovery draft.
      {
        const { browserDraftStore } = browserStorage('native-configure-image-clears-unknown');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const heavy = makeEpubReport({ title: 'Img Book', asset_bytes: 35 * MIB, state_version: 1, undo_depth: 0 });
        const shrunk = makeEpubReport({ title: 'Img Book', asset_bytes: 3 * MIB, state_version: 3, undo_depth: 2 });
        let failInspect = true;
        const client = createShelfClient({
          importManuscript: async () => heavy,
          replaceBookAsset: async () => ({
            role: 'illustration',
            asset_id: 'fig.png',
            mime: 'image/png',
            size_bytes: 3 * MIB,
            width_px: 100,
            height_px: 100,
            placement: 'inline',
            grayscale: false,
            contrast: 1,
            brightness: 0,
            width_percent: 85,
            cap_to_natural_size: true,
            rotation: 'deg0',
            alignment: 'center',
            plate_fit: 'margins',
            zoom: 1,
            offset_x: 0,
            offset_y: 0,
            effective_dpi: 300,
            severity: 'ok',
          }),
          configureImage: async () => ({
            placement: 'inline',
            grayscale: true,
            contrast: 1,
            brightness: 0,
            width_percent: 85,
            cap_to_natural_size: true,
            rotation: 'deg0',
            alignment: 'center',
            plate_fit: 'margins',
            zoom: 1,
            offset_x: 0,
            offset_y: 0,
            caption_override: null,
            occurrence_caption_overrides: {},
          }),
          inspectStructure: async () => {
            if (failInspect) throw new QuireError('inspect fail', 'internal');
            return shrunk;
          },
          exportProjectArchive: async () => new Uint8Array([16]),
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('img.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          expect(saved).not.toHaveBeenCalled();

          await state().replaceBookAsset('fig.png', makeFile('small.png', [1]));
          await vi.advanceTimersByTimeAsync(3000);
          expect(saved).not.toHaveBeenCalled();

          failInspect = false;
          expect(await state().configureImage('fig.png', { grayscale: true })).toBe(true);
          await vi.advanceTimersByTimeAsync(6000);
          expect(saved, 'configureImage publishing fresh 3 MiB report must clear unknown state and recover').toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }

      // 9. Out-of-order `loadMoreTreeNodes` / `loadAllTreeNodes` replies that began before a
      //    mutation whose own `inspectStructure` failed must NOT clear unknown structure state or
      //    schedule an oversized native recovery draft; a fresh post-failure read DOES clear it.
      for (const action of ['loadMoreTreeNodes', 'loadAllTreeNodes'] as const) {
        const { browserDraftStore } = browserStorage(`native-stale-${action}`);
        const saved = vi.spyOn(browserDraftStore, 'save');
        const exported = vi.fn(async () => new Uint8Array([36]));
        const initial = makeEpubReport({
          title: 'Paginated Book',
          asset_bytes: 2 * MIB,
          state_version: 10,
          undo_depth: 1,
          tree_truncated: true,
          total_nodes: 500,
        });
        const expandedStale = makeEpubReport({
          title: 'Paginated Book',
          asset_bytes: 2 * MIB,
          state_version: 10,
          undo_depth: 1,
          tree_truncated: false,
          total_nodes: 500,
        });
        const freshAfterShrink = makeEpubReport({
          title: 'Paginated Book',
          asset_bytes: 3 * MIB,
          state_version: 11,
          undo_depth: 2,
          tree_truncated: true,
          total_nodes: 500,
        });

        let releaseStaleRead: ((report: StructureReport) => void) | null = null;
        let inspectCall = 0;
        const client = createShelfClient({
          importManuscript: async () => initial,
          replaceBookAsset: async () => ({
            role: 'illustration',
            asset_id: 'fig.png',
            mime: 'image/png',
            size_bytes: 36 * MIB,
            width_px: 100,
            height_px: 100,
            placement: 'inline',
            grayscale: false,
            contrast: 1,
            brightness: 0,
            width_percent: 85,
            cap_to_natural_size: true,
            rotation: 'deg0',
            alignment: 'center',
            plate_fit: 'margins',
            zoom: 1,
            offset_x: 0,
            offset_y: 0,
            effective_dpi: 300,
            severity: 'ok',
          }),
          inspectStructure: async () => {
            inspectCall += 1;
            if (inspectCall === 1) {
              return new Promise<StructureReport>((resolve) => {
                releaseStaleRead = resolve;
              });
            }
            if (inspectCall === 2) {
              throw new QuireError('read lost', 'internal');
            }
            return freshAfterShrink;
          },
          exportProjectArchive: exported,
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('paged.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          saved.mockClear();
          exported.mockClear();

          // Start tree pagination while at v10 (2 MiB) and hold its reply in flight.
          const staleReadPromise = state()[action]();
          await Promise.resolve();
          expect(releaseStaleRead).not.toBeNull();

          // Replace artwork (now 36 MiB on engine) and fail its v11 structure inspection.
          await state().replaceBookAsset('fig.png', makeFile('huge.png', [1]));
          await vi.advanceTimersByTimeAsync(3000);
          expect(exported).not.toHaveBeenCalled();
          expect(saved).not.toHaveBeenCalled();

          // Deliver the pre-mutation v10 pagination reply: tree expansion still applies,
          // but unknown structure state MUST remain set so zero recovery export occurs.
          releaseStaleRead!(expandedStale);
          await staleReadPromise;
          expect(state().structure?.tree_truncated).toBe(false);
          await vi.advanceTimersByTimeAsync(10000);
          expect(exported, `${action}: stale pre-mutation reply must not trigger native recovery`).not.toHaveBeenCalled();
          expect(saved, `${action}: stale pre-mutation reply must not save native recovery`).not.toHaveBeenCalled();

          // A fresh post-failure read (started after markStructureUnknown) DOES clear unknown state
          // and resumes recovery for a verified sub-32 MiB report.
          await state().loadMoreTreeNodes();
          await vi.advanceTimersByTimeAsync(3000);
          expect(exported, `${action}: fresh post-failure read must resume native recovery`).toHaveBeenCalledTimes(1);
          expect(saved, `${action}: fresh post-failure read must save native recovery`).toHaveBeenCalledTimes(1);
        } finally {
          handle.dispose();
        }
      }

      // 10. Cross-tab peer asset/font notifications (`handleLibraryChange(true)`) and local
      //     craft/font overwrites must suppress Local Native recovery immediately until
      //     `refreshAfterAssetChange` publishes the updated `asset_bytes` (no oversized pre-read
      //     export, no double export at 4 MiB - 1 B, and in-flight recovery exports aborted).
      for (const nextBytes of [4 * MIB, 32 * MIB + 100_000, 4 * MIB - 1]) {
        const { browserDraftStore } = browserStorage(`native-peer-asset-${nextBytes}`);
        const saved = vi.spyOn(browserDraftStore, 'save');
        const exported = vi.fn(async () => new Uint8Array([33]));
        const initial = makeEpubReport({ title: 'Shared Art Book', asset_bytes: 1 * MIB, state_version: 2, undo_depth: 1 });
        const updated = makeEpubReport({ title: 'Shared Art Book', asset_bytes: nextBytes, state_version: 3, undo_depth: 1 });
        let onLibraryChangeCb: ((bookChanged: boolean) => void) | null = null;
        let releasePeerInspect: ((r: StructureReport) => void) | null = null;
        let inspectCalls = 0;

        const client = createShelfClient({
          importManuscript: async () => initial,
          listLocalAssets: async () => ({
            library_revision: 'rev-2',
            initials: [],
            ornaments: ['div.png'],
            pages: [],
            fonts: [],
            loaded_font_families: [],
            quarantined_fonts: [],
          }),
          inspectStructure: async () => {
            inspectCalls += 1;
            return new Promise<StructureReport>((resolve) => {
              releasePeerInspect = resolve;
            });
          },
          exportProjectArchive: exported,
        });
        client.info.capabilities.draftRecovery = true;
        client.onLibraryChange = (cb) => {
          onLibraryChangeCb = cb;
          return () => {
            onLibraryChangeCb = null;
          };
        };
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('shared.epub', [1]));
          await vi.advanceTimersByTimeAsync(2000);
          saved.mockClear();
          exported.mockClear();
          expect(onLibraryChangeCb).not.toBeNull();

          // Peer tab overwrites a referenced craft asset; inspection lags past the 1,400 ms timer.
          onLibraryChangeCb!(true);
          await vi.advanceTimersByTimeAsync(5000);
          expect(inspectCalls).toBe(1);
          expect(exported, `peer ${nextBytes}: must not export before peer inspectStructure settles`).not.toHaveBeenCalled();
          expect(saved, `peer ${nextBytes}: must not save before peer inspectStructure settles`).not.toHaveBeenCalled();

          // Complete peer inspection and advance past debounce.
          releasePeerInspect!(updated);
          await Promise.resolve();
          await vi.advanceTimersByTimeAsync(5000);
          if (nextBytes >= 4 * MIB) {
            expect(exported, `peer ${nextBytes}: oversized peer change must stay suppressed`).not.toHaveBeenCalled();
            expect(saved, `peer ${nextBytes}: oversized peer change must stay suppressed`).not.toHaveBeenCalled();
          } else {
            expect(exported, `peer ${nextBytes}: sub-threshold peer change must export exactly once`).toHaveBeenCalledTimes(1);
            expect(saved, `peer ${nextBytes}: sub-threshold peer change must save exactly once`).toHaveBeenCalledTimes(1);
          }
        } finally {
          handle.dispose();
        }
      }

      // 11. Local craft asset overwrite (`registerCraftAsset`) with delayed `inspectStructure`
      //     also suppresses Local Native recovery until the updated 35 MiB footprint arrives.
      {
        const { browserDraftStore } = browserStorage('native-craft-upload-delayed-inspect');
        const saved = vi.spyOn(browserDraftStore, 'save');
        const exported = vi.fn(async () => new Uint8Array([35]));
        const initial = makeEpubReport({ title: 'Craft Book', asset_bytes: 1 * MIB, state_version: 2, undo_depth: 1 });
        const heavy = makeEpubReport({ title: 'Craft Book', asset_bytes: 35 * MIB, state_version: 3, undo_depth: 1 });
        let releaseInspect: ((r: StructureReport) => void) | null = null;
        const client = createShelfClient({
          importManuscript: async () => initial,
          listLocalAssets: async () => ({
            library_revision: 'rev-1',
            initials: [],
            ornaments: ['div.png'],
            pages: [],
            fonts: [],
            loaded_font_families: [],
            quarantined_fonts: [],
          }),
          registerCraftAsset: async () => ({
            category: 'ornaments',
            asset_id: 'div.png',
            mime: 'image/png',
            project_changed: true,
          }),
          inspectStructure: async () =>
            new Promise<StructureReport>((resolve) => {
              releaseInspect = resolve;
            }),
          exportProjectArchive: exported,
        });
        client.info.capabilities.draftRecovery = true;
        const handle = createStudioStore({
          createClient: async () => client,
          browserDraftStore,
          localStorage: null,
          sessionStorage: null,
          triggerDownload: vi.fn(),
        });
        try {
          const state = () => handle.store.getState();
          await state().connectClient();
          await state().importManuscript(makeFile('craft.epub', [1]));
          await state().refreshAssets();
          await vi.advanceTimersByTimeAsync(2000);
          saved.mockClear();
          exported.mockClear();

          const upload = state().registerCraftAsset('ornaments', 'div.png', makeFile('huge.png', [1]), true);
          await vi.advanceTimersByTimeAsync(5000);
          expect(releaseInspect).not.toBeNull();
          expect(exported, 'craft overwrite must not export before inspectStructure resolves').not.toHaveBeenCalled();
          expect(saved).not.toHaveBeenCalled();

          releaseInspect!(heavy);
          await upload;
          await vi.advanceTimersByTimeAsync(5000);
          expect(exported, 'oversized craft overwrite must stay suppressed').not.toHaveBeenCalled();
          expect(saved).not.toHaveBeenCalled();
        } finally {
          handle.dispose();
        }
      }
    } finally {
      vi.useRealTimers();
    }
  });
});
