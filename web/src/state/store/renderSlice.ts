import type { BookDiagnostics } from '@/client/generated/core';
import { formatStructuredWarningAtPage } from '@/client/humanizeError';
import type { ImposedOutput, QuireClient } from '@/client/types';
import {
  activeImageWarnings,
  countedWarnings,
  exportPreflightEngineWarnings,
  blocksPrint,
  isOversizedImage,
} from '@/features/panels/inspectorWarnings';
import { DEFAULT_PAPER_CALIPER_MM } from '@/features/imposeOptions/caliperStack';
import {
  cacheCompiledVolume,
  imposedFilenameSuffix,
  isCompileCurrent,
  MEMORY_PROFILE_VIEW,
  selectCurrentSheets,
  selectTextDraftCount,
  sheetSizeSlug,
  slugFile,
} from './helpers';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SelectionController } from './selection';
import type {
  ExportPreflightDelivery,
  ExportPreflightState,
  HeldExportImposed,
  SliceSet,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioRuntime,
} from './types';

// mirrors crates/quire-core/src/structure.rs (estimate_spine_thickness_mm)
export function estimateSpineThicknessMm(paddedPages: number, caliperMm: number): number {
  return Math.round(Math.ceil(paddedPages / 2) * caliperMm * 10) / 10;
}

function resolveCompiledSpineMm(
  compiledSpineMm: number | null | undefined,
  diagnosticsSpineMm: number | undefined,
  paddedPages: number,
  caliperMm: number,
): number {
  if (compiledSpineMm != null) return compiledSpineMm;
  if (diagnosticsSpineMm !== undefined) return diagnosticsSpineMm;
  return estimateSpineThicknessMm(paddedPages, caliperMm);
}

export type RenderSliceActions = Pick<
  StudioActions,
  | 'loadPreviewWindow'
  | 'compileActiveVolume'
  | 'imposeActiveVolume'
  | 'downloadSignaturePdf'
  | 'downloadAllSignaturesZip'
  | 'downloadTestPrint'
  | 'downloadReadingPdf'
  | 'downloadCalibrationSheet'
  | 'jumpToPageChapter'
  | 'requestExportPdf'
  | 'confirmExportPreflight'
  | 'cancelExportPreflight'
>;

