import { describe, expect, it, vi } from 'vitest';
import {
  QuireError,
  type ChapterView,
  type ReplaceManuscriptStageReport,
  type StructureReport,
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
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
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
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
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
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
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
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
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

  it('allocates a fresh draft slot on new import with recoverable drafts and warns/clears on missing draft bytes (R3-06, R3-13)', async () => {
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const clearDraft = vi.fn(async () => undefined);
    const allocateFreshSlot = vi.fn();
    const loadDraftsMeta = vi.fn(async () => [
      { id: 'tab-a:0', title: 'Ghost Draft', savedAtUnix: 1_700_000_000, sizeBytes: 4096 },
      { id: 'tab-b:0', title: 'Second Book', savedAtUnix: 1_700_000_050, sizeBytes: 2048 },
    ]);

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMeta,
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
        saveDraft: vi.fn(async () => undefined),
        clearDraft,
        allocateFreshSlot,
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(store.getState().recoveredDrafts).toHaveLength(2);
    expect(store.getState().recoveredDraft?.id).toBe('tab-a:0');

    // R3-13: restoring a draft whose bytes row is missing clears that slot and shows a toast.
    await store.getState().restoreDraft('tab-a:0');
    expect(clearDraft).toHaveBeenCalledWith('tab-a:0');
    expect(store.getState().recoveredDrafts.map((d) => d.id)).toEqual(['tab-b:0']);
    expect(store.getState().recoveredDraft?.id).toBe('tab-b:0');
    expect(store.getState().lastToast).toContain('Ghost Draft');

    // R3-06: opening a different file while an un-discarded draft banner remains allocates a fresh slot.
    await store.getState().importManuscript(makeFile('other.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(allocateFreshSlot).toHaveBeenCalledTimes(1);

    handle.dispose();
  });

  it('keeps draft slot and banner intact on wasm_oom or transient IndexedDB failure and allocates a fresh slot when restoring a foreign/legacy draft (R3A-01, R3A-08)', async () => {
    const draftBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    const loadProjectArchive = vi.fn(async (): Promise<StructureReport> => {
      throw new QuireError('WASM memory exhausted', 'wasm_oom');
    });
    const mockClient = createMockClient({ loadProjectArchive });
    mockClient.info.capabilities.draftRecovery = true;

    const clearDraft = vi.fn(async () => undefined);
    const allocateFreshSlot = vi.fn();
    const getActiveSlot = vi.fn(() => 'tab-mine:0');
    const loadDraft = vi.fn(async (id?: string) => ({
      kind: 'ok' as const,
      record: {
        id: id ?? 'tab-other:0',
        title: 'Foreign Book',
        savedAtUnix: 1_700_000_000,
        bytes: draftBytes,
      },
    }));
    const loadDraftsMeta = vi.fn(async () => [
      { id: 'tab-other:0', title: 'Foreign Book', savedAtUnix: 1_700_000_000, sizeBytes: 4096 },
      { id: 'active-project', title: 'Legacy Book', savedAtUnix: 1_699_999_000, sizeBytes: 2048 },
      { id: 'tab-mine:0', title: 'Own Book', savedAtUnix: 1_699_998_000, sizeBytes: 1024 },
    ]);

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMeta,
        loadDraft,
        saveDraft: vi.fn(async () => undefined),
        clearDraft,
        allocateFreshSlot,
        getActiveSlot,
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(store.getState().recoveredDrafts).toHaveLength(3);

    // 1. R3A-01: wasm_oom MUST NOT delete the draft or dismiss the recovery banner.
    await store.getState().restoreDraft('tab-other:0');
    expect(clearDraft).not.toHaveBeenCalled();
    expect(store.getState().recoveredDrafts).toHaveLength(3);
    expect(store.getState().recoveredDraft?.id).toBe('tab-other:0');
    expect(store.getState().lastError).toContain('WASM memory exhausted');

    // 2. R3A-01: transient IndexedDB error MUST NOT delete the draft or dismiss the banner.
    loadDraft.mockResolvedValueOnce({
      kind: 'transient_error',
      error: new Error('IndexedDB temporarily blocked'),
    } as never);
    await store.getState().restoreDraft('tab-other:0');
    expect(clearDraft).not.toHaveBeenCalled();
    expect(store.getState().recoveredDrafts).toHaveLength(3);
    expect(store.getState().lastError).toContain('IndexedDB temporarily blocked');

    // 3. R3A-01: positive archive_failed error DOES delete that corrupt draft slot cleanly.
    loadProjectArchive.mockRejectedValueOnce(new QuireError('corrupt zip archive', 'archive_failed'));
    await store.getState().restoreDraft('active-project');
    expect(clearDraft).toHaveBeenCalledTimes(1);
    expect(clearDraft).toHaveBeenCalledWith('active-project');
    expect(store.getState().recoveredDrafts.map((d) => d.id)).toEqual([
      'tab-other:0',
      'tab-mine:0',
    ]);

    // 4. R3A-08: restoring a foreign tab's slot allocates a fresh own-tab slot instead of adopting it.
    loadProjectArchive.mockResolvedValueOnce(makeEpubReport({ title: 'Foreign Book' }));
    await store.getState().restoreDraft('tab-other:0');
    expect(allocateFreshSlot).toHaveBeenCalledTimes(1);
    expect(store.getState().structure?.title).toBe('Foreign Book');

    handle.dispose();
  });

  it('retires unlocked foreign/legacy draft on restore so Discard & Close does not resurrect it on reload (R3B-04)', async () => {
    const draftBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    // Simulate an in-memory IndexedDB backing store shared across reloads.
    const persistedSlots = new Map<string, { title: string; bytes: Uint8Array; savedAtUnix: number }>([
      ['tab-prev:0', { title: 'Previous Tab Book', bytes: draftBytes, savedAtUnix: 1_700_000_000 }],
      ['tab-unrelated:0', { title: 'Unrelated Book', bytes: draftBytes, savedAtUnix: 1_699_999_000 }],
    ]);
    let activeSlot = 'tab-cur:0';
    let slotSeq = 0;

    const makeDraftStore = () => ({
      loadDraftMeta: vi.fn(async () => null),
      loadDraftsMeta: vi.fn(async () =>
        Array.from(persistedSlots.entries()).map(([id, entry]) => ({
          id,
          title: entry.title,
          savedAtUnix: entry.savedAtUnix,
          sizeBytes: entry.bytes.byteLength,
        })),
      ),
      loadDraft: vi.fn(async (id?: string) => {
        const key = id ?? activeSlot;
        const entry = persistedSlots.get(key);
        if (!entry) return { kind: 'missing' as const };
        return {
          kind: 'ok' as const,
          record: { id: key, title: entry.title, savedAtUnix: entry.savedAtUnix, bytes: entry.bytes },
        };
      }),
      saveDraft: vi.fn(async (title: string, bytes: Uint8Array, retireSlotId?: string) => {
        if (retireSlotId && retireSlotId !== activeSlot) {
          persistedSlots.delete(retireSlotId);
        }
        persistedSlots.set(activeSlot, { title, bytes, savedAtUnix: 1_700_000_100 });
        return true;
      }),
      clearDraft: vi.fn(async (id?: string) => {
        persistedSlots.delete(id ?? activeSlot);
      }),
      allocateFreshSlot: vi.fn(() => {
        slotSeq += 1;
        activeSlot = `tab-cur:${slotSeq}`;
      }),
      getActiveSlot: vi.fn(() => activeSlot),
      isSlotLockedByAnotherTab: vi.fn(async () => false),
    });

    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Previous Tab Book' })),
    });
    mockClient.info.capabilities.draftRecovery = true;

    const handle1 = createStudioStore({
      createClient: async () => mockClient,
      draftStore: makeDraftStore(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle1.store.getState().connectClient();
    expect(handle1.store.getState().recoveredDrafts.map((d) => d.id)).toEqual([
      'tab-prev:0',
      'tab-unrelated:0',
    ]);

    // Restore dead-tab slot -> hands off to own fresh slot `tab-cur:1` and retires `tab-prev:0`,
    // while keeping unrelated slot `tab-unrelated:0` intact in both IDB and store state.
    await handle1.store.getState().restoreDraft('tab-prev:0');
    expect(activeSlot).toBe('tab-cur:1');
    expect(persistedSlots.has('tab-prev:0')).toBe(false);
    expect(persistedSlots.has('tab-cur:1')).toBe(true);
    expect(persistedSlots.has('tab-unrelated:0')).toBe(true);
    expect(handle1.store.getState().recoveredDrafts.map((d) => d.id)).toEqual(['tab-unrelated:0']);

    // Discard & Close deletes own slot `tab-cur:1`; reloading must NOT resurrect `tab-prev:0`.
    handle1.store.getState().requestCloseProject();
    expect(handle1.store.getState().pendingReplace?.kind).toBe('close');
    await handle1.store.getState().confirmPendingReplace();
    expect(persistedSlots.has('tab-cur:1')).toBe(false);
    expect(persistedSlots.has('tab-prev:0')).toBe(false);
    handle1.dispose();

    // Simulate reload in a fresh store instance reading the same IndexedDB state.
    const handle2 = createStudioStore({
      createClient: async () => mockClient,
      draftStore: makeDraftStore(),
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle2.store.getState().connectClient();
    expect(handle2.store.getState().recoveredDrafts.map((d) => d.id)).toEqual(['tab-unrelated:0']);
    handle2.dispose();
  });

  it('keeps draft intact on invalid_input and never deletes a locked foreign slot on archive_failed (R3B-06, R3B-07)', async () => {
    const draftBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    const loadProjectArchive = vi.fn(async (): Promise<StructureReport> => {
      throw new QuireError('Upload token expired', 'invalid_input');
    });
    const mockClient = createMockClient({ loadProjectArchive });
    mockClient.info.capabilities.draftRecovery = true;

    const clearDraft = vi.fn(async () => undefined);
    const isSlotLockedByAnotherTab = vi.fn(async (slotKey: string) => slotKey === 'tab-live:0');
    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMeta: vi.fn(async () => [
          { id: 'tab-dead:0', title: 'Dead Tab Draft', savedAtUnix: 1_700_000_000, sizeBytes: 1024 },
          { id: 'tab-live:0', title: 'Live Tab Draft', savedAtUnix: 1_700_000_010, sizeBytes: 1024 },
        ]),
        loadDraft: vi.fn(async (id?: string) => ({
          kind: 'ok' as const,
          record: {
            id: id ?? 'tab-dead:0',
            title: id === 'tab-live:0' ? 'Live Tab Draft' : 'Dead Tab Draft',
            savedAtUnix: 1_700_000_000,
            bytes: draftBytes,
          },
        })),
        saveDraft: vi.fn(async () => true),
        clearDraft,
        allocateFreshSlot: vi.fn(),
        getActiveSlot: vi.fn(() => 'tab-cur:0'),
        isSlotLockedByAnotherTab,
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();

    // R3B-06: `invalid_input` must NOT classify as positive draft corruption or delete the draft.
    await store.getState().restoreDraft('tab-dead:0');
    expect(clearDraft).not.toHaveBeenCalled();
    expect(store.getState().recoveredDrafts.map((d) => d.id)).toEqual([
      'tab-dead:0',
      'tab-live:0',
    ]);

    // R3B-07: even on positive `archive_failed`, a foreign slot locked by another live tab MUST NOT be deleted.
    loadProjectArchive.mockRejectedValueOnce(new QuireError('corrupt archive', 'archive_failed'));
    await store.getState().restoreDraft('tab-live:0');
    expect(isSlotLockedByAnotherTab).toHaveBeenCalledWith('tab-live:0', undefined);
    expect(clearDraft).not.toHaveBeenCalled();
    expect(store.getState().recoveredDrafts.map((d) => d.id)).toEqual([
      'tab-dead:0',
      'tab-live:0',
    ]);

    // R3B-04 live-tab protection: restoring a locked live tab's slot does NOT delete the peer's slot either.
    loadProjectArchive.mockResolvedValueOnce(makeEpubReport({ title: 'Live Tab Draft' }));
    await store.getState().restoreDraft('tab-live:0');
    expect(clearDraft).not.toHaveBeenCalled();

    // Discarding a slot locked by another live tab must also leave the peer's draft intact.
    await store.getState().discardDraft('tab-live:0');
    expect(clearDraft).not.toHaveBeenCalled();
    expect(store.getState().recoveredDrafts.map((d) => d.id)).toEqual([
      'tab-dead:0',
      'tab-live:0',
    ]);

    handle.dispose();
  });

  it('allocates a fresh draft slot after transient boot discovery error and adopts own slot on restore (R4-04)', async () => {
    const draftBytes = new Uint8Array([0x50, 0x4b, 0x03, 0x04]);
    const mockClient = createMockClient({
      loadProjectArchive: vi.fn(async () => makeEpubReport({ title: 'Own Draft Book' })),
    });
    mockClient.info.capabilities.draftRecovery = true;

    const allocateFreshSlot = vi.fn();
    const adoptActiveSlot = vi.fn();
    const loadDraftsMetaResult = vi.fn(async () => ({
      kind: 'transient_error' as const,
      error: new Error('IDB temporarily unavailable'),
    }));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMetaResult,
        loadDraft: vi.fn(async () => ({
          kind: 'ok' as const,
          record: {
            id: 'tab-mine:0',
            title: 'Own Draft Book',
            savedAtUnix: 1_700_000_000,
            bytes: draftBytes,
          },
        })),
        saveDraft: vi.fn(async () => true),
        clearDraft: vi.fn(async () => undefined),
        allocateFreshSlot,
        adoptActiveSlot,
        getActiveSlot: vi.fn(() => 'tab-mine:0'),
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    expect(store.getState().recoveredDrafts).toEqual([]);

    // Even with an empty banner after transient boot error, importing rotates to a fresh slot.
    await store.getState().importManuscript(makeFile('rtl.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(allocateFreshSlot).toHaveBeenCalledTimes(1);
    handle.dispose();

    // Clean boot restoring own tab's slot adopts it instead of allocating a duplicate slot.
    allocateFreshSlot.mockClear();
    const handle2 = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMetaResult: vi.fn(async () => ({
          kind: 'ok' as const,
          drafts: [
            {
              id: 'tab-mine:0',
              title: 'Own Draft Book',
              savedAtUnix: 1_700_000_000,
              sizeBytes: 1024,
            },
          ],
        })),
        loadDraft: vi.fn(async () => ({
          kind: 'ok' as const,
          record: {
            id: 'tab-mine:0',
            title: 'Own Draft Book',
            savedAtUnix: 1_700_000_000,
            bytes: draftBytes,
          },
        })),
        saveDraft: vi.fn(async () => true),
        clearDraft: vi.fn(async () => undefined),
        allocateFreshSlot,
        adoptActiveSlot,
        getActiveSlot: vi.fn(() => 'tab-mine:0'),
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    await handle2.store.getState().connectClient();
    await handle2.store.getState().restoreDraft('tab-mine:0');
    expect(allocateFreshSlot).not.toHaveBeenCalled();
    expect(adoptActiveSlot).toHaveBeenCalledTimes(1);
    expect(adoptActiveSlot).toHaveBeenCalledWith('tab-mine:0');
    handle2.dispose();
  });

  it('warns once per edited project when browser draft storage is full without warning on unmodified opens (R4-05)', async () => {
    vi.useFakeTimers();
    const mockClient = createMockClient();
    mockClient.info.capabilities.draftRecovery = true;
    const saveDraftWithStatus = vi.fn(async () => ({
      kind: 'full' as const,
      maxDrafts: 12,
      liveSlotCount: 4,
    }));

    const handle = createStudioStore({
      createClient: async () => mockClient,
      draftStore: {
        loadDraftMeta: vi.fn(async () => null),
        loadDraftsMetaResult: vi.fn(async () => ({ kind: 'ok' as const, drafts: [] })),
        loadDraft: vi.fn(async () => ({ kind: 'missing' as const })),
        saveDraft: vi.fn(async () => false),
        saveDraftWithStatus,
        clearDraft: vi.fn(async () => undefined),
      },
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    try {
      const { store } = handle;
      await store.getState().connectClient();
      await store.getState().importManuscript(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

      // Unmodified open stays quiet even if draft storage is full.
      await vi.advanceTimersByTimeAsync(1400);
      expect(saveDraftWithStatus).toHaveBeenCalledTimes(1);
      expect(store.getState().toasts.some((t) => t.tone === 'warn')).toBe(false);

      // First unsaved edit surfaces the storage-full warning toast.
      await store.getState().updateTypography({ font_size_pt: 13 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      expect(saveDraftWithStatus).toHaveBeenCalledTimes(2);
      const warnToasts = store.getState().toasts.filter((t) => t.tone === 'warn');
      expect(warnToasts).toHaveLength(1);
      expect(warnToasts[0]!.message).toContain('12');

      // Further edits in the same project do not spam repeated full-storage toasts.
      store.getState().dismissToast(warnToasts[0]!.id);
      await store.getState().updateTypography({ font_size_pt: 14 }, false);
      await vi.advanceTimersByTimeAsync(1400);
      expect(saveDraftWithStatus).toHaveBeenCalledTimes(3);
      expect(store.getState().toasts.some((t) => t.tone === 'warn')).toBe(false);
    } finally {
      handle.dispose();
      vi.useRealTimers();
    }
  });
});
