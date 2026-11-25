import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  clearBrowserDraft,
  loadBrowserDraft,
  saveBrowserDraft,
  type StoredDraft,
} from '@/client/draftStore';
import { createQuireClient } from '@/client/factory';
import type {
  BookDiagnostics,
  BookshelfEntry,
  ChapterPreview,
  ChapterView,
  EditBlockResult,
  ImageDiagnostic,
  ImageSpecPatch,
  ImposedOutput,
  ImpositionPatch,
  LocalAssetListing,
  NodeKind,
  NudgeReport,
  PhysicalSplitSpec,
  QuireClient,
  ReplaceReport,
  RuntimeInfo,
  StructureReport,
  TypographyCleanReport,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import { useTheme } from '@/theme/ThemeProvider';
import type { ToastNotice } from '@/ui';

export type RibbonTabId = 'file' | 'structure' | 'edit' | 'typeset' | 'images' | 'impose';
export type CanvasViewMode = 'spread' | 'edit' | 'imposed';
export type InspectorTabId = 'trailing' | 'widows' | 'images' | 'warnings' | 'traces';
export type LeftPaneTab = 'literary' | 'physical';
export type AppRoute = 'studio' | 'download';

export type CompileState = 'idle' | 'compiling' | 'imposing' | 'ready' | 'error';

export interface StudioState {
  ready: boolean;
  initError: string | null;
  serverStopped: boolean;
  runtime: RuntimeInfo | null;
  client: QuireClient | null;

  route: AppRoute;
  ribbonTab: RibbonTabId;
  canvasView: CanvasViewMode;
  leftPaneTab: LeftPaneTab;
  leftPaneOpen: boolean;
  inspectorOpen: boolean;
  inspectorTab: InspectorTabId;
  settingsOpen: boolean;
  bookshelfOpen: boolean;
  assetsOpen: boolean;
  imagesModalOpen: boolean;

  structure: StructureReport | null;
  treeLimit: number;
  activeVolumeId: number;
  volumeSettings: VolumeSettingsView | null;
  selectedNodeId: number | null;
  activeChapter: ChapterView | null;
  images: ImageDiagnostic[];
  localAssets: LocalAssetListing | null;
  bookshelf: BookshelfEntry[];

  compileState: CompileState;
  lastError: string | null;
  lastToast: string | null;
  dryRunSummary: string | null;
  diagnostics: BookDiagnostics | null;
  compiledPdfBytes: Uint8Array | null;
  imposedOutput: ImposedOutput | null;
  chapterPreview: ChapterPreview | null;
  activeSpreadPage: number;
  activeSheetIndex: number;

  recoveredDraft: StoredDraft | null;
  toasts: ToastNotice[];
}

export interface StudioActions {
  setRoute: (route: AppRoute) => void;
  setRibbonTab: (tab: RibbonTabId) => void;
  setCanvasView: (view: CanvasViewMode) => void;
  setLeftPaneTab: (tab: LeftPaneTab) => void;
  setLeftPaneOpen: (open: boolean) => void;
  setInspectorOpen: (open: boolean) => void;
  setInspectorTab: (tab: InspectorTabId) => void;
  setSettingsOpen: (open: boolean) => void;
  setBookshelfOpen: (open: boolean) => void;
  setAssetsOpen: (open: boolean) => void;
  setImagesModalOpen: (open: boolean) => void;
  setActiveSpreadPage: (page: number) => void;
  setActiveSheetIndex: (idx: number) => void;
  pushToast: (tone: ToastNotice['tone'], message: string) => void;
  dismissToast: (id: number) => void;

  importEpub: (file: File) => Promise<void>;
  loadArchive: (file: File) => Promise<void>;
  exportArchive: () => Promise<void>;
  restoreDraft: () => Promise<void>;
  discardDraft: () => Promise<void>;

  loadMoreTreeNodes: () => Promise<void>;
  selectVolume: (volumeId: number) => Promise<void>;
  selectNode: (nodeId: number, switchToEdit?: boolean) => Promise<void>;
  loadMoreBlocks: () => Promise<void>;
  jumpToPageChapter: (pageNumber: number) => Promise<void>;

  updateTypography: (patch: TypographyPatch, autoPreview?: boolean) => Promise<void>;
  updateImposition: (patch: ImpositionPatch) => Promise<void>;
  previewCurrentChapter: (nodeId?: number) => Promise<void>;
  compileActiveVolume: () => Promise<BookDiagnostics | null>;
  imposeActiveVolume: (download?: boolean) => Promise<ImposedOutput | null>;
  downloadReadingPdf: () => Promise<void>;
  downloadCalibrationSheet: () => Promise<void>;

  editBlock: (nodeId: number, blockIndex: number, text: string) => Promise<EditBlockResult | null>;
  deleteBlock: (nodeId: number, blockIndex: number) => Promise<void>;
  deleteBlocks: (nodeId: number, indices: number[]) => Promise<void>;
  replaceText: (opts: {
    scopeNodeIds?: number[];
    find: string;
    replace: string;
    caseSensitive: boolean;
    dryRun: boolean;
    includeTitles: boolean;
  }) => Promise<ReplaceReport | null>;
  applySmartTypography: (opts: {
    scopeNodeIds?: number[];
    dryRun: boolean;
  }) => Promise<TypographyCleanReport | null>;

  undo: () => Promise<void>;
  redo: () => Promise<void>;

  autoSplitVolumes: (opts: {
    targetPages: number;
    titlePrefix?: string;
    subtitlePattern?: string;
    respectContainers: boolean;
  }) => Promise<void>;
  setPhysicalSplits: (specs: PhysicalSplitSpec[]) => Promise<void>;
  organizeGroup: (
    kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
    title: string,
    memberIds: number[],
  ) => Promise<void>;
  ungroupLiterary: (containerId: number) => Promise<void>;
  updateNode: (nodeId: number, title?: string, kind?: NodeKind) => Promise<void>;

  configureImage: (assetId: string, patch: ImageSpecPatch) => Promise<void>;
  refreshImages: () => Promise<void>;
  nudgeTrailingPages: (opts: {
    maxLeadingDeltaPt: number;
    maxTrackingEm: number;
    dryRun: boolean;
  }) => Promise<NudgeReport | null>;

  refreshAssets: () => Promise<void>;
  registerUserFont: (file: File) => Promise<void>;
  registerCraftAsset: (
    category: 'initials' | 'ornaments',
    assetId: string,
    file: File,
  ) => Promise<void>;
  removeLocalAsset: (category: 'fonts' | 'initials' | 'ornaments', assetId: string) => Promise<void>;

  refreshBookshelf: () => Promise<void>;
  saveToBookshelf: (projectId?: string, label?: string) => Promise<void>;
  openFromBookshelf: (projectId: string, checkpoint?: string) => Promise<void>;
  deleteFromBookshelf: (projectId: string) => Promise<void>;

  getTraces: (clear?: boolean) => Promise<unknown>;
  shutdownLocalServer: () => Promise<void>;
}

const StudioContext = createContext<(StudioState & StudioActions) | null>(null);

function triggerDownload(bytes: Uint8Array, filename: string, mime: string) {
  const copy = new Uint8Array(bytes);
  const blob = new Blob([copy], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(url), 5000);
}

function slugFile(title: string, suffix: string): string {
  const slug = title
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
  return `${slug || 'quire'}-${suffix}`;
}

function findFirstLeafNodeId(nodes: StructureReport['tree']): number | null {
  for (const n of nodes) {
    if (n.block_count > 0 || n.children.length === 0) return n.id;
    const child = findFirstLeafNodeId(n.children);
    if (child !== null) return child;
  }
  return null;
}

export function StudioProvider({ children }: { children: React.ReactNode }) {
  const { attachNativeThemeCss } = useTheme();
  const clientRef = useRef<QuireClient | null>(null);
  const toastSeq = useRef(1);
  const draftTimerRef = useRef<number | null>(null);

  const [ready, setReady] = useState(false);
  const [initError, setInitError] = useState<string | null>(null);
  const [serverStopped, setServerStopped] = useState(false);
  const [runtime, setRuntime] = useState<RuntimeInfo | null>(null);
  const [clientState, setClientState] = useState<QuireClient | null>(null);

  const [route, setRouteState] = useState<AppRoute>(() =>
    typeof window !== 'undefined' && window.location.pathname === '/download'
      ? 'download'
      : 'studio',
  );
  const [ribbonTab, setRibbonTab] = useState<RibbonTabId>('file');
  const [canvasView, setCanvasView] = useState<CanvasViewMode>('spread');
  const [leftPaneTab, setLeftPaneTab] = useState<LeftPaneTab>('literary');
  const [leftPaneOpen, setLeftPaneOpen] = useState(true);
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [inspectorTab, setInspectorTab] = useState<InspectorTabId>('trailing');
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [bookshelfOpen, setBookshelfOpen] = useState(false);
  const [assetsOpen, setAssetsOpen] = useState(false);
  const [imagesModalOpen, setImagesModalOpen] = useState(false);

  const [structure, setStructure] = useState<StructureReport | null>(null);
  const [treeLimit, setTreeLimit] = useState(200);
  const [activeVolumeId, setActiveVolumeId] = useState(1);
  const [volumeSettings, setVolumeSettings] = useState<VolumeSettingsView | null>(null);
  const [selectedNodeId, setSelectedNodeId] = useState<number | null>(null);
  const [activeChapter, setActiveChapter] = useState<ChapterView | null>(null);
  const [images, setImages] = useState<ImageDiagnostic[]>([]);
  const [localAssets, setLocalAssets] = useState<LocalAssetListing | null>(null);
  const [bookshelf, setBookshelf] = useState<BookshelfEntry[]>([]);

  const [compileState, setCompileState] = useState<CompileState>('idle');
  const [lastError, setLastError] = useState<string | null>(null);
  const [lastToast, setLastToast] = useState<string | null>(null);
  const [dryRunSummary, setDryRunSummary] = useState<string | null>(null);
  const [diagnostics, setDiagnostics] = useState<BookDiagnostics | null>(null);
  const [compiledPdfBytes, setCompiledPdfBytes] = useState<Uint8Array | null>(null);
  const [imposedOutput, setImposedOutput] = useState<ImposedOutput | null>(null);
  const [chapterPreview, setChapterPreview] = useState<ChapterPreview | null>(null);
  const [activeSpreadPage, setActiveSpreadPage] = useState(1);
  const [activeSheetIndex, setActiveSheetIndex] = useState(0);

  const [recoveredDraft, setRecoveredDraft] = useState<StoredDraft | null>(null);
  const [toasts, setToasts] = useState<ToastNotice[]>([]);

  const pushToast = useCallback((tone: ToastNotice['tone'], message: string) => {
    const id = toastSeq.current++;
    setLastToast(message);
    setToasts((prev) => [...prev.slice(-3), { id, tone, message }]);
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 5500);
  }, []);

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const setRoute = useCallback((next: AppRoute) => {
    setRouteState(next);
    if (typeof window !== 'undefined' && window.history?.pushState) {
      const targetPath = next === 'download' ? '/download' : '/';
      if (window.location.pathname !== targetPath) {
        window.history.pushState({}, '', targetPath);
      }
    }
  }, []);

  useEffect(() => {
    const onPop = () => {
      setRouteState(window.location.pathname === '/download' ? 'download' : 'studio');
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, []);

  const scheduleDraftSnapshot = useCallback((title: string) => {
    const client = clientRef.current;
    if (!client || !client.info.capabilities.draftRecovery) return;
    if (draftTimerRef.current !== null) {
      window.clearTimeout(draftTimerRef.current);
    }
    draftTimerRef.current = window.setTimeout(async () => {
      try {
        const bytes = await client.exportProjectArchive();
        await saveBrowserDraft(title, bytes);
      } catch {
        // Best-effort draft save.
      }
    }, 1200);
  }, []);

  const syncAfterProjectLoad = useCallback(
    async (report: StructureReport, preferredVolId = 1) => {
      const client = clientRef.current;
      if (!client) return;
      setStructure(report);
      const volId =
        report.volumes.find((v) => v.volume_id === preferredVolId)?.volume_id ??
        report.volumes[0]?.volume_id ??
        1;
      setActiveVolumeId(volId);
      setDiagnostics(null);
      setCompiledPdfBytes(null);
      setImposedOutput(null);
      setChapterPreview(null);
      setCompileState('idle');
      setLastError(null);
      setActiveSpreadPage(1);
      setActiveSheetIndex(0);

      const firstNode = report.volumes[0]?.first_node ?? findFirstLeafNodeId(report.tree);
      setSelectedNodeId(firstNode);

      try {
        const [settings, imgs, assets] = await Promise.all([
          client.getVolumeSettings(volId),
          client.inspectImages(volId),
          client.listLocalAssets(),
        ]);
        setVolumeSettings(settings);
        setImages(imgs);
        setLocalAssets(assets);
        if (firstNode !== null) {
          const ch = await client.readChapter(firstNode, 0, 80);
          setActiveChapter(ch);
        } else {
          setActiveChapter(null);
        }
        // Fast initial single-chapter SVG preview so canvas shows real typography immediately.
        try {
          const prev = await client.previewChapterSvg(volId, firstNode ?? undefined, 4);
          setChapterPreview(prev);
        } catch {
          // Non-fatal if preview cannot render yet (e.g. empty chapter or missing font).
        }
      } catch (err) {
        pushToast('danger', err instanceof Error ? err.message : String(err));
      }
      scheduleDraftSnapshot(report.title);
    },
    [pushToast, scheduleDraftSnapshot],
  );

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const client = await createQuireClient();
        if (cancelled) {
          await client.dispose();
          return;
        }
        clientRef.current = client;
        setClientState(client);
        setRuntime(client.info);
        attachNativeThemeCss(client.info.capabilities.customThemeCss);

        try {
          const assets = await client.listLocalAssets();
          if (!cancelled) setLocalAssets(assets);
        } catch {
          // Ignore if no fonts loaded yet.
        }
        if (client.listBookshelf) {
          try {
            const shelf = await client.listBookshelf();
            if (!cancelled) setBookshelf(shelf);
          } catch {
            // Ignore empty shelf.
          }
        }
        if (client.info.capabilities.draftRecovery) {
          const draft = await loadBrowserDraft();
          if (!cancelled && draft) setRecoveredDraft(draft);
        }
        if (!cancelled) setReady(true);
      } catch (err) {
        if (!cancelled) {
          setInitError(err instanceof Error ? err.message : String(err));
        }
      }
    })();

    const onBeforeUnload = () => {
      void clientRef.current?.dispose();
    };
    window.addEventListener('beforeunload', onBeforeUnload);
    return () => {
      cancelled = true;
      window.removeEventListener('beforeunload', onBeforeUnload);
      if (draftTimerRef.current !== null) window.clearTimeout(draftTimerRef.current);
      void clientRef.current?.dispose();
    };
  }, [attachNativeThemeCss]);

  const runAction = useCallback(
    async <T,>(fn: (client: QuireClient) => Promise<T>): Promise<T | null> => {
      const client = clientRef.current;
      if (!client) return null;
      try {
        setLastError(null);
        return await fn(client);
      } catch (err) {
        const msg = err instanceof Error ? err.message : String(err);
        setLastError(msg);
        pushToast('danger', msg);
        return null;
      }
    },
    [pushToast],
  );

  const refreshStructureAndSettings = useCallback(
    async (volId = activeVolumeId, limit = treeLimit) => {
      const client = clientRef.current;
      if (!client) return;
      const report = await client.inspectStructure(0, limit);
      setStructure(report);
      const nextVolId =
        report.volumes.find((v) => v.volume_id === volId)?.volume_id ??
        report.volumes[0]?.volume_id ??
        1;
      setActiveVolumeId(nextVolId);
      const [settings, imgs] = await Promise.all([
        client.getVolumeSettings(nextVolId),
        client.inspectImages(nextVolId),
      ]);
      setVolumeSettings(settings);
      setImages(imgs);
      scheduleDraftSnapshot(report.title);
    },
    [activeVolumeId, treeLimit, scheduleDraftSnapshot],
  );

  const importEpub = useCallback(
    async (file: File) => {
      await runAction(async (client) => {
        const bytes = new Uint8Array(await file.arrayBuffer());
        const report = await client.importEpub(file.name, bytes);
        setRecoveredDraft(null);
        setTreeLimit(200);
        await syncAfterProjectLoad(report, 1);
        setRibbonTab('typeset');
        pushToast('ok', `Imported "${report.title}" (${report.chapter_count} chapters)`);
      });
    },
    [runAction, syncAfterProjectLoad, pushToast],
  );

  const loadArchive = useCallback(
    async (file: File) => {
      await runAction(async (client) => {
        const bytes = new Uint8Array(await file.arrayBuffer());
        const report = await client.loadProjectArchive(file.name, bytes);
        setRecoveredDraft(null);
        setTreeLimit(200);
        await syncAfterProjectLoad(report, 1);
        pushToast('ok', `Loaded "${report.title}"`);
      });
    },
    [runAction, syncAfterProjectLoad, pushToast],
  );

  const exportArchive = useCallback(async () => {
    await runAction(async (client) => {
      const bytes = await client.exportProjectArchive();
      const fname = slugFile(structure?.title ?? 'project', 'project.quire');
      triggerDownload(bytes, fname, 'application/octet-stream');
      pushToast('ok', `Exported ${fname}`);
    });
  }, [runAction, structure?.title, pushToast]);

  const restoreDraft = useCallback(async () => {
    if (!recoveredDraft) return;
    await runAction(async (client) => {
      const report = await client.loadProjectArchive('draft.quire', recoveredDraft.bytes);
      setRecoveredDraft(null);
      await syncAfterProjectLoad(report, 1);
      pushToast('ok', `Restored browser draft "${report.title}"`);
    });
  }, [recoveredDraft, runAction, syncAfterProjectLoad, pushToast]);

  const discardDraft = useCallback(async () => {
    await clearBrowserDraft();
    setRecoveredDraft(null);
  }, []);

  const loadMoreTreeNodes = useCallback(async () => {
    const nextLimit = treeLimit + 300;
    setTreeLimit(nextLimit);
    await runAction(async (client) => {
      const report = await client.inspectStructure(0, nextLimit);
      setStructure(report);
    });
  }, [treeLimit, runAction]);

  const selectVolume = useCallback(
    async (volumeId: number) => {
      await runAction(async (client) => {
        setActiveVolumeId(volumeId);
        setDiagnostics(null);
        setCompiledPdfBytes(null);
        setImposedOutput(null);
        setCompileState('idle');
        setActiveSpreadPage(1);
        setActiveSheetIndex(0);
        const [settings, imgs] = await Promise.all([
          client.getVolumeSettings(volumeId),
          client.inspectImages(volumeId),
        ]);
        setVolumeSettings(settings);
        setImages(imgs);
        try {
          const prev = await client.previewChapterSvg(volumeId, undefined, 4);
          setChapterPreview(prev);
        } catch {
          setChapterPreview(null);
        }
      });
    },
    [runAction],
  );

  const selectNode = useCallback(
    async (nodeId: number, switchToEdit = false) => {
      setSelectedNodeId(nodeId);
      if (switchToEdit) setCanvasView('edit');
      await runAction(async (client) => {
        const ch = await client.readChapter(nodeId, 0, 80);
        setActiveChapter(ch);
      });
    },
    [runAction],
  );

  const loadMoreBlocks = useCallback(async () => {
    if (!activeChapter) return;
    await runAction(async (client) => {
      const next = await client.readChapter(
        activeChapter.node_id,
        activeChapter.blocks.length,
        80,
      );
      setActiveChapter((prev) =>
        prev && prev.node_id === next.node_id
          ? { ...next, blocks: [...prev.blocks, ...next.blocks] }
          : next,
      );
    });
  }, [activeChapter, runAction]);

  const jumpToPageChapter = useCallback(
    async (pageNumber: number) => {
      const match = diagnostics?.chapters.find(
        (c) => pageNumber >= c.start_page && pageNumber <= c.end_page,
      );
      if (match) {
        await selectNode(match.node_id, true);
      }
    },
    [diagnostics, selectNode],
  );

  const previewCurrentChapter = useCallback(
    async (nodeId?: number) => {
      await runAction(async (client) => {
        const target = nodeId ?? selectedNodeId ?? undefined;
        const prev = await client.previewChapterSvg(activeVolumeId, target, 4);
        setChapterPreview(prev);
        setCanvasView('spread');
      });
    },
    [activeVolumeId, selectedNodeId, runAction],
  );

  const invalidateCompiled = useCallback(
    async (refreshPreview = true, volId = activeVolumeId, nodeId = selectedNodeId) => {
      setCompileState('idle');
      setDiagnostics(null);
      setCompiledPdfBytes(null);
      setImposedOutput(null);
      if (!refreshPreview) return;
      const client = clientRef.current;
      if (!client) return;
      try {
        const prev = await client.previewChapterSvg(volId, nodeId ?? undefined, 4);
        setChapterPreview(prev);
      } catch {
        // Keep settings applied even if selected node isn't in active volume.
      }
    },
    [activeVolumeId, selectedNodeId],
  );

  const updateTypography = useCallback(
    async (patch: TypographyPatch, autoPreview = true) => {
      await runAction(async (client) => {
        const updated = await client.setTypography(activeVolumeId, patch);
        setVolumeSettings(updated);
        const report = await client.inspectStructure(0, treeLimit);
        setStructure(report);
        scheduleDraftSnapshot(report.title);
        await invalidateCompiled(autoPreview, activeVolumeId, selectedNodeId);
      });
    },
    [activeVolumeId, selectedNodeId, treeLimit, runAction, scheduleDraftSnapshot, invalidateCompiled],
  );

  const updateImposition = useCallback(
    async (patch: ImpositionPatch) => {
      await runAction(async (client) => {
        const updated = await client.setImposition(activeVolumeId, patch);
        setVolumeSettings(updated);
        setImposedOutput(null);
        // Clear stale compiled signature plan so status bar immediately reflects updated sheet/sig plan.
        setDiagnostics(null);
        setCompileState('idle');
        const report = await client.inspectStructure(0, treeLimit);
        setStructure(report);
        scheduleDraftSnapshot(report.title);
      });
    },
    [activeVolumeId, treeLimit, runAction, scheduleDraftSnapshot],
  );

  const compileActiveVolume = useCallback(async () => {
    setCompileState('compiling');
    const res = await runAction(async (client) => {
      const out = await client.compileBook(activeVolumeId);
      setDiagnostics(out.diagnostics);
      setCompiledPdfBytes(out.pdfBytes);
      setImposedOutput(null);
      setCompileState('ready');
      setActiveSpreadPage(1);
      setCanvasView('spread');
      pushToast(
        'ok',
        `Compiled Vol ${activeVolumeId}: ${out.diagnostics.total_pages} pp · ${out.diagnostics.signature_plan.total_sheets} sheets`,
      );
      return out.diagnostics;
    });
    if (!res) setCompileState('error');
    return res;
  }, [activeVolumeId, runAction, pushToast]);

  const imposeActiveVolume = useCallback(
    async (download = false) => {
      setCompileState('imposing');
      const res = await runAction(async (client) => {
        if (!diagnostics) {
          const compiled = await client.compileBook(activeVolumeId);
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
        }
        const imposed = await client.imposePdf(activeVolumeId);
        setImposedOutput(imposed);
        setCompileState('ready');
        setActiveSheetIndex(0);
        setCanvasView('imposed');
        if (download) {
          const fname = slugFile(
            volumeSettings?.title ?? structure?.title ?? 'book',
            `vol${activeVolumeId}-imposed.pdf`,
          );
          triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
          pushToast('ok', `Downloaded ${fname}`);
        }
        return imposed;
      });
      if (!res) setCompileState('error');
      return res;
    },
    [activeVolumeId, diagnostics, volumeSettings?.title, structure?.title, runAction, pushToast],
  );

  const downloadReadingPdf = useCallback(async () => {
    let bytes = compiledPdfBytes;
    if (!bytes) {
      setCompileState('compiling');
      const compiled = await runAction(async (client) => {
        const out = await client.compileBook(activeVolumeId);
        setDiagnostics(out.diagnostics);
        setCompiledPdfBytes(out.pdfBytes);
        setImposedOutput(null);
        setCompileState('ready');
        return out;
      });
      if (!compiled) {
        setCompileState('error');
        return;
      }
      bytes = compiled.pdfBytes;
    }
    const fname = slugFile(
      volumeSettings?.title ?? structure?.title ?? 'book',
      `vol${activeVolumeId}-reading.pdf`,
    );
    triggerDownload(bytes, fname, 'application/pdf');
    pushToast('ok', `Downloaded ${fname}`);
  }, [compiledPdfBytes, runAction, activeVolumeId, volumeSettings?.title, structure?.title, pushToast]);

  const downloadCalibrationSheet = useCallback(async () => {
    await runAction(async (client) => {
      const bytes = await client.calibrationSheetPdf(structure ? activeVolumeId : undefined);
      triggerDownload(bytes, 'quire-calibration-a4.pdf', 'application/pdf');
      pushToast('ok', 'Downloaded quire-calibration-a4.pdf');
    });
  }, [activeVolumeId, structure, runAction, pushToast]);

  const editBlock = useCallback(
    async (nodeId: number, blockIndex: number, text: string) => {
      return runAction(async (client) => {
        const res = await client.editBlock(nodeId, blockIndex, text);
        const ch = await client.readChapter(nodeId, 0, Math.max(80, activeChapter?.blocks.length ?? 80));
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        await invalidateCompiled(true, activeVolumeId, nodeId);
        if (res.warnings && res.warnings.length > 0) {
          pushToast('warn', res.warnings[0]);
        }
        return res;
      });
    },
    [activeChapter?.blocks.length, activeVolumeId, refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const deleteBlock = useCallback(
    async (nodeId: number, blockIndex: number) => {
      await runAction(async (client) => {
        await client.deleteBlock(nodeId, blockIndex);
        const ch = await client.readChapter(nodeId, 0, Math.max(80, activeChapter?.blocks.length ?? 80));
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        await invalidateCompiled(true, activeVolumeId, nodeId);
      });
    },
    [activeChapter?.blocks.length, activeVolumeId, refreshStructureAndSettings, invalidateCompiled, runAction],
  );

  const deleteBlocks = useCallback(
    async (nodeId: number, indices: number[]) => {
      await runAction(async (client) => {
        const n = await client.deleteBlocks(nodeId, indices);
        const ch = await client.readChapter(nodeId, 0, Math.max(80, activeChapter?.blocks.length ?? 80));
        setActiveChapter(ch);
        await refreshStructureAndSettings();
        await invalidateCompiled(true, activeVolumeId, nodeId);
        pushToast('ok', `Deleted ${n} block(s)`);
      });
    },
    [activeChapter?.blocks.length, activeVolumeId, refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const replaceText = useCallback(
    async (opts: {
      scopeNodeIds?: number[];
      find: string;
      replace: string;
      caseSensitive: boolean;
      dryRun: boolean;
      includeTitles: boolean;
    }) => {
      return runAction(async (client) => {
        const report = await client.replaceText(opts);
        if (opts.dryRun) {
          setDryRunSummary(
            `replace_text dry-run: ${report.replacements} replacement(s) across ${report.affected_nodes.length} chapter(s)`,
          );
        } else if (report.replacements > 0) {
          setDryRunSummary(null);
          await refreshStructureAndSettings();
          if (selectedNodeId !== null) {
            setActiveChapter(await client.readChapter(selectedNodeId, 0, 80));
          }
          await invalidateCompiled(true, activeVolumeId, selectedNodeId);
          pushToast('ok', `Replaced ${report.replacements} occurrence(s)`);
        }
        return report;
      });
    },
    [activeVolumeId, refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast],
  );

  const applySmartTypography = useCallback(
    async (opts: { scopeNodeIds?: number[]; dryRun: boolean }) => {
      return runAction(async (client) => {
        const report = await client.applySmartTypography(opts);
        if (opts.dryRun) {
          setDryRunSummary(
            `smart_typography dry-run: ${report.blocks_modified} block(s), ${report.titles_modified} title(s)`,
          );
        } else if (report.blocks_modified > 0 || report.titles_modified > 0) {
          setDryRunSummary(null);
          await refreshStructureAndSettings();
          if (selectedNodeId !== null) {
            setActiveChapter(await client.readChapter(selectedNodeId, 0, 80));
          }
          await invalidateCompiled(true, activeVolumeId, selectedNodeId);
          pushToast(
            'ok',
            `Smart typography updated ${report.blocks_modified} block(s) and ${report.titles_modified} title(s)`,
          );
        }
        return report;
      });
    },
    [activeVolumeId, refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast],
  );

  const undo = useCallback(async () => {
    await runAction(async (client) => {
      const report = await client.undo();
      await refreshStructureAndSettings();
      if (selectedNodeId !== null) {
        try {
          setActiveChapter(await client.readChapter(selectedNodeId, 0, 80));
        } catch {
          setActiveChapter(null);
        }
      }
      await invalidateCompiled(true, activeVolumeId, selectedNodeId);
      pushToast('neutral', `Undid ${report.reverted_action}`);
    });
  }, [activeVolumeId, refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast]);

  const redo = useCallback(async () => {
    await runAction(async (client) => {
      const report = await client.redo();
      await refreshStructureAndSettings();
      if (selectedNodeId !== null) {
        try {
          setActiveChapter(await client.readChapter(selectedNodeId, 0, 80));
        } catch {
          setActiveChapter(null);
        }
      }
      await invalidateCompiled(true, activeVolumeId, selectedNodeId);
      pushToast('neutral', `Redid ${report.reapplied_action}`);
    });
  }, [activeVolumeId, refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast]);

  const autoSplitVolumes = useCallback(
    async (opts: {
      targetPages: number;
      titlePrefix?: string;
      subtitlePattern?: string;
      respectContainers: boolean;
    }) => {
      await runAction(async (client) => {
        const vols = await client.autoSplitVolumes(opts);
        const nextVol = vols[0]?.volume_id ?? 1;
        await refreshStructureAndSettings(nextVol);
        await invalidateCompiled(true, nextVol, selectedNodeId);
        pushToast('ok', `Auto-split into ${vols.length} physical book(s)`);
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast],
  );

  const setPhysicalSplits = useCallback(
    async (specs: PhysicalSplitSpec[]) => {
      await runAction(async (client) => {
        const vols = await client.setPhysicalSplits(specs);
        const nextVol = vols[0]?.volume_id ?? 1;
        await refreshStructureAndSettings(nextVol);
        await invalidateCompiled(true, nextVol, selectedNodeId);
        pushToast('ok', `Updated ${vols.length} physical book(s)`);
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast],
  );

  const organizeGroup = useCallback(
    async (
      kind: Extract<NodeKind, 'part' | 'volume' | 'book'>,
      title: string,
      memberIds: number[],
    ) => {
      await runAction(async (client) => {
        await client.organizeLiteraryGroup(kind, title, memberIds);
        await refreshStructureAndSettings();
        await invalidateCompiled(false);
        pushToast('ok', `Grouped ${memberIds.length} nodes into "${title}"`);
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const ungroupLiterary = useCallback(
    async (containerId: number) => {
      await runAction(async (client) => {
        await client.ungroupLiterary(containerId);
        await refreshStructureAndSettings();
        await invalidateCompiled(false);
        pushToast('ok', 'Ungrouped container');
      });
    },
    [refreshStructureAndSettings, invalidateCompiled, runAction, pushToast],
  );

  const updateNode = useCallback(
    async (nodeId: number, title?: string, kind?: NodeKind) => {
      await runAction(async (client) => {
        await client.updateNode(nodeId, title, kind);
        await refreshStructureAndSettings();
        if (selectedNodeId === nodeId) {
          setActiveChapter(await client.readChapter(nodeId, 0, 80));
        }
        await invalidateCompiled(true, activeVolumeId, nodeId);
        pushToast('ok', 'Updated literary node');
      });
    },
    [activeVolumeId, refreshStructureAndSettings, invalidateCompiled, selectedNodeId, runAction, pushToast],
  );

  const refreshImages = useCallback(async () => {
    await runAction(async (client) => {
      setImages(await client.inspectImages(activeVolumeId));
    });
  }, [activeVolumeId, runAction]);

  const configureImage = useCallback(
    async (assetId: string, patch: ImageSpecPatch) => {
      await runAction(async (client) => {
        await client.configureImage(assetId, patch);
        setImages(await client.inspectImages(activeVolumeId));
        await invalidateCompiled(true, activeVolumeId, selectedNodeId);
        if (structure) scheduleDraftSnapshot(structure.title);
      });
    },
    [activeVolumeId, selectedNodeId, structure, invalidateCompiled, runAction, scheduleDraftSnapshot],
  );

  const nudgeTrailingPages = useCallback(
    async (opts: { maxLeadingDeltaPt: number; maxTrackingEm: number; dryRun: boolean }) => {
      return runAction(async (client) => {
        const report = await client.nudgeTrailingPages({ volumeId: activeVolumeId, ...opts });
        if (opts.dryRun) {
          setDryRunSummary(
            `nudge dry-run: pages ${report.before_pages} -> ${report.after_pages}, short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
          );
        } else {
          setDryRunSummary(null);
          const compiled = await client.compileBook(activeVolumeId);
          setDiagnostics(compiled.diagnostics);
          setCompiledPdfBytes(compiled.pdfBytes);
          setCompileState('ready');
          setVolumeSettings(await client.getVolumeSettings(activeVolumeId));
          const struct = await client.inspectStructure(0, treeLimit);
          setStructure(struct);
          scheduleDraftSnapshot(struct.title);
          pushToast(
            'ok',
            `Nudge: short ends ${report.before_short_trailing} -> ${report.after_short_trailing}`,
          );
        }
        return report;
      });
    },
    [activeVolumeId, treeLimit, runAction, scheduleDraftSnapshot, pushToast],
  );

  const refreshAssets = useCallback(async () => {
    await runAction(async (client) => {
      setLocalAssets(await client.listLocalAssets());
    });
  }, [runAction]);

  const registerUserFont = useCallback(
    async (file: File) => {
      await runAction(async (client) => {
        const bytes = new Uint8Array(await file.arrayBuffer());
        await client.registerUserFont(file.name, bytes, true);
        setLocalAssets(await client.listLocalAssets());
        if (structure) {
          setStructure(await client.inspectStructure(0, treeLimit));
        }
        pushToast('ok', `Added font "${file.name}"`);
      });
    },
    [structure, treeLimit, runAction, pushToast],
  );

  const registerCraftAsset = useCallback(
    async (category: 'initials' | 'ornaments', assetId: string, file: File) => {
      await runAction(async (client) => {
        const bytes = new Uint8Array(await file.arrayBuffer());
        await client.registerCraftAsset(category, assetId, file.name, bytes, true);
        setLocalAssets(await client.listLocalAssets());
        pushToast('ok', `Registered ${category} asset "${assetId}"`);
      });
    },
    [runAction, pushToast],
  );

  const removeLocalAsset = useCallback(
    async (category: 'fonts' | 'initials' | 'ornaments', assetId: string) => {
      await runAction(async (client) => {
        if (!client.removeLocalAsset) return;
        await client.removeLocalAsset(category, assetId);
        setLocalAssets(await client.listLocalAssets());
        pushToast('neutral', `Removed "${assetId}"`);
      });
    },
    [runAction, pushToast],
  );

  const refreshBookshelf = useCallback(async () => {
    await runAction(async (client) => {
      if (!client.listBookshelf) return;
      setBookshelf(await client.listBookshelf());
    });
  }, [runAction]);

  const saveToBookshelf = useCallback(
    async (projectId?: string, label?: string) => {
      await runAction(async (client) => {
        if (!client.saveToBookshelf) return;
        const entry = await client.saveToBookshelf(projectId, label);
        setBookshelf(await client.listBookshelf!());
        pushToast('ok', `Saved "${entry.title}" to Local Bookshelf`);
      });
    },
    [runAction, pushToast],
  );

  const openFromBookshelf = useCallback(
    async (projectId: string, checkpoint?: string) => {
      await runAction(async (client) => {
        if (!client.openFromBookshelf) return;
        const report = await client.openFromBookshelf(projectId, checkpoint);
        await syncAfterProjectLoad(report, 1);
        setBookshelfOpen(false);
        pushToast('ok', `Opened "${report.title}" from Bookshelf`);
      });
    },
    [runAction, syncAfterProjectLoad, pushToast],
  );

  const deleteFromBookshelf = useCallback(
    async (projectId: string) => {
      await runAction(async (client) => {
        if (!client.deleteFromBookshelf) return;
        await client.deleteFromBookshelf(projectId);
        setBookshelf(await client.listBookshelf!());
        pushToast('neutral', `Deleted "${projectId}" from Bookshelf`);
      });
    },
    [runAction, pushToast],
  );

  const getTraces = useCallback(
    async (clear = false) => {
      return runAction(async (client) => client.getTraces(clear));
    },
    [runAction],
  );

  const shutdownLocalServer = useCallback(async () => {
    await runAction(async (client) => {
      if (!client.shutdownServer) return;
      await client.shutdownServer();
      setServerStopped(true);
    });
  }, [runAction]);

  const value = useMemo<StudioState & StudioActions>(
    () => ({
      ready,
      initError,
      serverStopped,
      runtime,
      client: clientState,
      route,
      ribbonTab,
      canvasView,
      leftPaneTab,
      leftPaneOpen,
      inspectorOpen,
      inspectorTab,
      settingsOpen,
      bookshelfOpen,
      assetsOpen,
      imagesModalOpen,
      structure,
      treeLimit,
      activeVolumeId,
      volumeSettings,
      selectedNodeId,
      activeChapter,
      images,
      localAssets,
      bookshelf,
      compileState,
      lastError,
      lastToast,
      dryRunSummary,
      diagnostics,
      compiledPdfBytes,
      imposedOutput,
      chapterPreview,
      activeSpreadPage,
      activeSheetIndex,
      recoveredDraft,
      toasts,

      setRoute,
      setRibbonTab,
      setCanvasView,
      setLeftPaneTab,
      setLeftPaneOpen,
      setInspectorOpen,
      setInspectorTab,
      setSettingsOpen,
      setBookshelfOpen,
      setAssetsOpen,
      setImagesModalOpen,
      setActiveSpreadPage,
      setActiveSheetIndex,
      pushToast,
      dismissToast,
      importEpub,
      loadArchive,
      exportArchive,
      restoreDraft,
      discardDraft,
      loadMoreTreeNodes,
      selectVolume,
      selectNode,
      loadMoreBlocks,
      jumpToPageChapter,
      updateTypography,
      updateImposition,
      previewCurrentChapter,
      compileActiveVolume,
      imposeActiveVolume,
      downloadReadingPdf,
      downloadCalibrationSheet,
      editBlock,
      deleteBlock,
      deleteBlocks,
      replaceText,
      applySmartTypography,
      undo,
      redo,
      autoSplitVolumes,
      setPhysicalSplits,
      organizeGroup,
      ungroupLiterary,
      updateNode,
      configureImage,
      refreshImages,
      nudgeTrailingPages,
      refreshAssets,
      registerUserFont,
      registerCraftAsset,
      removeLocalAsset,
      refreshBookshelf,
      saveToBookshelf,
      openFromBookshelf,
      deleteFromBookshelf,
      getTraces,
      shutdownLocalServer,
    }),
    [
      ready,
      initError,
      serverStopped,
      runtime,
      clientState,
      route,
      ribbonTab,
      canvasView,
      leftPaneTab,
      leftPaneOpen,
      inspectorOpen,
      inspectorTab,
      settingsOpen,
      bookshelfOpen,
      assetsOpen,
      imagesModalOpen,
      structure,
      treeLimit,
      activeVolumeId,
      volumeSettings,
      selectedNodeId,
      activeChapter,
      images,
      localAssets,
      bookshelf,
      compileState,
      lastError,
      lastToast,
      dryRunSummary,
      diagnostics,
      compiledPdfBytes,
      imposedOutput,
      chapterPreview,
      activeSpreadPage,
      activeSheetIndex,
      recoveredDraft,
      toasts,
      setRoute,
      pushToast,
      dismissToast,
      importEpub,
      loadArchive,
      exportArchive,
      restoreDraft,
      discardDraft,
      loadMoreTreeNodes,
      selectVolume,
      selectNode,
      loadMoreBlocks,
      jumpToPageChapter,
      updateTypography,
      updateImposition,
      previewCurrentChapter,
      compileActiveVolume,
      imposeActiveVolume,
      downloadReadingPdf,
      downloadCalibrationSheet,
      editBlock,
      deleteBlock,
      deleteBlocks,
      replaceText,
      applySmartTypography,
      undo,
      redo,
      autoSplitVolumes,
      setPhysicalSplits,
      organizeGroup,
      ungroupLiterary,
      updateNode,
      configureImage,
      refreshImages,
      nudgeTrailingPages,
      refreshAssets,
      registerUserFont,
      registerCraftAsset,
      removeLocalAsset,
      refreshBookshelf,
      saveToBookshelf,
      openFromBookshelf,
      deleteFromBookshelf,
      getTraces,
      shutdownLocalServer,
    ],
  );

  return <StudioContext.Provider value={value}>{children}</StudioContext.Provider>;
}

export function useStudio(): StudioState & StudioActions {
  const ctx = useContext(StudioContext);
  if (!ctx) throw new Error('useStudio must be used inside StudioProvider');
  return ctx;
}