export function createRenderSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
  selection: SelectionController,
): {
  actions: RenderSliceActions;
  refreshQuickPreview: StoreInternals['refreshQuickPreview'];
  previewSettled: StoreInternals['previewSettled'];
  scheduleQuickPreview: StoreInternals['scheduleQuickPreview'];
  invalidateCompiled: StoreInternals['invalidateCompiled'];
  scheduleAutoImpose: StoreInternals['scheduleAutoImpose'];
} {
  /** Callers of `previewSettled`, let go when the render loop ends or the store is disposed. */
  const settleWaiters: Array<() => void> = [];
  const releaseSettleWaiters = () => {
    for (const resolve of settleWaiters.splice(0)) resolve();
  };

  const previewSettled = (): Promise<void> => {
    if (!rt.previewInFlight || rt.disposed) return Promise.resolve();
    return new Promise<void>((resolve) => settleWaiters.push(resolve));
  };

  type PreviewAsk = NonNullable<StudioRuntime['previewFollowUp']>;
  const askPreview = (volId: number, nodeId: number | null): PreviewAsk => ({
    volId,
    nodeId,
    pick: selection.snapshot(),
  });
  /** The node asked for, or what is selected now once the user has picked since. */
  const currentTarget = (ask: PreviewAsk): PreviewAsk =>
    selection.isPickCurrent(ask.pick)
      ? ask
      : askPreview(get().activeVolumeId, get().selectedNodeId);

  const renderPreview = async (ask: PreviewAsk) => {
    const client = get().client;
    if (!client || !get().capabilities.can_preview_chapter) return;
    if (rt.previewDebounceTimer !== null) {
      globalThis.clearTimeout(rt.previewDebounceTimer);
      rt.previewDebounceTimer = null;
    }
    if (rt.previewInFlight) {
      rt.previewFollowUp = ask;
      return;
    }
    rt.previewInFlight = true;
    let nextReq: PreviewAsk | null = ask;
    try {
      while (nextReq) {
        // An ask waits for a debounce or an earlier render; a pick made meanwhile wins.
        const current = currentTarget(nextReq);
        nextReq = null;
        const previewPick = selection.beginPreview({
          volumeId: current.volId,
          checkNodeSeq: false,
        });
        try {
          const previewPages = MEMORY_PROFILE_VIEW[get().memoryProfile].previewPages;
          const prev = await client.previewChapterSvg(
            current.volId,
            current.nodeId ?? undefined,
            previewPages,
            0,
            true,
          );
          const start = (prev.page_offset ?? 0) + 1;
          const end = start + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
          selection.showForPick(previewPick, {
            preview: prev,
            extra: (s) => ({
              previewSpreadPage: Math.max(start, Math.min(s.previewSpreadPage, end)),
            }),
          });
        } catch {
          // Keep settings applied even if selected node cannot preview yet.
        }
        if (rt.previewFollowUp) {
          nextReq = rt.previewFollowUp;
          rt.previewFollowUp = null;
        }
        if (rt.disposed) releaseSettleWaiters();
      }
    } finally {
      rt.previewInFlight = false;
      releaseSettleWaiters();
    }
  };

  const refreshQuickPreview = (volId: number, nodeId: number | null) =>
    renderPreview(askPreview(volId, nodeId));

  const scheduleQuickPreview = (volId: number, nodeId: number | null, delayMs = 140) => {
    if (rt.previewDebounceTimer !== null) {
      globalThis.clearTimeout(rt.previewDebounceTimer);
    }
    if (rt.disposed) return;
    const ask = askPreview(volId, nodeId);
    rt.previewDebounceTimer = globalThis.setTimeout(() => {
      rt.previewDebounceTimer = null;
      void renderPreview(ask);
    }, delayMs);
  };

  const runOutput = <T>(
    current: () => boolean,
    operation: (client: QuireClient) => Promise<T>,
    label?: string,
  ) => h.runAction(async (client) => {
    try {
      return await operation(client);
    } catch (err) {
      if (current()) throw err;
      return null;
    }
  }, label);

  const finishInterrupted = (
    current: () => boolean, gen: number, volId: number, pending: 'compiling' | 'imposing',
  ) => {
    if (current()) set({ compileState: 'error' });
    else if (h.isStillActive(gen, volId) && get().compileState === pending && !get().typographyPending) {
      set({ compileState: get().diagnostics ? 'ready' : 'idle' });
    }
  };

  const sheetIndex = (index: number, output: ImposedOutput) =>
    output.outputPdfPages ? Math.max(0, Math.min(index, output.outputPdfPages - 1)) : index;

  const invalidateCompiled = async (
    refreshPreview = true,
    volId = get().activeVolumeId,
    nodeId = get().selectedNodeId,
  ) => {
    h.invalidateOutput();
    set({
      compileState: 'idle',
      diagnostics: null,
      compiledPdfBytes: null,
      imposedOutput: null,
      reimposeOwed: false,
    });
    if (!refreshPreview) return;
    await refreshQuickPreview(volId, nodeId);
  };

  const scheduleAutoImpose = (volId: number, caliperMm: number, delayMs = 160) => {
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
    }
    const seq = ++rt.imposeSeq;
    if (rt.disposed) return;
    // A text or typography edit can discard the sheets without starting another impose.
    const current = () =>
      !rt.disposed && seq === rt.imposeSeq && get().activeVolumeId === volId && get().reimposeOwed;
    rt.imposeTimer = globalThis.setTimeout(() => {
      rt.imposeTimer = null;
      void (async () => {
        const c = get().client;
        if (!c || !current()) return;
        set({ compileState: 'imposing' });
        try {
          const imposed = await c.imposePdf(volId);
          if (!current()) return;
          const dropReading = get().memoryProfile === 'low_memory';
          set((s) => ({
            compiledPdfBytes: dropReading ? null : s.compiledPdfBytes,
            imposedOutput: imposed,
            reimposeOwed: false,
            activeSheetIndex: sheetIndex(s.activeSheetIndex, imposed),
            diagnostics:
              s.diagnostics && imposed.plan
                ? {
                    ...s.diagnostics,
                    signature_plan: imposed.plan,
                    estimated_spine_mm: resolveCompiledSpineMm(
                      s.volumeSettings?.compiled_spine_mm,
                      s.diagnostics.estimated_spine_mm,
                      imposed.plan.padded_pages,
                      caliperMm,
                    ),
                  }
                : s.diagnostics,
            compileState: 'ready',
          }));
        } catch (err) {
          if (!current()) return;
          set({ compileState: 'error' });
          h.reportProblem(err, null);
        }
      })();
    }, delayMs);
  };

  /** Re-reads `volumeSettings` after a compile so compiled TOC pages and signature plan replace estimates. */
  const refreshCompiledVolumeSettings = async (
    client: QuireClient,
    volId: number,
    stillActive: () => boolean,
  ) => {
    if (get().isPdfProject) return;
    const settings = await client.getVolumeSettings(volId);
    if (!stillActive()) return;
    set({ volumeSettings: h.withQueuedOptimistic(volId, settings) });
  };

  /**
   * Returns the active volume's diagnostics from a compile that matches the current project
   * state, compiling first when there is none. Every change that invalidates a compile clears
   * `diagnostics`, so diagnostics present once queued patches have flushed are current. Runs inside
   * the caller's `runAction`; returns null when `stillCurrent` turns false.
   */
  const compileIfStale = async (
    client: QuireClient,
    volId: number,
    stillCurrent: () => boolean,
    fetchPdf = true,
  ): Promise<BookDiagnostics | null> => {
    const existing = get().diagnostics;
    if (existing) return existing;
    const out = await compileVolume(client, volId, stillCurrent, fetchPdf);
    return out?.diagnostics ?? null;
  };

  /** Compiles the volume and stores its diagnostics and optional reading PDF; null once no longer current. */
  const compileVolume = async (
    client: QuireClient,
    volId: number,
    stillCurrent: () => boolean,
    fetchPdf = true,
    requestedPage?: number,
  ) => {
    const out = fetchPdf
      ? await client.compileBook(volId)
      : await client.compileBook(volId, { fetchPdf: false });
    if (!stillCurrent()) return null;
    const activeSpreadPage = requestedPage === undefined ? get().activeSpreadPage
      : Math.max(1, Math.min(requestedPage, out.diagnostics.total_pages));
    cacheCompiledVolume(
      rt.compiledByVol,
      volId,
      {
        diagnostics: out.diagnostics,
        compiledPdfBytes: out.pdfBytes,
        activeSpreadPage,
      },
      get().memoryProfile,
      get().isPdfProject,
    );
    set({
      diagnostics: out.diagnostics,
      activeSpreadPage,
      compiledPdfBytes: out.pdfBytes,
      imposedOutput: null,
      reimposeOwed: false,
    });
    await refreshCompiledVolumeSettings(client, volId, stillCurrent);
    return stillCurrent() ? out : null;
  };

  /**
   * A change that lands while an export compiles or imposes makes its result stale; the export
   * tries again this many times before it gives up.
   */
  const MAX_EXPORT_COMPILE_ROUNDS = 3;

  /**
   * Leaves current diagnostics in the store before an export decides on its preflight, compiling
   * with the usual pending state when they are missing or a change made them stale.
   */
  const ensureExportCompile = async (
    volId: number,
    stillCurrent: () => boolean,
    fetchPdf = true,
  ): Promise<'ready' | 'aborted' | 'interrupted'> => {
    for (let round = 0; round < MAX_EXPORT_COMPILE_ROUNDS; round += 1) {
      await h.waitForOutput();
      if (!stillCurrent()) return 'aborted';
      if (isCompileCurrent(get())) return 'ready';
      // Diagnostics present once patches have flushed are already current (for example under a
      // failed impose or an in-flight auto-impose), so settle error status without flashing a
      // redundant "Compiling" busy label.
      if (get().diagnostics !== null && !get().typographyPending) {
        if (get().compileState === 'error') set({ compileState: 'ready' });
        return 'ready';
      }
      const unchanged = h.captureOutput();
      const current = () => stillCurrent() && unchanged();
      set({ compileState: 'compiling' });
      const compiled = await runOutput(
        current,
        (client) => compileIfStale(client, volId, current, fetchPdf),
        deps.i18n.t('busy.compile', { id: volId }),
      );
      if (!compiled || !current()) {
        if (stillCurrent() && !unchanged()) {
          // A concurrent edit landed while compiling; loop to recompile from the newer state.
          continue;
        }
        if (stillCurrent()) set({ compileState: 'error' });
        return 'aborted';
      }
      set({ compileState: 'ready' });
    }
    await h.waitForOutput();
    if (!stillCurrent()) return 'aborted';
    if (isCompileCurrent(get()) || (get().diagnostics !== null && !get().typographyPending)) {
      if (get().compileState === 'error') set({ compileState: 'ready' });
      return 'ready';
    }
    return 'interrupted';
  };

  /**
   * True when the export preflight has something to show for `kind`: warnings it lists, or open
   * text drafts the file will leave out.
   */
  const exportPreflightDue = (
    kind: 'reading' | 'imposed',
    opts?: { includeDrafts?: boolean; delivery?: ExportPreflightDelivery },
  ) => {
    const s = get();
    if (opts?.includeDrafts !== false && selectTextDraftCount(s) > 0) return true;
    const activeVol = s.structure?.volumes.find((v) => v.volume_id === s.activeVolumeId);
    const volumeNodeIds = activeVol?.node_ids?.length ? new Set(activeVol.node_ids) : null;
    const imgWarns = activeImageWarnings(
      s.diagnostics,
      s.images,
      s.volumeSettings?.artwork_diagnostics,
      s.isPdfProject,
      volumeNodeIds,
    );
    const engineWarns = exportPreflightEngineWarnings(
      kind,
      {
        diagnostics: s.diagnostics,
        volumeSettings: s.volumeSettings,
        imposedOutput: selectCurrentSheets(s),
        selection: s,
      },
      deps.i18n,
      opts?.delivery,
    );
    return (
      (s.diagnostics?.short_trailing_pages.length ?? 0) > 0 ||
      (s.diagnostics?.widows_and_orphans.length ?? 0) > 0 ||
      imgWarns.length > 0 ||
      engineWarns.length > 0
    );
  };

  // A confirmation only covers the revision whose warnings the user inspected.
  let preflightCurrent: (() => boolean) | null = null;
  const openPreflight = (exportPreflight: ExportPreflightState) => {
    preflightCurrent = h.captureOutput();
    set({ exportPreflight });
  };

  const imposedDownloadName = (volId: number, delivery?: ExportPreflightDelivery) => {
    const { volumeSettings, structure } = get();
    return slugFile(
      volumeSettings?.title ?? structure?.title ?? 'book',
      imposedFilenameSuffix(volId, volumeSettings?.imposition, delivery),
    );
  };

  /** Shows the sheets and downloads `imposed`, the last step of an Imposed PDF export. */
  const deliverImposedPdf = (imposed: ImposedOutput, volId: number) => {
    if (get().ribbonTab !== 'impose') {
      get().switchCanvasView('imposed');
    } else {
      get().setCanvasView('imposed');
    }
    const fname = imposedDownloadName(volId);
    deps.triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
    set((cur) => ({ exportedImposedPdfCount: cur.exportedImposedPdfCount + 1 }));
    h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
  };

  /**
   * The imposed output an Imposed PDF export decided its preflight from, while the download may
   * reuse it: nothing replaced it and no re-impose is queued.
   */
  const reusableExportImposed = (held: HeldExportImposed | undefined): ImposedOutput | null => {
    if (
      !held ||
      !h.isStillActive(held.gen, held.volId) ||
      get().imposedOutput !== held.output ||
      get().reimposeOwed ||
      rt.imposeTimer !== null ||
      rt.pendingReimpose
    ) {
      return null;
    }
    return held.output;
  };

  /** Downloads one signature PDF or all signatures ZIP once preflight has passed or been confirmed. */
  const deliverSignatureExport = async (delivery: ExportPreflightDelivery) => {
    const gen = get().projectGen;
    const volId = get().activeVolumeId;
    await h.waitForOutput();
    if (!h.isStillActive(gen, volId)) return;
    const current = h.captureOutput();
    if (delivery.type === 'signature') {
      const { signatureIndex } = delivery;
      await runOutput(
        current,
        async (client) => {
          const compiles = get().diagnostics === null;
          const fetchPdf = get().canvasView !== 'imposed';
          if (!(await compileIfStale(client, volId, current, fetchPdf))) {
            return;
          }
          if (compiles) set({ compileState: 'ready' });
          const imposed = await client.imposePdf(volId, signatureIndex);
          if (!current()) return;
          const fname = imposedDownloadName(volId, delivery);
          deps.triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
          h.pushToast(
            'ok',
            deps.i18n.t('toast.downloadedSig', { sig: signatureIndex, filename: fname }),
          );
        },
        deps.i18n.t('busy.imposeSig', { sig: signatureIndex }),
      );
      return;
    }
    await runOutput(
      current,
      async (client) => {
        const compiles = get().diagnostics === null;
        const fetchPdf = get().canvasView !== 'imposed';
        if (!(await compileIfStale(client, volId, current, fetchPdf))) {
          return;
        }
        if (compiles) set({ compileState: 'ready' });
        const zipBytes = await client.exportAllSignaturesZip(volId);
        if (!current()) return;
        const fname = imposedDownloadName(volId, delivery);
        deps.triggerDownload(zipBytes, fname, 'application/zip');
        h.pushToast('ok', deps.i18n.t('toast.downloadedAllSigs', { filename: fname }));
      },
      deps.i18n.t('busy.imposeZip', { id: volId }),
    );
  };

  /** Compiles if stale and gates Signatures Map downloads through the imposed export preflight. */
  const requestSignatureExport = async (delivery: ExportPreflightDelivery) => {
    const reqSeq = ++rt.exportRequestSeq;
    const gen = get().projectGen;
    const volId = get().activeVolumeId;
    const current = () => h.isStillActive(gen, volId) && reqSeq === rt.exportRequestSeq;
    const fetchPdf = get().canvasView !== 'imposed' && get().memoryProfile !== 'low_memory';
    const compiled = await ensureExportCompile(volId, current, fetchPdf);
    if (compiled === 'aborted') return;
    if (compiled === 'interrupted') {
      h.pushToast('warn', deps.i18n.t('toast.exportInterrupted'));
      return;
    }
    // Signatures Map already renders the unsaved-drafts note inline above its download buttons;
    // open preflight there for craft/imposition warnings (and for drafts too from any other caller).
    const includeDrafts = get().activeModal?.kind !== 'signatures';
    if (exportPreflightDue('imposed', { includeDrafts, delivery })) {
      openPreflight({ kind: 'imposed', delivery });
    } else {
      await deliverSignatureExport(delivery);
    }
  };

  /** Downloads an export whose preflight passed or was confirmed. */
  const downloadExport = async ({ kind, imposed: held, delivery }: ExportPreflightState) => {
    if (delivery) {
      await deliverSignatureExport(delivery);
      return;
    }
    if (kind === 'reading') {
      if (!get().capabilities.can_typeset) return;
      await get().downloadReadingPdf();
      return;
    }
    const imposed = reusableExportImposed(held);
    if (imposed) {
      deliverImposedPdf(imposed, get().activeVolumeId);
    } else {
      await get().imposeActiveVolume(true);
    }
  };

  const actions: RenderSliceActions = {
    loadPreviewWindow: async (
      pageOffset: number,
      opts?: { maxPages?: number; targetSpreadPage?: number; fromSync?: boolean },
    ) => {
      const s = get();
      if (!s.client || !s.capabilities.can_preview_chapter) return;
      if (!opts?.fromSync) {
        rt.spreadNavSeq += 1;
        rt.lastNavSource = 'spread';
      }
      if (rt.previewDebounceTimer !== null) {
        globalThis.clearTimeout(rt.previewDebounceTimer);
        rt.previewDebounceTimer = null;
      }
      rt.previewFollowUp = null;
      const volId = s.activeVolumeId;
      const previewPick = selection.beginPreview({ volumeId: volId, checkNodeSeq: false });
      const nodeId = s.chapterPreview?.node_id ?? s.selectedNodeId ?? undefined;
      const previewPages = opts?.maxPages ?? MEMORY_PROFILE_VIEW[s.memoryProfile].previewPages;
      await h.withBusy(
        deps.i18n.t('busy.preview'),
        async () => {
          await h.runAction(async (c) => {
            const prev = await c.previewChapterSvg(
              volId,
              nodeId,
              previewPages,
              Math.max(0, pageOffset),
              true,
            );
            const start = (prev.page_offset ?? 0) + 1;
            const end = start + Math.max(1, prev.svgs?.length ?? prev.rendered_pages ?? 1) - 1;
            const target = opts?.targetSpreadPage ?? start;
            selection.showForPick(previewPick, {
              preview: prev,
              extra: { previewSpreadPage: Math.max(start, Math.min(target, end)) },
            });
          });
        },
        'preview',
      );
    },

    compileActiveVolume: async (opts?: { preservePage?: boolean }) => {
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      await h.waitForOutput();
      if (!h.isStillActive(gen, volId)) return null;
      const current = h.captureOutput();
      const preservePage = opts?.preservePage === true;
      const requestedPage = preservePage ? get().activeSpreadPage : 1;
      set({ compileState: 'compiling' });
      const res = await runOutput(
        current,
        async (client) => {
          const out = await compileVolume(client, volId, current, true, requestedPage);
          if (!out || !current()) return null;
          set({ compileState: 'ready' });
          rt.lastSyncedSpreadSeq = rt.spreadNavSeq;
          h.pushToast(
            'ok',
            deps.i18n.tp('toast.compiled', out.diagnostics.signature_plan.total_sheets, {
              id: volId,
              pages: out.diagnostics.total_pages,
            }),
          );
          return out.diagnostics;
        },
        deps.i18n.t('busy.compile', { id: volId }),
      );
      if (!res) finishInterrupted(current, gen, volId, 'compiling');
      return res;
    },

    imposeActiveVolume: async (download = false) => {
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      await h.waitForOutput();
      if (!h.isStillActive(gen, volId)) return null;
      // An explicit impose supersedes any debounced auto-impose (including one the flushed
      // patches just scheduled).
      if (rt.imposeTimer !== null) {
        globalThis.clearTimeout(rt.imposeTimer);
        rt.imposeTimer = null;
      }
      const impSeq = ++rt.imposeSeq;
      const unchanged = h.captureOutput();
      const current = () => unchanged() && impSeq === rt.imposeSeq;
      set({ compileState: 'imposing' });
      const res = await runOutput(
        current,
        async (client) => {
          const cur = get();
          const fetchPdf =
            !download &&
            cur.canvasView !== 'imposed' &&
            cur.ribbonTab !== 'impose' &&
            !cur.isPdfProject &&
            cur.memoryProfile !== 'low_memory';
          if (!(await compileIfStale(client, volId, current, fetchPdf))) return null;
          const imposed = await client.imposePdf(volId);
          if (!current()) return null;
          const settings = get().volumeSettings;
          const dropReading = get().memoryProfile === 'low_memory';
          set((s) => ({
            // Drop the reading PDF from React/pdf.js while viewing imposed sheets to halve JS RAM.
            compiledPdfBytes: dropReading ? null : s.compiledPdfBytes,
            imposedOutput: imposed,
            reimposeOwed: false,
            diagnostics:
              s.diagnostics && imposed.plan
                ? {
                    ...s.diagnostics,
                    signature_plan: imposed.plan,
                    estimated_spine_mm: resolveCompiledSpineMm(
                      s.volumeSettings?.compiled_spine_mm,
                      s.diagnostics.estimated_spine_mm,
                      imposed.plan.padded_pages,
                      settings?.paper_caliper_mm ?? DEFAULT_PAPER_CALIPER_MM,
                    ),
                  }
                : s.diagnostics,
            compileState: 'ready',
            activeSheetIndex: sheetIndex(s.activeSheetIndex, imposed),
          }));
          // Switch to Sheets when requested directly (download or while still on the Impose tab / PDF),
          // without yanking the user back if they switched away to Typeset or Edit mid-impose.
          const after = get();
          if (download) {
            deliverImposedPdf(imposed, volId);
          } else if (
            after.ribbonTab === 'impose' ||
            after.canvasView === 'imposed' ||
            after.isPdfProject
          ) {
            get().setCanvasView('imposed');
          }
          return imposed;
        },
        deps.i18n.t('busy.impose', { id: volId }),
      );
      if (!res && impSeq === rt.imposeSeq) finishInterrupted(current, gen, volId, 'imposing');
      return res;
    },

    downloadSignaturePdf: (signatureIndex: number) =>
      requestSignatureExport({ type: 'signature', signatureIndex }),

    downloadAllSignaturesZip: () => requestSignatureExport({ type: 'all_signatures_zip' }),

    downloadTestPrint: async (opts: { page: number; imposedSheet: boolean; nodeId?: number }) => {
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      await h.waitForOutput();
      if (!h.isStillActive(gen, volId)) return null;
      const current = h.captureOutput();
      return runOutput(
        current,
        async (client) => {
          const proof = await client.exportTestPrintPdf(volId, opts);
          if (!current()) return null;
          const s = get();
          const kindTag = opts.imposedSheet ? 'test-sheet' : 'test-page';
          const filename = slugFile(
            s.volumeSettings?.title ?? s.structure?.title ?? 'book',
            `vol${volId}-${kindTag}-p${Math.max(1, opts.page)}.pdf`,
          );
          // Only the proof knows which neighboring pages landed on a sample sheet.
          const warnings = countedWarnings(proof.structured_warnings)
            .map((warning) => formatStructuredWarningAtPage(warning, deps.i18n));
          deps.triggerDownload(proof.bytes, filename, 'application/pdf');
          if (warnings.length) {
            const note = deps.i18n.tp('status.warnings', warnings.length);
            h.pushToast('warn', deps.i18n.t('toast.exportedArchiveWithWarning', { filename, note }));
          } else {
            h.pushToast('ok', deps.i18n.t('toast.downloadedTestPrint', { filename }));
          }
          return { filename, warnings };
        },
        deps.i18n.t('busy.testPrint'),
      );
    },

    downloadReadingPdf: async () => {
      if (!get().capabilities.can_typeset) return;
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      await h.waitForOutput();
      if (!h.isStillActive(gen, volId)) return;
      const current = h.captureOutput();
      // Compiled bytes in state are cleared on every settings change, so non-null bytes are current.
      // In low_memory mode, compiledPdfBytes is dropped while viewing sheets even though the
      // engine still holds the compiled PDF; fetch it directly before falling back to a recompile.
      let bytes = get().compiledPdfBytes;
      if (!bytes && get().diagnostics) {
        const client = get().client;
        if (client?.getCompiledPdf) {
          try {
            const fetched = await client.getCompiledPdf(volId);
            if (!current()) return;
            bytes = fetched;
            if (get().memoryProfile !== 'low_memory') {
              set({ compiledPdfBytes: fetched });
            }
          } catch {
            // Engine cache may have been evicted; fall back to a fresh compile below.
            if (!current()) return;
          }
        }
      }
      if (!bytes) {
        set({ compileState: 'compiling' });
        const compiled = await runOutput(
          current,
          (client) => compileVolume(client, volId, current),
          deps.i18n.t('busy.compile', { id: volId }),
        );
        if (!compiled?.pdfBytes || !current()) {
          finishInterrupted(current, gen, volId, 'compiling');
          return;
        }
        set({ compileState: 'ready' });
        bytes = compiled.pdfBytes;
      }
      if (!current()) return;
      const s = get();
      const fname = slugFile(
        s.volumeSettings?.title ?? s.structure?.title ?? 'book',
        `vol${volId}-reading.pdf`,
      );
      deps.triggerDownload(bytes, fname, 'application/pdf');
      h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
    },

    downloadCalibrationSheet: async () => {
      const { projectGen, activeVolumeId } = get();
      await h.waitForOutput();
      if (!h.isStillActive(projectGen, activeVolumeId)) return;
      const current = h.captureOutput();
      await runOutput(current, async (client) => {
        const s = get();
        const bytes = await client.calibrationSheetPdf(s.structure ? s.activeVolumeId : undefined);
        if (!current()) return;
        const sheetTag = sheetSizeSlug(s.volumeSettings?.imposition);
        const fname = `quire-calibration-${sheetTag}.pdf`;
        deps.triggerDownload(bytes, fname, 'application/pdf');
        h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
      });
    },

    jumpToPageChapter: async (pageNumber: number) => {
      const diagnostics = get().diagnostics;
      const special = diagnostics?.special_pages?.find((sp) => sp.page === pageNumber);
      if (special) {
        if (special.kind === 'title_page') {
          get().setPageDesignTarget({ kind: 'title_page' });
          return;
        }
        if (special.kind === 'divider_page' && special.node_id !== undefined) {
          get().setPageDesignTarget({
            kind: 'divider_page',
            nodeId: special.node_id,
            title: special.title,
          });
          return;
        }
        if (special.kind === 'added_page' && special.added_page_id) {
          get().setPageDesignTarget({ kind: 'added_page', id: special.added_page_id });
          return;
        }
        if (special.kind === 'end_page') {
          get().setPageDesignTarget({ kind: 'end_page' });
          return;
        }
      }
      const match = diagnostics?.chapters.find(
        (c) => pageNumber >= c.start_page && pageNumber <= c.end_page,
      );
      if (match) {
        await internals.openChapterForPage(
          match.node_id,
          pageNumber,
          match.start_page,
          match.end_page,
        );
      }
    },

    requestExportPdf: async (kind: 'reading' | 'imposed') => {
      if (kind === 'reading' && !get().capabilities.can_typeset) return;
      const reqSeq = ++rt.exportRequestSeq;
      // The export is of the book and volume open when it was asked for; a change while the
      // queued patches flush ends it.
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      const current = () => h.isStillActive(gen, volId) && reqSeq === rt.exportRequestSeq;
      // The preflight decides from a compile of the state being exported, never from a missing
      // or stale one.
      for (let round = 0; round < MAX_EXPORT_COMPILE_ROUNDS; round += 1) {
        const fetchPdf =
          kind === 'reading' ||
          (get().canvasView !== 'imposed' && get().memoryProfile !== 'low_memory');
        const compiled = await ensureExportCompile(volId, current, fetchPdf);
        if (compiled === 'aborted') return;
        if (compiled === 'interrupted') {
          h.pushToast('warn', deps.i18n.t('toast.exportInterrupted'));
          return;
        }
        const preflight: ExportPreflightState = { kind };
        if (kind === 'imposed') {
          // Imposed warnings (scaled pages, page range) come from imposing the current compile.
          const imposed = await get().imposeActiveVolume(false);
          if (!imposed || !current()) return;
          // A change during the impose cleared the compile or replaced the sheets: decide again.
          if (!get().diagnostics || get().imposedOutput !== imposed) continue;
          preflight.imposed = { output: imposed, gen, volId };
        }
        if (exportPreflightDue(kind)) {
          openPreflight(preflight);
        } else {
          await downloadExport(preflight);
        }
        return;
      }
      if (current()) {
        h.pushToast('warn', deps.i18n.t('toast.exportInterrupted'));
      }
    },

    confirmExportPreflight: async () => {
      const { exportPreflight: preflight } = get();
      if (!preflight) return;
      await h.waitForOutput();
      if (get().exportPreflight !== preflight) return;
      if (!preflightCurrent?.() || !get().diagnostics) {
        get().cancelExportPreflight();
        h.pushToast('warn', deps.i18n.t('toast.exportInterrupted'));
        return;
      }
      const state = get();
      const { diagnostics, volumeSettings } = state;
      if (diagnostics?.image_warnings.some(isOversizedImage)) return;
      const warnings = exportPreflightEngineWarnings(
        preflight.kind,
        {
          diagnostics, volumeSettings, imposedOutput: selectCurrentSheets(state), selection: state,
        },
        deps.i18n,
        preflight.delivery,
      );
      if (warnings.some((w) => blocksPrint(w, preflight.delivery))) return;
      get().cancelExportPreflight();
      await downloadExport(preflight);
    },

    cancelExportPreflight: () => {
      preflightCurrent = null;
      set({ exportPreflight: null });
    },
  };

  return {
    actions,
    refreshQuickPreview,
    previewSettled,
    scheduleQuickPreview,
    invalidateCompiled,
    scheduleAutoImpose,
  };
}
