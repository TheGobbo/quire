import { describe, expect, it, vi } from 'vitest';
import type {
  ChapterPreview,
  ChapterView,
  QuireClient,
  StructureReport,
  VolumeEstimate,
  VolumeSettingsView,
} from '@/client/types';
import { createStudioStore } from './createStudioStore';
import { applyOptimisticTypography } from './helpers';
import {
  BASE_SIGNATURE_PLAN,
  makeTestImageDiagnostic,
  makeTestVolumeSettings,
} from './testFixtures';

function makeEpubReport(overrides?: Partial<StructureReport>): StructureReport {
  return {
    quire_version: '2026.11.25',
    source_kind: 'epub',
    capabilities: {
      can_edit_structure: true,
      can_edit_text: true,
      can_typeset: true,
      can_impose: true,
      can_configure_images: true,
      can_split_volumes: true,
      can_preview_chapter: true,
      can_nudge_trailing_pages: true,
    },
    title: 'Bindery Test Book',
    authors: ['Jane Binder'],
    total_nodes: 2,
    chapter_count: 2,
    total_words: 1200,
    asset_count: 0,
    asset_bytes: 0,
    loaded_font_families: ['EB Garamond'],
    undo_depth: 0,
    redo_depth: 0,
    volumes: [
      {
        volume_id: 1,
        title: 'Bindery Test Book',
        chapter_count: 2,
        node_count: 2,
        word_count: 1200,
        estimated_pages: 8,
        estimated_spine_mm: 1.2,
        literary_containers: [],
        estimated_signature_plan: BASE_SIGNATURE_PLAN,
        first_node: 1,
        last_node: 2,
        node_ids: [1, 2],
      },
    ],
    boilerplate_candidates: [],
    tree_truncated: false,
    tree: [
      { id: 1, kind: 'chapter', title: 'Chapter 1', word_count: 600, block_count: 3, children: [] },
      { id: 2, kind: 'chapter', title: 'Chapter 2', word_count: 600, block_count: 3, children: [] },
    ],
    ...overrides,
  };
}

function makeChapter(nodeId: number): ChapterView {
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    kind: 'chapter',
    word_count: 600,
    total_blocks: 2,
    blocks: [
      { index: 0, kind: 'paragraph', text: 'First paragraph.' },
      { index: 1, kind: 'paragraph', text: 'Second paragraph.' },
    ],
  };
}

function makePreview(nodeId: number): ChapterPreview {
  return {
    node_id: nodeId,
    title: `Chapter ${nodeId}`,
    format: 'svg',
    page_offset: 0,
    rendered_pages: 1,
    total_chapter_pages: 1,
    total_pages_estimated: false,
    truncated: false,
    svgs: ['<svg></svg>'],
    warnings: [],
  };
}

function createMockClient(overrides?: Partial<QuireClient>): QuireClient {
  let currentSettings: VolumeSettingsView = makeTestVolumeSettings();
  let currentReport = makeEpubReport();

  const info = {
    mode: 'browser_wasm' as const,
    version: '2026.11.25',
    capabilities: {
      bookshelf: false,
      localAssets: false,
      localMcp: false,
      customThemeCss: false,
      canShutdown: false,
      draftRecovery: false,
      canOverrideCompileLimit: true,
    },
  };

  const client: QuireClient = {
    info,
    init: vi.fn(async () => info),
    importEpub: vi.fn(async () => currentReport),
    importPdf: vi.fn(async () =>
      makeEpubReport({
        source_kind: 'pdf',
        capabilities: {
          can_edit_structure: false,
          can_edit_text: false,
          can_typeset: false,
          can_impose: true,
          can_configure_images: false,
          can_split_volumes: false,
          can_preview_chapter: false,
          can_nudge_trailing_pages: false,
        },
        pdf_source: {
          page_count: 8,
          page_width_mm: 140,
          page_height_mm: 210,
          mixed_page_sizes: false,
        },
      }),
    ),
    loadProjectArchive: vi.fn(async () => currentReport),
    exportProjectArchive: vi.fn(async () => new Uint8Array([1, 2, 3])),
    inspectStructure: vi.fn(async () => currentReport),
    readChapter: vi.fn(async (nodeId: number) => makeChapter(nodeId)),
    editBlock: vi.fn(async () => ({ changed: true, warnings: [] })),
    deleteBlock: vi.fn(async () => undefined),
    deleteBlocks: vi.fn(async (_n: number, indices: number[]) => indices.length),
    replaceText: vi.fn(async () => ({
      dry_run: true,
      replacements: 0,
      affected_nodes: [],
      by_node: [],
      samples: [],
      samples_total: 0,
    })),
    applySmartTypography: vi.fn(async () => ({
      dry_run: true,
      substitutions: 0,
      blocks_modified: 0,
      titles_modified: 0,
      affected_nodes: [],
      by_rule: {},
      by_node: [],
      samples: [],
      samples_total: 0,
    })),
    undo: vi.fn(async () => {
      currentReport = { ...currentReport, undo_depth: Math.max(0, currentReport.undo_depth - 1) };
      return {
        reverted_action: 'set_typography',
        remaining_undo_depth: currentReport.undo_depth,
        redo_depth: 1,
      };
    }),
    redo: vi.fn(async () => {
      currentReport = { ...currentReport, undo_depth: currentReport.undo_depth + 1 };
      return {
        reapplied_action: 'set_typography',
        undo_depth: currentReport.undo_depth,
        remaining_redo_depth: 0,
      };
    }),
    autoSplitVolumes: vi.fn(async () => currentReport.volumes),
    setPhysicalSplits: vi.fn(async () => currentReport.volumes),
    toggleNodeExcluded: vi.fn(async () => true),
    organizeLiteraryGroup: vi.fn(async () => 99),
    ungroupLiterary: vi.fn(async () => 2),
    updateNode: vi.fn(async () => undefined),
    getVolumeSettings: vi.fn(async () => currentSettings),
    setTypography: vi.fn(async (_volId, patch) => {
      currentSettings = applyOptimisticTypography(currentSettings, patch);
      currentReport = { ...currentReport, undo_depth: Math.min(30, currentReport.undo_depth + 1) };
      return currentSettings;
    }),
    setImposition: vi.fn(async () => currentSettings),
    inspectImages: vi.fn(async () => []),
    configureImage: vi.fn(async () => undefined),
    replaceBookAsset: vi.fn(async (assetId: string) =>
      makeTestImageDiagnostic({ asset_id: assetId }),
    ),
    exportBookAssetsZip: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x03, 0x04])),
    getAssetBytes: vi.fn(async () => ({ mime: 'image/png', bytes: new Uint8Array([1]) })),
    previewChapterSvg: vi.fn(async (_volId, nodeId) => makePreview(nodeId ?? 1)),
    compileBook: vi.fn(async () => ({
      diagnostics: {
        total_pages: 8,
        blank_verso_pages: [],
        estimated_spine_mm: 1.2,
        signature_plan: BASE_SIGNATURE_PLAN,
        chapters: [],
        short_trailing_pages: [],
        widows_and_orphans: [],
        image_warnings: [],
        warnings: [],
        structured_warnings: [],
      },
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    })),
    imposePdf: vi.fn(async () => ({
      pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      warnings: [],
      outputPdfPages: 4,
      plan: BASE_SIGNATURE_PLAN,
    })),
    previewImposition: vi.fn(async () => ({
      sheet: {
        sheet_w: 297,
        sheet_h: 210,
        cols: 2,
        rows: 1,
        margin: 5,
        cells: [],
        rotate_180: false,
        off_x: 0,
        off_y: 0,
        vertical_folds: [148.5],
        horizontal_folds: [],
        marks: {
          fold: [],
          trim: [],
          spine_bounds: [],
          collation: [],
          sewing_lines: [],
          sewing_dots: [],
        },
      },
      plan: BASE_SIGNATURE_PLAN,
      feed_order: [],
      summary: {
        pages_per_sheet: 4,
        spine_fold_layers: 1,
        max_sewing_stations: 5,
        back_needs_180: false,
        centerfold_is_back: true,
        vertical_fold_fracs: [0.5],
        horizontal_fold_fracs: [],
        trim_suppressed: false,
        trim_clearance_mm: 5,
        trim_min_margin_mm: 3,
        suggested_creep_mm: 0,
      },
    })),
    exportAllSignaturesZip: vi.fn(async () => new Uint8Array([0x50, 0x4b])),
    exportTestPrintPdf: vi.fn(async () => new Uint8Array([0x25, 0x50, 0x44, 0x46])),
    calibrationSheetPdf: vi.fn(async () => new Uint8Array([0x25, 0x50, 0x44, 0x46])),
    nudgeTrailingPages: vi.fn(async () => ({
      dry_run: true,
      volume_id: 1,
      before_pages: 8,
      after_pages: 8,
      before_sheets: 2,
      after_sheets: 2,
      before_short_trailing: 0,
      after_short_trailing: 0,
      actions: [],
    })),
    listLocalAssets: vi.fn(async () => ({
      fonts: [],
      initials: [],
      ornaments: [],
      pages: [],
      loaded_font_families: ['EB Garamond'],
    })),
    registerUserFont: vi.fn(async (filename: string) => ({
      families: ['EB Garamond'],
      filenames: [filename],
      skippedVariableCount: 0,
    })),
    registerCraftAsset: vi.fn(async () => undefined),
    getTraces: vi.fn(async () => []),
    dispose: vi.fn(async () => undefined),
    ...overrides,
  };
  return client;
}

