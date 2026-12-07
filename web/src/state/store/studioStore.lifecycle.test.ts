import { describe, expect, it, vi } from 'vitest';
import {
  QuireError,
  type ChapterView,
  type ReplaceManuscriptStageReport,
  type VolumeEstimate,
} from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { BASE_SIGNATURE_PLAN, makeTestVolumeSettings } from './testFixtures';
import { createMockClient, makeChapter, makeEpubReport, makeFile } from './testHarness';

describe('createStudioStore (lifecycle & capabilities)', () => {
  it('separates preview busy from structural busy so chapter clicks never disable StructureTab', async () => {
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
    expect(store.getState().ribbonTab).toBe('impose');

    // Trying to switch to Typeset / Edit tab on a PDF project is ignored by capability guard.
    store.getState().setRibbonTab('typeset');
    expect(store.getState().ribbonTab).toBe('impose');
    store.getState().setCanvasView('edit');
    expect(store.getState().canvasView).toBe('imposed');

    handle.dispose();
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
    store.getState().requestExportPdf('reading');
    expect(store.getState().exportPreflight).toEqual({ kind: 'reading' });
    await store.getState().confirmExportPreflight();
    expect(triggerDownload).toHaveBeenCalledTimes(1);

    store.getState().requestExportPdf('reading');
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
    store.getState().requestExportPdf('imposed');
    expect(store.getState().exportPreflight).toEqual({ kind: 'imposed' });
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

    expect(await store.getState().toggleNodeExcluded(1)).toBe(true);
    vi.mocked(mockClient.toggleNodeExcluded).mockRejectedValueOnce(
      new Error('cannot exclude the only printed chapter'),
    );
    expect(await store.getState().toggleNodeExcluded(1)).toBe(false);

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

    store.getState().setRibbonTab('impose');
    store.setState({
      pageDesignTarget: { kind: 'title_page' },
      splitEditorRequest: { targetPages: 240 },
      exportPreflight: { kind: 'reading' },
    });
    const genBefore = store.getState().projectGen;

    await store.getState().startTutorial();

    expect(store.getState().projectGen).toBe(genBefore);
    expect(store.getState().structure?.title).toBe('Bindery Test Book');
    expect(store.getState().canvasView).toBe('imposed');
    expect(store.getState().ribbonTab).toBe('impose');
    expect(store.getState().pageDesignTarget).toBeNull();
    expect(store.getState().splitEditorRequest).toBeNull();
    expect(store.getState().exportPreflight).toBeNull();
    expect(store.getState().lastError).toBe('network offline');

    // Shared right-hand workspace slot: opening Craft Inspector closes EditToolPanel and vice versa.
    store.getState().setRightToolPanel('find');
    expect(store.getState().rightToolPanel).toBe('find');
    expect(store.getState().inspectorOpen).toBe(false);

    store.getState().openInspector();
    expect(store.getState().inspectorOpen).toBe(true);
    expect(store.getState().rightToolPanel).toBeNull();

    store.getState().setRightToolPanel('smart');
    expect(store.getState().rightToolPanel).toBe('smart');
    expect(store.getState().inspectorOpen).toBe(false);

    handle.dispose();
  });

  it('reschedules draft snapshots dropped while draftInFlight and clears replaced toast timers', async () => {
    vi.useFakeTimers();
    let releaseFirstArchive!: () => void;
    let exportCalls = 0;
    const saveDraft = vi.fn(async () => undefined);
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

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraft: vi.fn(async () => null),
        saveDraft,
        clearDraft: vi.fn(async () => undefined),
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const clearTimeoutSpy = vi.spyOn(globalThis, 'clearTimeout');
    try {
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('draft.epub', [0x50, 0x4b, 0x03, 0x04]));

      // Fire the first draft snapshot; it stays in flight on exportProjectArchive().
      await vi.advanceTimersByTimeAsync(1400);
      expect(exportCalls).toBe(1);
      expect(saveDraft).not.toHaveBeenCalled();

      // Trigger another edit and let its timer fire while draftInFlight is still true.
      await store.getState().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      expect(exportCalls).toBe(1);

      // Finish the first snapshot; the pending reschedule must fire a second snapshot after delayMs.
      releaseFirstArchive();
      for (let i = 0; i < 8; i += 1) {
        await Promise.resolve();
      }
      expect(saveDraft).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(1400);
      for (let i = 0; i < 8; i += 1) {
        await Promise.resolve();
      }
      expect(exportCalls).toBe(2);
      expect(saveDraft).toHaveBeenCalledTimes(2);
      expect(saveDraft).toHaveBeenLastCalledWith('Bindery Test Book', new Uint8Array([4, 5, 6]));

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
    const saveDraft = vi.fn(async () => undefined);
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
    mockClient.info.capabilities.draftRecovery = true;
    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraft: vi.fn(async () => null),
        saveDraft,
        clearDraft: vi.fn(async () => undefined),
      },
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
      expect(saveDraft).toHaveBeenCalledTimes(1);

      // Undo and redo cannot reach the deleted save.
      await state().undo();
      expect(state().hasUnsavedChanges).toBe(true);

      // A .quire export holds the book, so deleting an older shelf copy changes nothing.
      expect(await state().saveToBookshelf()).toBe(true);
      await state().exportArchive();
      expect(triggerDownload).toHaveBeenCalledTimes(1);
      expect(state().hasUnsavedChanges).toBe(false);
      expect(await state().deleteFromBookshelf('open-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(false);

      // A book opened from the shelf depends on that entry too.
      shelf = [...shelf, entry('open-book', 'Open Book')];
      await state().refreshBookshelf();
      await state().openFromBookshelf('open-book');
      expect(state().hasUnsavedChanges).toBe(false);
      expect(await state().deleteFromBookshelf('open-book')).toBe(true);
      expect(state().hasUnsavedChanges).toBe(true);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });

  it('resets the open workspace and surfaces draft recovery when the native session is lost', async () => {
    let sessionLostListener: ((rawError: string) => void) | null = null;
    const mockClient = createMockClient({
      onSessionLost: (listener) => {
        sessionLostListener = listener;
        return () => {
          sessionLostListener = null;
        };
      },
    });
    mockClient.info.capabilities.draftRecovery = true;
    const loadDraftMeta = vi
      .fn()
      .mockResolvedValueOnce(null)
      .mockResolvedValueOnce({ title: 'Bindery Test Book', savedAt: 1000, sizeBytes: 512 });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta,
        loadDraft: vi.fn(async () => null),
        saveDraft: vi.fn(async () => undefined),
        clearDraft: vi.fn(async () => undefined),
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('native.epub', [0x50, 0x4b, 0x03, 0x04]));

    const genBefore = store.getState().projectGen;
    expect(sessionLostListener).not.toBeNull();
    sessionLostListener!('Local Quire session expired or server restarted');
    for (let i = 0; i < 6; i += 1) {
      await Promise.resolve();
    }

    expect(store.getState().structure).toBeNull();
    expect(store.getState().projectGen).toBe(genBefore + 1);
    expect(store.getState().compileState).toBe('error');
    expect(store.getState().recoveredDraft?.title).toBe('Bindery Test Book');

    handle.dispose();
  });

  it('invokes client.closeProject on closeProject and stores structured lastOversizeError without regex parsing', async () => {
    const mockClient = createMockClient({
      compileBook: vi.fn(async () => {
        throw new QuireError('reworded oversize failure with no numbers', 'volume_too_large', {
          volume_id: 1,
          words: 600_000,
          estimated_pages: 2_000,
          max_words: 450_000,
          max_pages: 1_500,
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
      volumeId: 1,
      words: 600_000,
      estimatedPages: 2_000,
      maxWords: 450_000,
      maxPages: 1_500,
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
    const mockClient = createMockClient({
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
    await store.getState().exportArchive();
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

  it('uses typed wasm_oom vs wasm_panic codes on onFatalReset for draft recovery afterOom flag', async () => {
    let fireFatal: ((rawError: string, code?: string) => void) | null = null;
    const loadDraftMeta = vi.fn(async () => null);
    const mockClient = createMockClient({
      onFatalReset: vi.fn((cb) => {
        fireFatal = cb;
        return () => {
          fireFatal = null;
        };
      }),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      draftStore: {
        loadDraftMeta,
        loadDraft: vi.fn(async () => null),
        saveDraft: vi.fn(async () => undefined),
        clearDraft: vi.fn(async () => undefined),
      },
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(fireFatal).not.toBeNull();

    // Typed wasm_oom passes afterOom=true even when rawError lacks OOM wording.
    fireFatal!('opaque worker abort', 'wasm_oom');
    expect(loadDraftMeta).toHaveBeenLastCalledWith(true);

    // Typed wasm_panic passes afterOom=false even if rawError mentions allocation/memory.
    fireFatal!('panic inside allocation helper', 'wasm_panic');
    expect(loadDraftMeta).toHaveBeenLastCalledWith(false);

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

  it('returns cleanly to saved state after undoing applyPreset or applyReplaceManuscript (W4F-06)', async () => {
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
          reverted_action: 'edit',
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

    // 2. Seed stale node-keyed UI state (W4F-02), apply replace -> clears drafts/skips & marks dirty;
    //    undo -> returns cleanly to saved state (`hasUnsavedChanges === false`)!
    store.getState().setInspectorOverrideDraft(1, { leading: -0.3, tracking: -0.01, dropCapAsset: '' });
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

  it('discards stale stageReplaceManuscript when projectGen changes mid-flight and returns typed stale_preview code (W4F-07, W4F-14)', async () => {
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

    // 1. Typed stale_preview return from applyReplaceManuscript (W4F-14).
    const staleApply = await store.getState().applyReplaceManuscript({
      stage_id: 'replace-1',
      expected_state_version: 1,
      source_digest: 'a'.repeat(64),
    });
    expect(staleApply).toEqual({ ok: false, code: 'stale_preview' });

    // 2. Stage starts, then project closes (bumping projectGen) before stage resolves (W4F-07 / P5-01).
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

    // 3. Store discardReplaceManuscript forwards an explicit stageId (P5-01).
    await store.getState().discardReplaceManuscript('replace-99');
    expect(discardSpy).toHaveBeenCalledTimes(2);
    expect(discardSpy).toHaveBeenLastCalledWith('replace-99');

    handle.dispose();
  });
});