function makeFile(name: string, bytes: number[] | string): File {
  const buf = typeof bytes === 'string' ? new TextEncoder().encode(bytes) : new Uint8Array(bytes);
  return new File([buf.buffer], name);
}

describe('createStudioStore (Zustand)', () => {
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
      autoSplitVolumes: vi.fn(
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
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Selecting chapter 2 sets previewBusyLabel + busyLabel, NOT structuralBusy.
    const selectPromise = store.getState().selectNode(2);
    expect(store.getState().previewBusyLabel).not.toBeNull();
    expect(store.getState().busyLabel).not.toBeNull();
    expect(store.getState().structuralBusy).toBe(false);
    releaseChapter();
    await selectPromise;
    expect(store.getState().busyLabel).toBeNull();

    // Auto-split sets structuralBusy + structuralBusyLabel + busyLabel.
    const splitPromise = store.getState().autoSplitVolumes({
      targetPages: 250,
      respectContainers: true,
    });
    expect(store.getState().structuralBusy).toBe(true);
    expect(store.getState().structuralBusyLabel).not.toBeNull();
    expect(store.getState().busyLabel).toBe(store.getState().structuralBusyLabel);
    releaseSplit();
    await splitPromise;
    expect(store.getState().structuralBusy).toBe(false);
    expect(store.getState().busyLabel).toBeNull();

    handle.dispose();
  });

  it('applies optimistic typography immediately, coalesces queued patches, and rolls back on error', async () => {
    let resolveFirst!: (val: VolumeSettingsView) => void;
    let callCount = 0;
    const base = makeTestVolumeSettings();

    const mockClient = createMockClient({
      setTypography: vi.fn((_volId, patch) => {
        callCount += 1;
        if (callCount === 1) {
          return new Promise<VolumeSettingsView>((resolve) => {
            resolveFirst = resolve;
          });
        }
        return Promise.resolve(applyOptimisticTypography(base, { font_size_pt: 12, ...patch }));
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
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Fire 3 rapid updates while the first RPC is still in flight.
    const p1 = store.getState().updateTypography({ font_size_pt: 12 }, false);
    const p2 = store.getState().updateTypography({ leading_pt: 16 }, false);
    const p3 = store.getState().updateTypography({ indent_em: 2.0 }, false);

    // UI reflects all 3 optimistic patches immediately.
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
    expect(store.getState().volumeSettings?.layout.leading_pt).toBe(16);
    expect(store.getState().volumeSettings?.layout.indent_em).toBe(2.0);

    resolveFirst(applyOptimisticTypography(base, { font_size_pt: 12 }));
    await Promise.all([p1, p2, p3]);
    // Patches 2 and 3 coalesced into a single second RPC call!
    expect(callCount).toBe(2);

    // Roll back to engine truth when setTypography rejects.
    const truth = applyOptimisticTypography(base, { font_size_pt: 12, leading_pt: 16, indent_em: 2.0 });
    vi.mocked(mockClient.setTypography).mockRejectedValueOnce(new Error('invalid font size'));
    vi.mocked(mockClient.getVolumeSettings).mockResolvedValueOnce(truth);

    await store.getState().updateTypography({ font_size_pt: 99 }, false);
    expect(store.getState().volumeSettings?.layout.font_size_pt).toBe(12);
    expect(store.getState().lastError).toBe('invalid font size');

    handle.dispose();
  });

  it('tracks textDrafts dirty state and clears hasUnsavedChanges when undoing back to clean depth', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(store.getState().hasUnsavedChanges).toBe(false);
    store.getState().setTextDraft('1:0', 'Edited text');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    store.getState().setTextDraft('1:0', null);
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Make a committed edit, then undo back to undo_depth === 0 -> clean again!
    await store.getState().updateTypography({ font_size_pt: 13 }, false);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(false);

    // Save at depth 1, undo to 0, branch forward to depth 1, then undo + redo back to depth 1:
    // the save anchor was invalidated by branching, so depth 1 must NOT report clean!
    await store.getState().updateTypography({ font_size_pt: 12 }, false);
    await store.getState().exportArchive();
    expect(store.getState().hasUnsavedChanges).toBe(false);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().updateTypography({ font_size_pt: 14 }, false);
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().undo();
    expect(store.getState().hasUnsavedChanges).toBe(true);
    await store.getState().redo();
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    // Save at depth 1, push past ENGINE_MAX_UNDO_DEPTH (30) so the save anchor is evicted,
    // then undo all the way back to depth 1 -> must remain dirty because the saved snapshot was evicted.
    await store.getState().exportArchive();
    expect(store.getState().hasUnsavedChanges).toBe(false);
    for (let i = 0; i < 30; i += 1) {
      await store.getState().updateTypography({ font_size_pt: 10 + (i % 4) }, false);
    }
    expect(store.getState().structure?.undo_depth).toBe(30);
    for (let i = 0; i < 29; i += 1) {
      await store.getState().undo();
    }
    expect(store.getState().structure?.undo_depth).toBe(1);
    expect(store.getState().hasUnsavedChanges).toBe(true);

    handle.dispose();
  });

  it('keeps Text view scroll and selection per chapter, and runs a block jump only once', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    const gen = store.getState().projectGen;

    store.getState().setTextScrollTop(gen, 1, 420);
    store.getState().setTextSelection({ nodeId: 1, indices: [0, 1] });
    store.getState().switchCanvasView('spread');
    store.getState().switchCanvasView('edit');
    expect(store.getState().textScrollTops[1]).toBe(420);
    expect(store.getState().textSelection).toEqual({ nodeId: 1, indices: [0, 1] });

    await store.getState().jumpToBlock(1, 1);
    const jump = store.getState().focusedBlock;
    expect(jump).toMatchObject({ nodeId: 1, blockIndex: 1, scrolled: false });
    store.getState().markFocusedBlockScrolled(jump!.token - 1);
    expect(store.getState().focusedBlock?.scrolled).toBe(false);
    store.getState().markFocusedBlockScrolled(jump!.token);
    expect(store.getState().focusedBlock?.scrolled).toBe(true);

    await store.getState().deleteBlock(1, 0);
    expect(store.getState().textSelection).toBeNull();
    expect(store.getState().textScrollTops[1]).toBe(420);

    await store.getState().closeProject();
    expect(store.getState().textScrollTops).toEqual({});
    store.getState().setTextScrollTop(gen, 1, 999);
    expect(store.getState().textScrollTops).toEqual({});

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

  it('refreshes artwork DPI after a craft asset changes and drops a compile the core invalidated', async () => {
    const lowTitle = makeTestImageDiagnostic({
      role: 'title_page',
      asset_id: 'page-lowres',
      placement: 'full_page_plate',
      severity: 'critical',
      effective_dpi: 16.5,
    });
    let settings: VolumeSettingsView = makeTestVolumeSettings();
    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(async () => settings),
      removeLocalAsset: vi.fn(async () => true),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    const compiledDiagnostics = {
      total_pages: 8,
      blank_verso_pages: [],
      estimated_spine_mm: 1.2,
      signature_plan: BASE_SIGNATURE_PLAN,
      chapters: [],
      short_trailing_pages: [],
      widows_and_orphans: [],
      image_warnings: [],
      warnings: [],
      structured_warnings: [],
    };

    // First upload of a new asset ID reports Registered (not Replaced), and invalidates the compile.
    store.setState({ diagnostics: compiledDiagnostics, compileState: 'ready' });
    settings = { ...makeTestVolumeSettings(), artwork_diagnostics: [lowTitle] };
    await store.getState().registerCraftAsset('pages', 'page-lowres', makeFile('p.png', [1]));
    expect(store.getState().volumeSettings?.artwork_diagnostics).toEqual([lowTitle]);
    expect(store.getState().diagnostics).toBeNull();
    expect(store.getState().compileState).toBe('idle');
    expect(store.getState().toasts.at(-1)?.message).toContain('Registered');

    // Re-uploading an already-registered asset ID reports Replaced.
    store.setState({
      localAssets: {
        fonts: [],
        loaded_font_families: [],
        initials: [],
        ornaments: [],
        pages: ['page-lowres'],
      },
    });
    await store.getState().registerCraftAsset('pages', 'page-lowres', makeFile('p2.png', [2]));
    expect(store.getState().toasts.at(-1)?.message).toContain('Replaced');

    // Before a compile, export preflight counts the artwork warning.
    store.getState().requestExportPdf('reading');
    expect(store.getState().exportPreflight).toEqual({ kind: 'reading' });
    store.setState({ exportPreflight: null });

    // A compile the core kept stays in place.
    store.setState({ diagnostics: compiledDiagnostics, compileState: 'ready' });
    settings = { ...makeTestVolumeSettings(), compiled_signature_plan: BASE_SIGNATURE_PLAN };
    await store.getState().removeLocalAsset('pages', 'page-lowres');
    expect(store.getState().volumeSettings?.artwork_diagnostics).toBeUndefined();
    expect(store.getState().diagnostics).toBe(compiledDiagnostics);
    expect(store.getState().compileState).toBe('ready');

    handle.dispose();
  });

  it('returns Page Design to Book Options and defers the preview refresh until Book Options closes', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await new Promise((resolve) => setTimeout(resolve, 200));
    const preview = vi.mocked(mockClient.previewChapterSvg);

    // Custom Pages from Book Options: the edit defers, closing Page Design reopens Book Options.
    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    store.getState().setPageDesignTarget({ kind: 'title_page', returnToBookOptions: true });
    preview.mockClear();
    await store.getState().updateTypography({ font_size_pt: 12 });
    store.getState().setPageDesignTarget(null);
    expect(store.getState().bookOptionsOpen).toBe(true);
    expect(preview).not.toHaveBeenCalled();
    store.getState().setBookOptionsOpen(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Page Design opened from the canvas closes straight back to it and flushes the refresh.
    store.getState().setPageDesignTarget({ kind: 'end_page' });
    preview.mockClear();
    await store.getState().updateTypography({ font_size_pt: 13 });
    expect(preview).not.toHaveBeenCalled();
    store.getState().setPageDesignTarget(null);
    expect(store.getState().bookOptionsOpen).toBe(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    handle.dispose();
  });

  it('returns Assets to Book Options when opened from it and defers preview refresh until closed', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await new Promise((resolve) => setTimeout(resolve, 200));
    const preview = vi.mocked(mockClient.previewChapterSvg);

    // Opened from Book Options: typography edits defer, closing Assets reopens Book Options.
    store.getState().setBookOptionsOpen(true);
    store.getState().setBookOptionsOpen(false);
    store.getState().setAssetsOpen(true, { returnToBookOptions: true });
    expect(store.getState().assetsOpen).toBe(true);
    expect(store.getState().assetsReturnToBookOptions).toBe(true);
    preview.mockClear();
    await store.getState().updateTypography({ scene_break_asset: 'fleuron' });
    expect(preview).not.toHaveBeenCalled();

    store.getState().setAssetsOpen(false);
    expect(store.getState().assetsOpen).toBe(false);
    expect(store.getState().assetsReturnToBookOptions).toBe(false);
    expect(store.getState().bookOptionsOpen).toBe(true);
    expect(preview).not.toHaveBeenCalled();

    store.getState().setBookOptionsOpen(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Opened directly: closing Assets returns straight to the canvas and flushes the refresh.
    store.getState().setAssetsOpen(true);
    expect(store.getState().assetsReturnToBookOptions).toBe(false);
    preview.mockClear();
    await store.getState().updateTypography({ scene_break_asset: null });
    expect(preview).not.toHaveBeenCalled();

    store.getState().setAssetsOpen(false);
    expect(store.getState().bookOptionsOpen).toBe(false);
    await vi.waitFor(() => expect(preview).toHaveBeenCalledTimes(1));

    // Closing the project clears any pending return-to-Book-Options flag.
    store.getState().setAssetsOpen(true, { returnToBookOptions: true });
    await store.getState().closeProject();
    expect(store.getState().assetsOpen).toBe(false);
    expect(store.getState().assetsReturnToBookOptions).toBe(false);

    handle.dispose();
  });

  it('registers ZIP font bundles, returns conflicts without error toasts, and summarizes replaced families', async () => {
    const installedFonts: string[] = [];
    const loadedFamilies = ['Liberation Serif'];
    const tSpy = vi.fn((key: string, params?: Record<string, string | number>) =>
      params ? `${key}:${JSON.stringify(params)}` : key,
    );
    const tpSpy = vi.fn(
      (baseKey: string, count: number, params?: Record<string, string | number>) =>
        `${baseKey}[${count}]:${JSON.stringify(params ?? {})}`,
    );

    const mockClient = createMockClient({
      listLocalAssets: vi.fn(async () => ({
        fonts: [...installedFonts],
        initials: [],
        ornaments: [],
        pages: [],
        loaded_font_families: [...loadedFamilies],
      })),
      registerUserFont: vi.fn(async (_filename: string, _bytes: Uint8Array, overwrite = true) => {
        const extracted = ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'];
        if (!overwrite && installedFonts.some((f) => extracted.includes(f))) {
          throw new Error(
            'fonts (EBGaramond-Regular.ttf, EBGaramond-Italic.ttf) already exist in local library; pass overwrite: true or remove them first',
          );
        }
        for (const name of extracted) {
          if (!installedFonts.includes(name)) installedFonts.push(name);
        }
        if (!loadedFamilies.includes('EB Garamond')) loadedFamilies.push('EB Garamond');
        return {
          families: [...loadedFamilies],
          filenames: extracted,
          skippedVariableCount: 1,
        };
      }),
    });

    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
      i18n: { t: tSpy as never, tp: tpSpy },
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Initial ZIP upload registers all extracted fonts and summarizes the newly added family.
    const zipFile = makeFile('EB_Garamond.zip', [0x50, 0x4b, 0x03, 0x04]);
    const added = await store.getState().registerUserFont(zipFile, false);
    expect(added).toEqual({
      status: 'ok',
      result: {
        families: ['Liberation Serif', 'EB Garamond'],
        filenames: ['EBGaramond-Regular.ttf', 'EBGaramond-Italic.ttf'],
        skippedVariableCount: 1,
      },
    });
    expect(tpSpy).toHaveBeenLastCalledWith('toast.fontsAdded', 2, {
      count: 2,
      families: 'EB Garamond',
    });
    expect(store.getState().localAssets?.fonts).toEqual([
      'EBGaramond-Regular.ttf',
      'EBGaramond-Italic.ttf',
    ]);

    // Re-uploading without overwrite returns a conflict cleanly without logging a problem or danger toast.
    const toastsBefore = store.getState().toasts.length;
    const conflict = await store.getState().registerUserFont(zipFile, false);
    expect(conflict?.status).toBe('conflict');
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().problemLog).toEqual([]);
    expect(store.getState().toasts.length).toBe(toastsBefore);

    // Re-uploading with overwrite succeeds and still names the matching family in the replace toast.
    const replaced = await store.getState().registerUserFont(zipFile, true);
    expect(replaced?.status).toBe('ok');
    expect(tpSpy).toHaveBeenLastCalledWith('toast.fontsReplaced', 2, {
      count: 2,
      families: 'EB Garamond',
    });

    // Non-conflict errors still flow through reportProblem.
    vi.mocked(mockClient.registerUserFont).mockRejectedValueOnce(
      new Error('No valid TTF/OTF/TTC font faces found in ZIP archive'),
    );
    const failed = await store.getState().registerUserFont(makeFile('empty.zip', [0x50, 0x4b]), false);
    expect(failed).toBeNull();
    expect(store.getState().lastError).toBe('No valid TTF/OTF/TTC font faces found in ZIP archive');
    expect(store.getState().problemLog.length).toBe(1);

    handle.dispose();
  });

  it('refreshes volumeSettings after compileBook so toc_preview switches from estimated to exact', async () => {
    const estEntry = {
      node_id: 1,
      title: 'Chapter 1',
      level: 1,
      page: 5,
      is_divider: false,
      exact: false,
    };
    const exactEntry = { ...estEntry, exact: true };
    let settings: VolumeSettingsView = {
      ...makeTestVolumeSettings(),
      toc_preview: [estEntry],
    };
    const mockClient = createMockClient({
      getVolumeSettings: vi.fn(async () => settings),
      compileBook: vi.fn(async () => {
        settings = {
          ...makeTestVolumeSettings(),
          compiled_signature_plan: BASE_SIGNATURE_PLAN,
          toc_preview: [exactEntry],
        };
        return {
          diagnostics: {
            total_pages: 8,
            blank_verso_pages: [],
            estimated_spine_mm: 1.2,
            signature_plan: BASE_SIGNATURE_PLAN,
            chapters: [],
            short_trailing_pages: [],
            widows_and_orphans: [],
            image_warnings: [],
            warnings: [],
            structured_warnings: [],
          },
          pdfBytes: new Uint8Array([37, 80, 68, 70]),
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
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    expect(store.getState().volumeSettings?.toc_preview).toEqual([estEntry]);

    await store.getState().compileActiveVolume();
    expect(store.getState().volumeSettings?.toc_preview).toEqual([exactEntry]);
    expect(store.getState().volumeSettings?.compiled_signature_plan).toEqual(BASE_SIGNATURE_PLAN);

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

  it('replaceBookAsset updates images, bumps assetVersion across replace/undo/redo, and downloads single or ZIP', async () => {
    const lowImg = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/fig-1.jpeg',
      mime: 'image/jpeg',
      width_px: 80,
      height_px: 60,
      effective_dpi: 60,
      severity: 'critical',
      used_in_node_ids: [2],
    });
    const highImg = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/fig-1.jpeg',
      mime: 'image/png',
      width_px: 1200,
      height_px: 900,
      effective_dpi: 300,
      severity: 'ok',
      used_in_node_ids: [2],
    });
    let currentImg = lowImg;
    const triggerDownload = vi.fn();
    const mockClient = createMockClient({
      inspectImages: vi.fn(async () => [currentImg]),
      replaceBookAsset: vi.fn(async () => {
        currentImg = highImg;
        return highImg;
      }),
      getAssetBytes: vi.fn(async () => ({
        mime: currentImg.mime,
        bytes: new Uint8Array([137, 80, 78, 71]),
      })),
      exportBookAssetsZip: vi.fn(async () => new Uint8Array([0x50, 0x4b, 0x03, 0x04, 1])),
      undo: vi.fn(async () => ({
        reverted_action: 'replace_book_asset',
        remaining_undo_depth: 0,
        redo_depth: 1,
      })),
      redo: vi.fn(async () => ({
        reapplied_action: 'replace_book_asset',
        undo_depth: 1,
        remaining_redo_depth: 0,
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
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().compileActiveVolume();
    expect(store.getState().compileState).toBe('ready');

    store.getState().setImagesModalOpen(true, 'OEBPS/images/fig-1.jpeg');
    const verBefore = store.getState().assetVersion;
    const previewCallsBefore = vi.mocked(mockClient.previewChapterSvg).mock.calls.length;

    const replacementFile = new File([new Uint8Array([137, 80, 78, 71])], 'upscaled.png', {
      type: 'image/png',
    });
    await store.getState().replaceBookAsset('OEBPS/images/fig-1.jpeg', replacementFile);

    expect(mockClient.replaceBookAsset).toHaveBeenCalledWith(
      'OEBPS/images/fig-1.jpeg',
      'upscaled.png',
      new Uint8Array([137, 80, 78, 71]),
      'image/png',
    );
    expect(store.getState().assetVersion).toBe(verBefore + 1);
    expect(store.getState().images[0].severity).toBe('ok');
    expect(store.getState().images[0].mime).toBe('image/png');
    expect(store.getState().hasUnsavedChanges).toBe(true);
    expect(store.getState().compileState).toBe('idle');
    // Preview refresh is deferred while the modal stays open.
    expect(vi.mocked(mockClient.previewChapterSvg).mock.calls.length).toBe(previewCallsBefore);

    // Download single illustration uses canonical MIME extension (.png after replacement).
    await store.getState().downloadBookAsset('OEBPS/images/fig-1.jpeg');
    expect(triggerDownload).toHaveBeenLastCalledWith(
      new Uint8Array([137, 80, 78, 71]),
      'fig-1.png',
      'image/png',
    );

    // Download all illustrations bundles into <slug>-illustrations.zip.
    await store.getState().downloadAllBookAssetsZip();
    expect(triggerDownload).toHaveBeenLastCalledWith(
      new Uint8Array([0x50, 0x4b, 0x03, 0x04, 1]),
      'bindery-test-book-illustrations.zip',
      'application/zip',
    );

    // Closing the modal flushes the deferred quick preview on a microtask.
    store.getState().setImagesModalOpen(false);
    await Promise.resolve();
    await Promise.resolve();
    expect(vi.mocked(mockClient.previewChapterSvg).mock.calls.length).toBe(previewCallsBefore + 1);

    // Undo and Redo each bump assetVersion so mounted blob URLs refresh immediately.
    const verBeforeUndo = store.getState().assetVersion;
    currentImg = lowImg;
    await store.getState().undo();
    expect(store.getState().assetVersion).toBe(verBeforeUndo + 1);
    expect(store.getState().images[0].severity).toBe('critical');
    expect(store.getState().lastToast).toBe('Undid illustration replacement');

    currentImg = highImg;
    await store.getState().redo();
    expect(store.getState().assetVersion).toBe(verBeforeUndo + 2);
    expect(store.getState().images[0].severity).toBe('ok');
    expect(store.getState().lastToast).toBe('Redid illustration replacement');

    // Non-image undo does not unnecessarily bump assetVersion and refetch every thumbnail.
    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'edit_block',
      remaining_undo_depth: 0,
      redo_depth: 1,
    });
    const verBeforeTextUndo = store.getState().assetVersion;
    await store.getState().undo();
    expect(store.getState().assetVersion).toBe(verBeforeTextUndo);
    expect(store.getState().lastToast).toBe('Undid text edit');

    handle.dispose();
  });

  it('showImageInView navigates to image blocks past offset 80 in Text view and switches volume in Spread view', async () => {
    const multiVolReport = makeEpubReport({
      volumes: [
        {
          volume_id: 1,
          title: 'Book 1',
          chapter_count: 1,
          node_count: 1,
          word_count: 1000,
          estimated_pages: 4,
          estimated_spine_mm: 0.6,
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
          estimated_pages: 4,
          estimated_spine_mm: 0.6,
          literary_containers: [],
          estimated_signature_plan: BASE_SIGNATURE_PLAN,
          first_node: 2,
          last_node: 2,
          node_ids: [2],
        },
      ],
    });
    const imgInVol2 = makeTestImageDiagnostic({
      asset_id: 'OEBPS/images/late-fig.png',
      used_in_node_ids: [2],
    });
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80): Promise<ChapterView> => {
      if (nodeId === 2) {
        const total = 95;
        const end = Math.min(total, offset + limit);
        const blocks = [];
        for (let i = offset; i < end; i += 1) {
          if (i === 85) {
            blocks.push({
              index: i,
              kind: 'image',
              text: '[image]',
              asset_id: 'OEBPS/images/late-fig.png',
            });
          } else {
            blocks.push({ index: i, kind: 'paragraph', text: `Paragraph ${i}` });
          }
        }
        return {
          node_id: 2,
          kind: 'chapter',
          title: 'Chapter 2',
          word_count: 1000,
          total_blocks: total,
          blocks,
        };
      }
      return {
        node_id: nodeId,
        kind: 'chapter',
        title: `Chapter ${nodeId}`,
        word_count: 500,
        total_blocks: 1,
        blocks: [{ index: 0, kind: 'paragraph', text: 'Opening.' }],
      };
    });

    const mockClient = createMockClient({
      importEpub: vi.fn(async () => multiVolReport),
      inspectStructure: vi.fn(async () => multiVolReport),
      inspectImages: vi.fn(async () => [imgInVol2]),
      readChapter,
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('book.epub', [0x50, 0x4b, 0x03, 0x04]));

    // Show in Text switches to Volume 2, scans past the first 80-block page, and focuses block 85.
    store.getState().setImagesModalOpen(true, 'OEBPS/images/late-fig.png');
    await store.getState().showImageInView('OEBPS/images/late-fig.png', 'edit');
    expect(store.getState().imagesModalOpen).toBe(false);
    expect(store.getState().activeVolumeId).toBe(2);
    expect(store.getState().canvasView).toBe('edit');
    expect(store.getState().selectedNodeId).toBe(2);
    expect(store.getState().activeChapter?.blocks.length).toBe(95);
    expect(store.getState().focusedBlock).toMatchObject({
      nodeId: 2,
      blockIndex: 85,
      scrolled: false,
    });

    // Show in Spread also switches back from Volume 1 to Volume 2 where node 2 lives.
    await store.getState().selectVolume(1);
    expect(store.getState().activeVolumeId).toBe(1);
    store.getState().setImagesModalOpen(true, 'OEBPS/images/late-fig.png');
    await store.getState().showImageInView('OEBPS/images/late-fig.png', 'spread');
    expect(store.getState().imagesModalOpen).toBe(false);
    expect(store.getState().activeVolumeId).toBe(2);
    expect(store.getState().canvasView).toBe('spread');
    expect(store.getState().selectedNodeId).toBe(2);

    handle.dispose();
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
      importEpub: vi.fn(async () => multiVolReport),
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
    await store.getState().importEpub(makeFile('multi.epub', [0x50, 0x4b, 0x03, 0x04]));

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
    await store.getState().updateTypography({ font_size_pt: 12 }, true, { recompileIfCompiled: true });
    expect(store.getState().compileState).toBe('error');
    expect(store.getState().diagnostics).toBeNull();

    handle.dispose();
  });

  it('reopens Impose Options after closing Signatures Map when opened via handoff, unless dismissed directly', async () => {
    const mockClient = createMockClient();
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('sigs.epub', [0x50, 0x4b, 0x03, 0x04]));

    store.getState().setImposeOptionsOpen(true);
    store.getState().setSignaturesDialogOpen(true, { returnToImposeOptions: true });
    store.getState().setImposeOptionsOpen(false);
    expect(store.getState().signaturesDialogOpen).toBe(true);
    expect(store.getState().imposeOptionsOpen).toBe(false);

    // Normal close returns to Impose Options.
    store.getState().setSignaturesDialogOpen(false);
    expect(store.getState().signaturesDialogOpen).toBe(false);
    expect(store.getState().imposeOptionsOpen).toBe(true);

    // Explicit opt-out (e.g. View Sheet jump) closes Signatures Map without reopening Impose Options.
    store.getState().setSignaturesDialogOpen(true, { returnToImposeOptions: true });
    store.getState().setImposeOptionsOpen(false);
    store.getState().setSignaturesDialogOpen(false, { returnToImposeOptions: false });
    expect(store.getState().signaturesDialogOpen).toBe(false);
    expect(store.getState().imposeOptionsOpen).toBe(false);

    handle.dispose();
  });

  it('syncs Spread and Text reading position cleanly without clobbering uncommitted drafts', async () => {
    const twoChapterReport = makeEpubReport();
    const makeBlocks = (nodeId: number) =>
      Array.from({ length: 20 }, (_, i) => ({
        index: i,
        kind: 'paragraph' as const,
        text: `Chapter ${nodeId} paragraph ${i}`,
      }));
    const mockClient = createMockClient({
      importEpub: vi.fn(async () => twoChapterReport),
      inspectStructure: vi.fn(async () => twoChapterReport),
      readChapter: vi.fn(async (nodeId: number, offset = 0, limit = 80) => ({
        node_id: nodeId,
        title: `Chapter ${nodeId}`,
        kind: 'chapter' as const,
        word_count: 800,
        total_blocks: 20,
        blocks: makeBlocks(nodeId).slice(offset, offset + limit),
      })),
      compileBook: vi.fn(async () => ({
        diagnostics: {
          total_pages: 10,
          blank_verso_pages: [],
          estimated_spine_mm: 0.8,
          chapters: [
            {
              node_id: 1,
              title: 'Chapter 1',
              start_page: 3,
              end_page: 6,
              page_span: 4,
              trailing_lines: 18,
              trailing_fill_ratio: 0.8,
            },
            {
              node_id: 2,
              title: 'Chapter 2',
              start_page: 7,
              end_page: 10,
              page_span: 4,
              trailing_lines: 18,
              trailing_fill_ratio: 0.8,
            },
          ],
          short_trailing_pages: [],
          widows_and_orphans: [],
          image_warnings: [],
          signature_plan: BASE_SIGNATURE_PLAN,
          warnings: [],
          structured_warnings: [],
        },
        pdfBytes: new Uint8Array([0x25, 0x50, 0x44, 0x46]),
      })),
    });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('sync.epub', [0x50, 0x4b, 0x03, 0x04]));
    await store.getState().compileActiveVolume();

    // Draft an edit in Chapter 1 block 10, switch to Spread -> maps to Chapter 1 page 5 & preserves draft.
    store.getState().switchCanvasView('edit');
    store.getState().setTextDraft('1:10', 'Uncommitted draft in chapter 1');
    store.getState().switchCanvasView('spread');
    expect(store.getState().activeSpreadPage).toBe(5);
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // Turn Spread to Chapter 2 page 9, switch to Text -> opens Chapter 2 at block 10 without dropping draft.
    store.getState().setActiveSpreadPage(9);
    store.getState().switchCanvasView('edit');
    await vi.waitFor(() => {
      expect(store.getState().activeChapter?.node_id).toBe(2);
      expect(store.getState().pendingTextScrollBlock?.nodeId).toBe(2);
      expect(store.getState().pendingTextScrollBlock?.blockIndex).toBe(10);
    });
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // Inspector-style explicit page jump followed by switchCanvasView('spread') is never overwritten by Text.
    store.getState().setActiveSpreadPage(4);
    store.getState().switchCanvasView('spread');
    expect(store.getState().activeSpreadPage).toBe(4);

    // Clicking the Status Bar draft pill jumps directly back to Chapter 1 block 10 with the draft intact.
    await store.getState().jumpToTextDraft();
    expect(store.getState().canvasView).toBe('edit');
    expect(store.getState().activeChapter?.node_id).toBe(1);
    expect(store.getState().focusedBlock).toMatchObject({ nodeId: 1, blockIndex: 10 });
    expect(store.getState().textDrafts['1:10']).toEqual({
      value: 'Uncommitted draft in chapter 1',
      format: 'plain',
    });

    // In Quick Preview mode, switching to Text before a newly selected chapter's preview finishes
    // must never revert selectedNodeId/activeChapter back to the stale chapterPreview.node_id.
    store.setState({
      compiledPdfBytes: null,
      diagnostics: null,
      canvasView: 'spread',
      selectedNodeId: 2,
      activeChapter: {
        node_id: 2,
        title: 'Chapter 2',
        kind: 'chapter',
        word_count: 800,
        total_blocks: 20,
        blocks: makeBlocks(2),
      },
      chapterPreview: {
        node_id: 1,
        title: 'Chapter 1',
        format: 'svg',
        page_offset: 0,
        total_chapter_pages: 4,
        total_pages_estimated: false,
        rendered_pages: 4,
        truncated: false,
        svgs: ['<svg/>'],
        warnings: [],
      },
    });
    store.getState().switchCanvasView('edit');
    expect(store.getState().selectedNodeId).toBe(2);
    expect(store.getState().activeChapter?.node_id).toBe(2);

    handle.dispose();
  });

  it('isolates draft formats, captures inline markup parse errors, and supports alignment patches', async () => {
    const editBlock = vi.fn(async (_nodeId: number, _blockIndex: number, patch: unknown) => {
      if (
        typeof patch === 'object' &&
        patch !== null &&
        'format' in patch &&
        (patch as { format?: string; newText?: string }).format === 'markup' &&
        (patch as { newText?: string }).newText?.includes('unclosed')
      ) {
        throw new Error("unclosed '<b>' tag; expected '</b>'");
      }
      return {
        changed: true,
        warnings: [
          "edited span crossed 1 inline formatting span(s) (emphasis, strong, super/subscript, or line break); use format='markup' for lossless inline edits",
        ],
      };
    });

    const mockClient = createMockClient({ editBlock });
    const handle = createStudioStore({
      createClient: async () => mockClient,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('markup.epub', [0x50, 0x4b, 0x03, 0x04]));

    // 1. Toggling chapter-wide Markup mode preserves an existing plain draft's format.
    store.getState().setTextDraft('1:0', { value: 'Plain edit', format: 'plain' });
    store.getState().setTextEditFormat('markup');
    expect(store.getState().textEditFormat).toBe('markup');
    expect(store.getState().textDrafts['1:0']).toEqual({ value: 'Plain edit', format: 'plain' });

    // 2. Invalid markup populates textBlockErrors without clearing the user's draft or raising lastError.
    store.getState().setTextDraft('1:0', { value: '<b>unclosed', format: 'markup' });
    const badRes = await store
      .getState()
      .editBlock(1, 0, { newText: '<b>unclosed', format: 'markup' });
    expect(badRes).toBeNull();
    expect(store.getState().textBlockErrors['1:0']).toContain("unclosed '<b>'");
    expect(store.getState().textDrafts['1:0']).toEqual({ value: '<b>unclosed', format: 'markup' });
    expect(store.getState().lastError).toBeNull();

    // Editing the draft clears the stale inline error.
    store.getState().setTextDraft('1:0', { value: '<b>closed</b>', format: 'markup' });
    expect(store.getState().textBlockErrors['1:0']).toBeUndefined();

    // 3. Valid alignment-only patch succeeds and localizes formatting-loss warnings via humanizeWarningText.
    const alignRes = await store.getState().editBlock(1, 0, { align: 'center' });
    expect(alignRes?.changed).toBe(true);
    expect(editBlock).toHaveBeenLastCalledWith(1, 0, { align: 'center' });
    expect(store.getState().toasts.some((t) => t.tone === 'warn' && t.message.includes('Markup'))).toBe(
      true,
    );

    // 4. Invalid markup tag containing "WASM" stays an inline error (never misclassified as transport failure),
    //    and an align-only edit does not wipe that inline markup error.
    editBlock.mockRejectedValueOnce(
      new Error(
        "unsupported tag '<WASM>' at byte 0; allowed tags are <b>, <i>, <sup>, <sub>, <br/>, <fn>, and <ruby>BASE<rt>RT</rt></ruby>",
      ),
    );
    store.getState().setTextDraft('1:0', { value: '<WASM>x</WASM>', format: 'markup' });
    const wasmTagRes = await store
      .getState()
      .editBlock(1, 0, { newText: '<WASM>x</WASM>', format: 'markup' });
    expect(wasmTagRes).toBeNull();
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().textBlockErrors['1:0']).toContain('<WASM>');

    await store.getState().editBlock(1, 0, { align: 'right' });
    expect(store.getState().textBlockErrors['1:0']).toContain('<WASM>');

    // 5. Deleting a block in chapter 2 preserves uncommitted drafts in chapter 1, and deleting
    //    block 0 in chapter 1 remaps surviving higher-index drafts down cleanly.
    store.getState().setTextDraft('1:2', { value: 'Ch1 block 2 draft', format: 'plain' });
    store.getState().setTextDraft('2:0', { value: 'Ch2 draft', format: 'plain' });
    await store.getState().deleteBlock(2, 0);
    expect(store.getState().textDrafts['2:0']).toBeUndefined();
    expect(store.getState().textDrafts['1:0']).toEqual({ value: '<WASM>x</WASM>', format: 'markup' });
    expect(store.getState().textDrafts['1:2']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });

    await store.getState().deleteBlock(1, 0);
    expect(store.getState().textDrafts['1:0']).toBeUndefined();
    expect(store.getState().textDrafts['1:1']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:2']).toBeUndefined();

    // 5b. Drafts remap atomically with activeChapter (never a frame ahead while readChapter is pending).
    let releaseRead!: () => void;
    const delayedRead = new Promise<void>((resolve) => {
      releaseRead = resolve;
    });
    const origReadChapter = mockClient.readChapter;
    mockClient.readChapter = vi.fn(async (nodeId, offset, limit, opts) => {
      await delayedRead;
      return origReadChapter(nodeId, offset, limit, opts);
    });
    const pendingDel = store.getState().deleteBlock(1, 0);
    await Promise.resolve();
    await Promise.resolve();
    // While readChapter has not resolved yet, the draft still sits at its pre-delete key `1:1`.
    expect(store.getState().textDrafts['1:1']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:0']).toBeUndefined();
    releaseRead();
    await pendingDel;
    mockClient.readChapter = origReadChapter;
    expect(store.getState().textDrafts['1:0']).toEqual({ value: 'Ch1 block 2 draft', format: 'plain' });
    expect(store.getState().textDrafts['1:1']).toBeUndefined();
    // Restore draft at `1:1` for the following assertions.
    store.getState().setTextDraft('1:0', null);
    store.getState().setTextDraft('1:1', { value: 'Ch1 block 2 draft', format: 'plain' });

    // 6. <session expired> markup tag stays an inline block error (never misclassified as transport failure).
    editBlock.mockRejectedValueOnce(
      new Error("unsupported tag '<session expired>' at byte 0; allowed tags are <b>, <i>"),
    );
    store.getState().setTextDraft('1:1', { value: '<session expired>', format: 'markup' });
    const sessionTagRes = await store
      .getState()
      .editBlock(1, 1, { newText: '<session expired>', format: 'markup' });
    expect(sessionTagRes).toBeNull();
    expect(store.getState().lastError).toBeNull();
    expect(store.getState().textBlockErrors['1:1']).toContain('<session expired>');

    // 7. Undoing edit_block_align preserves open text drafts and emits the block alignment toast,
    //    while undoing edit_block or apply_smart_typography clears open drafts.
    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'edit_block_align',
      remaining_undo_depth: 2,
      redo_depth: 1,
    });
    await store.getState().undo();
    expect(store.getState().textDrafts['1:1']).toEqual({
      value: '<session expired>',
      format: 'markup',
    });
    expect(store.getState().lastToast).toBe('Undid block alignment');

    vi.mocked(mockClient.undo).mockResolvedValueOnce({
      reverted_action: 'apply_smart_typography',
      remaining_undo_depth: 1,
      redo_depth: 2,
    });
    await store.getState().undo();
    expect(store.getState().textDrafts).toEqual({});

    handle.dispose();
  });

  it('preserves paginated block window (>80 blocks) across Undo and Rename Chapter', async () => {
    const makeBigChapter = (nodeId: number, offset: number, limit: number, title = 'Long') => {
      const total = 95;
      const end = Math.min(total, offset + limit);
      return {
        node_id: nodeId,
        title,
        kind: 'chapter' as const,
        word_count: total * 5,
        total_blocks: total,
        blocks: Array.from({ length: Math.max(0, end - offset) }, (_, i) => ({
          index: offset + i,
          kind: 'paragraph',
          text: `Block ${offset + i}`,
        })),
      };
    };
    const readChapter = vi.fn(async (nodeId: number, offset = 0, limit = 80) =>
      makeBigChapter(nodeId, offset, limit),
    );
    const client = createMockClient({
      readChapter,
      undo: vi.fn(async () => ({
        reverted_action: 'edit_block',
        remaining_undo_depth: 0,
        redo_depth: 1,
      })),
      updateNode: vi.fn(async () => undefined),
    });
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importEpub(makeFile('long.epub', [0x50, 0x4b, 0x03, 0x04]));

    expect(store.getState().activeChapter?.blocks.length).toBe(80);
    await store.getState().loadMoreBlocks();
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    await store.getState().undo();
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    await store.getState().updateNode(1, 'Renamed Long');
    expect(store.getState().activeChapter?.blocks.length).toBe(95);

    handle.dispose();
  });
});
