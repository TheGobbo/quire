import type { BookDiagnostics } from '@/client/generated/core';
import { formatStructuredWarningAtPage, toStructuredList } from '@/client/humanizeError';
import type { ImposedOutput, QuireClient } from '@/client/types';
import {
  chapterOnPage,
  compileLandingPage,
  resolveImposedSheetTarget,
  selectionPageInput,
  sourcePagesOnSheet,
} from '@/features/canvas/readingSync';
import { signatureRange } from '@/features/canvas/signatureRuns';
import { decodeOutputSide, encodeOutputSide } from '@/features/canvas/spreadMath';
import { countedWarnings } from '@/features/panels/inspectorWarnings';
import { preflightSources, printPreflight } from '@/features/panels/printPreflight';
import { comparingPageBreaks } from '@/features/tutorial/steps';
import { chapterLocation } from '@/state/structureTree';
import {
  cacheCompiledVolume,
  imposedFilenameSuffix,
  MEMORY_PROFILE_VIEW,
  selectCurrentSheets,
  sheetSizeSlug,
  slugFile,
} from './helpers';
import { renderedSheets, sheetIndex, showSheets, type RenderedSheets } from './renderedSheets';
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

// mirrors crates/quire-core/src/structure/mod.rs (estimate_spine_thickness_mm)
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
  | 'setActiveSheetIndex'
  | 'jumpToSignature'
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
  cancelQueuedPreview: StoreInternals['cancelQueuedPreview'];
  refreshQuickPreview: StoreInternals['refreshQuickPreview'];
  previewSettled: StoreInternals['previewSettled'];
  scheduleQuickPreview: StoreInternals['scheduleQuickPreview'];
  invalidateCompiled: StoreInternals['invalidateCompiled'];
  scheduleAutoImpose: StoreInternals['scheduleAutoImpose'];
} {
  const askPreview = (volId: number, nodeId: number | null) => ({
    volId,
    nodeId,
    pick: selection.snapshot(),
  });
  type PreviewAsk = ReturnType<typeof askPreview>;
  let previewTimer: ReturnType<typeof setTimeout> | null = null;
  let previewInFlight = false;
  let followUp: PreviewAsk | null = null;

  /** Callers of `previewSettled`, let go when the render loop ends or the store is disposed. */
  const settleWaiters: Array<() => void> = [];
  const releaseSettleWaiters = () => {
    for (const resolve of settleWaiters.splice(0)) resolve();
  };

  const previewSettled = (): Promise<void> => {
    if (!previewInFlight || rt.disposed) return Promise.resolve();
    return new Promise<void>((resolve) => settleWaiters.push(resolve));
  };

  /** The node asked for, or what is selected now once the user has picked since. */
  const currentTarget = (ask: PreviewAsk): PreviewAsk =>
    selection.isPickCurrent(ask.pick)
      ? ask
      : askPreview(get().activeVolumeId, get().selectedNodeId);

  const publishPreviewPending = () => {
    const quickPreviewPending = previewInFlight || previewTimer !== null;
    if (get().quickPreviewPending !== quickPreviewPending) set({ quickPreviewPending });
  };

  // A direct page request supersedes any queued render of the opening window.
  const cancelQueuedPreview = () => {
    if (previewTimer !== null) globalThis.clearTimeout(previewTimer);
    previewTimer = null;
    followUp = null;
    publishPreviewPending();
  };

  const renderPreview = async (ask: PreviewAsk) => {
    const { client, capabilities } = get();
    if (!client || !capabilities.can_preview_chapter || rt.disposed) {
      cancelQueuedPreview();
      return;
    }
    if (previewTimer !== null) globalThis.clearTimeout(previewTimer);
    previewTimer = null;
    if (previewInFlight) {
      followUp = ask;
      return;
    }
    previewInFlight = true;
    publishPreviewPending();
    let nextReq: PreviewAsk | null = ask;
    try {
      while (nextReq) {
        // An ask waits for a debounce or an earlier render; a pick made meanwhile wins.
        const current = currentTarget(nextReq);
        nextReq = null;
        const previewPick = selection.beginPreview({
          volumeId: current.volId,
          pick: current.pick,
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
              previewSpreadPage: s.chapterPreview?.node_id === prev.node_id
                ? Math.max(start, Math.min(s.previewSpreadPage, end))
                : start,
            }),
          });
        } catch (err) {
          // The edit succeeded. Only report a failure that leaves the current pick without pages.
          if (!rt.disposed && selection.isPickCurrent(previewPick) &&
              !get().chapterPreview && !followUp && previewTimer === null) {
            h.reportProblem(err, deps.i18n.t('busy.preview'));
          }
        }
        if (followUp) {
          nextReq = followUp;
          followUp = null;
        }
        if (rt.disposed) releaseSettleWaiters();
      }
    } finally {
      previewInFlight = false;
      publishPreviewPending();
      releaseSettleWaiters();
    }
  };

  const refreshQuickPreview = (volId: number, nodeId: number | null) =>
    renderPreview(askPreview(volId, nodeId));

  const scheduleQuickPreview = (volId: number, nodeId: number | null, delayMs = 140) => {
    if (rt.disposed || !get().capabilities.can_preview_chapter) return;
    if (previewTimer !== null) globalThis.clearTimeout(previewTimer);
    const ask = askPreview(volId, nodeId);
    previewTimer = globalThis.setTimeout(() => {
      previewTimer = null;
      void renderPreview(ask);
    }, delayMs);
    publishPreviewPending();
  };

  // Labels and file names follow the optimistic ribbon immediately. Until
  // the engine settles, no earlier render can be delivered under those labels.
  const captureOutput = () => {
    const current = h.captureOutput();
    return () => current() && !h.hasPendingPatches();
  };

  // A command can leave the ribbon before the first engine call. Keep that
  // interval observable without changing the status of the current printed pages.
  const waitForPrint = async (current: () => boolean = () => true) => {
    const { projectGen } = get();
    set((s) => ({ printPreparations: s.printPreparations + 1 }));
    try {
      return await preparePrint(current);
    } finally {
      if (get().projectGen === projectGen) set((s) => ({ printPreparations: s.printPreparations - 1 }));
    }
  };

  const preparePrint = async (current: () => boolean) => {
    await h.waitForOutput();
    if (!current() || !(await internals.ensureBookSelection()) || !current()) return false;
    // A cached reading PDF or held preflight could otherwise bypass the native
    // session entirely after another window replaced a font or illustration.
    if (get().capabilities.can_typeset && get().client?.checkLibrary) {
      const checked = await runOutput(current, async (client) => {
        await client.checkLibrary?.();
        return true;
      });
      if (!checked || !current()) return false;
    }
    return await internals.ensureLayoutSettings() && !h.hasPendingPatches();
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
    else if (h.isStillActive(gen, volId) && get().compileState === pending) {
      set({ compileState: get().diagnostics ? 'ready' : 'idle' });
    }
  };

  const invalidateCompiled = async (
    refreshPreview = true,
    volId = get().activeVolumeId,
    nodeId = get().selectedNodeId,
  ) => {
    h.invalidateOutput();
    if (rt.navAuthority?.volumeId === volId) {
      if (rt.navAuthority.kind === 'spread' || rt.navAuthority.kind === 'imposed') {
        rt.navAuthority = null;
      } else {
        rt.navAuthority.synced.spread = rt.navAuthority.kind === 'preview';
        rt.navAuthority.synced.imposed = false;
      }
    }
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

  const readingBlockForState = () => {
    const s = get();
    const leafId = s.selectedNodeId !== null
      ? chapterLocation(s.structure, s.selectedNodeId).leafId
      : s.activeChapter?.node_id ?? null;
    return leafId !== null ? (rt.textReadingBlockByNode.get(leafId) ?? 0) : 0;
  };

  /** Compiles the volume and stores its diagnostics and optional reading PDF; null once no longer current. */
  const compileVolume = async (
    client: QuireClient,
    volId: number,
    stillCurrent: () => boolean,
    fetchPdf = true,
    opts?: { preservePage?: boolean },
  ) => {
    const out = fetchPdf
      ? await client.compileBook(volId)
      : await client.compileBook(volId, { fetchPdf: false });
    if (!stillCurrent()) return null;
    const s = get();
    const auth = rt.navAuthority?.volumeId === volId ? rt.navAuthority : null;
    const usePreview = auth?.kind === 'preview';
    const useBlock = auth === null || auth.kind === 'text';
    const activeSpreadPage = compileLandingPage({
      ...selectionPageInput(s, {
        diagnostics: out.diagnostics,
        readingBlock: useBlock ? readingBlockForState() : 0,
        includePreviewOffset: usePreview,
      }),
      volumeId: volId,
      activeSpreadPage: s.activeSpreadPage,
      preservePage: opts?.preservePage ?? false,
      openingUntouched: rt.bookOpeningUntouched,
    });
    cacheCompiledVolume(
      rt.compiledByVol,
      volId,
      {
        diagnostics: out.diagnostics,
        compiledPdfBytes: out.pdfBytes,
        activeSpreadPage,
      },
      s.memoryProfile,
      s.isPdfProject,
    );
    if (rt.lastImposedMeta?.volumeId === volId) rt.lastImposedMeta = null;
    set({
      diagnostics: out.diagnostics,
      activeSpreadPage,
      compiledPdfBytes: out.pdfBytes,
      imposedOutput: null,
      reimposeOwed: false,
    });
    if (auth?.kind === 'preview') {
      rt.navAuthority = {
        kind: 'spread',
        volumeId: volId,
        synced: { edit: auth.synced.edit, spread: true, imposed: false },
      };
    } else if (auth && (auth.kind === 'text' || auth.kind === 'chapter_pick')) {
      auth.synced.spread = true;
      auth.synced.imposed = false;
    }
    await refreshCompiledVolumeSettings(client, volId, stillCurrent);
    return stillCurrent() ? out : null;
  };

  type PrintApproval = ReturnType<RuntimeHelpers['capturePrintRequest']>;
  const interrupted = () => h.pushToast('warn', deps.i18n.t('toast.exportInterrupted'));

  // Bind the click before waiting. Once its writes settle, bind the actual
  // rendered revision too, through review and delivery of the file.
  const withPrintRequest = async <T>(
    run: (approval: PrintApproval) => Promise<T>,
    sequence?: number,
  ) => {
    const requested = h.capturePrintRequest();
    const latest = () => sequence === undefined || sequence === rt.exportRequestSeq;
    const pending = () => latest() && requested.current();
    const ready = await waitForPrint(pending);
    const unchanged = captureOutput();
    const active = () => latest() && requested.active();
    const current = () => pending() && unchanged();
    const result = ready && current() ? await run({ active, current }) : null;
    if (active() && !current()) interrupted();
    return result;
  };

  const ensureExportCompile = async (
    volId: number, current: () => boolean, fetchPdf: boolean,
  ) => {
    // A failed impose can leave current diagnostics and a usable reading PDF.
    if (get().diagnostics) {
      if (get().compileState === 'error') set({ compileState: 'ready' });
      return true;
    }
    const gen = get().projectGen;
    set({ compileState: 'compiling' });
    const compiled = await runOutput(
      current,
      (client) => compileIfStale(client, volId, current, fetchPdf),
      deps.i18n.t('busy.compile', { id: volId }),
    );
    if (!compiled || !current()) {
      finishInterrupted(current, gen, volId, 'compiling');
      return false;
    }
    set({ compileState: 'ready' });
    return true;
  };

  const reviewExport = (preflight: ExportPreflightState) => {
    const sources = preflightSources(get());
    const { count, blocked } = printPreflight(preflight, sources, deps.i18n);
    // The Signatures dialog already lists drafts beside its download controls.
    const showDrafts = !preflight.delivery || get().activeModal?.kind !== 'signatures';
    // The whole sheets PDF always shows the print choices it was made with before it downloads.
    const sheets = preflight.kind === 'imposed' && !preflight.delivery;
    return { blocked, due: sheets || count > 0 || (showDrafts && sources.textDraftCount > 0) };
  };

  // A confirmation only covers the revision whose warnings the user inspected.
  let preflightApproval: PrintApproval | null = null;
  const openPreflight = (exportPreflight: ExportPreflightState, approval: PrintApproval) => {
    preflightApproval = approval;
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
    // A dialog the user opened while the file was being made keeps its tab and the view behind it.
    if (!get().activeModal) {
      if (get().ribbonTab !== 'print') get().switchCanvasView('imposed');
      else get().setCanvasView('imposed');
    }
    const fname = imposedDownloadName(volId);
    deps.triggerDownload(imposed.pdfBytes, fname, 'application/pdf');
    set((cur) => ({ exportedImposedPdfCount: cur.exportedImposedPdfCount + 1 }));
    h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
  };

  /**
   * The imposed output an Imposed PDF export decided its preflight from, while the download may
   * reuse it: nothing replaced or superseded it and no re-impose is queued.
   */
  const reusableExportImposed = (held: HeldExportImposed | undefined): ImposedOutput | null => {
    if (
      !held ||
      !h.isStillActive(held.gen, held.volId) ||
      selectCurrentSheets(get()) !== held.output ||
      rt.imposeTimer !== null ||
      rt.pendingReimpose
    ) {
      return null;
    }
    return held.output;
  };

  // Flattening a particular annotation or placing a single signature can
  // surface warnings the full-book preview never saw. Review the exact bytes.
  const renderSignatures = (
    delivery: ExportPreflightDelivery, volId: number, current: () => boolean,
  ) => {
    return runOutput(
      current,
      async (client) => {
        if (delivery.type === 'all_signatures_zip') return client.exportAllSignaturesZip(volId);
        const imposed = await client.imposePdf(volId, delivery.signatureIndex);
        return {
          bytes: imposed.pdfBytes,
          structured_warnings: toStructuredList(imposed.structured_warnings, imposed.warnings),
        };
      },
      delivery.type === 'signature'
        ? deps.i18n.t('busy.imposeSig', { sig: delivery.signatureIndex })
        : deps.i18n.t('busy.imposeZip', { id: volId }),
    );
  };

  const deliverReadingPdf = async (current: () => boolean) => {
    const { projectGen: gen, activeVolumeId: volId } = get();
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
  };

  /** Downloads an export whose preflight passed or was confirmed. */
  const downloadExport = async (
    { kind, imposed: held, delivery }: ExportPreflightState, current: () => boolean,
  ) => {
    if (delivery) {
      if (!delivery.file) return;
      const filename = imposedDownloadName(get().activeVolumeId, delivery);
      const single = delivery.type === 'signature';
      deps.triggerDownload(delivery.file.bytes, filename, single ? 'application/pdf' : 'application/zip');
      h.pushToast('ok', single
        ? deps.i18n.t('toast.downloadedSig', { sig: delivery.signatureIndex, filename })
        : deps.i18n.t('toast.downloadedAllSigs', { filename }));
      return;
    }
    if (kind === 'reading') {
      if (!get().capabilities.can_typeset) return;
      await deliverReadingPdf(current);
      return;
    }
    const imposed = reusableExportImposed(held);
    if (imposed) {
      deliverImposedPdf(imposed, get().activeVolumeId);
    } else {
      interrupted();
    }
  };

  let sheetNavigation = 0;

  // Rendering belongs to the current book revision. Each consumer keeps its own
  // approval or navigation intent, even when it joins a render already under way.
  let rendering: {
    current: () => boolean;
    result: Promise<RenderedSheets | null>;
  } | null = null;

  const imposePrepared = async (automatic = false) => {
    if (rendering?.current()) return rendering.result;
    const { projectGen: gen, activeVolumeId: volId } = get();
    // An explicit impose supersedes any debounced auto-impose (including one the flushed
    // patches just scheduled).
    if (rt.imposeTimer !== null) {
      globalThis.clearTimeout(rt.imposeTimer);
      rt.imposeTimer = null;
    }
    const impSeq = ++rt.imposeSeq;
    let settingsVersion: number | undefined;
    const unchanged = captureOutput();
    const current = () =>
      unchanged() &&
      impSeq === rt.imposeSeq &&
      (settingsVersion === undefined ||
        (get().volumeSettings?.volume_id === volId &&
          get().volumeSettings?.state_version === settingsVersion));
    set({ compileState: 'imposing' });
    const result = runOutput(
      current,
      async (client) => {
        const cur = get();
        const fetchPdf =
          cur.canvasView !== 'imposed' &&
          cur.ribbonTab !== 'print' &&
          !cur.isPdfProject &&
          cur.memoryProfile !== 'low_memory';
        if (!(await compileIfStale(client, volId, current, fetchPdf))) return null;
        const settings = get().volumeSettings;
        if (!settings) return null;
        // The compile can bring the shown settings up to date after an edit that did not reread
        // them. From here on, a newer version means a write committed during the render.
        settingsVersion = settings.state_version;
        if (!current()) return null;
        // Capture prior sheets before the async imposition call and fall back to lightweight
        // `rt.lastImposedMeta` so Low Memory `imposedOutput` release (whether during an auto-impose
        // debounce before `imposePrepared` starts or mid-flight) never drops the Print sheet remap.
        const startSheets = get().imposedOutput;
        const imposed = renderedSheets(settings, await client.imposePdf(volId));
        if (!current()) return null;
        const dropReading = get().memoryProfile === 'low_memory';
        const authBeforeSet = rt.navAuthority?.volumeId === volId ? rt.navAuthority : null;
        const currentPrior = get().imposedOutput;
        const fallbackPrior =
          startSheets ?? (rt.lastImposedMeta?.volumeId === volId ? rt.lastImposedMeta : null);
        const effectivePrior =
          currentPrior ?? (authBeforeSet?.kind === 'imposed' ? fallbackPrior : null);
        const priorPhysical = effectivePrior?.plan
          ? decodeOutputSide(
              get().activeSheetIndex,
              effectivePrior.plan.total_sheets,
              effectivePrior.imposition.duplex_mode,
              effectivePrior.imposition.reverse_manual_backs,
            )
          : null;
        const priorSidePages = effectivePrior?.plan
          ? sourcePagesOnSheet(
              effectivePrior.plan,
              get().activeSheetIndex,
              effectivePrior.imposition.duplex_mode,
              effectivePrior.imposition.reverse_manual_backs,
            ).sidePages
          : null;
        const readingBlock = readingBlockForState();
        let outcome = { remapped: false, sheetResolved: false };
        set((s) => ({
          // Drop the reading PDF from React/pdf.js while viewing imposed sheets to halve JS RAM.
          compiledPdfBytes: dropReading ? null : s.compiledPdfBytes,
          ...showSheets(s, imposed, {
            readingBlock,
            navAuthority: rt.navAuthority,
            bookOpeningUntouched: rt.bookOpeningUntouched,
            priorSheets: authBeforeSet?.kind === 'imposed' ? fallbackPrior : null,
            onResolved: (res) => {
              outcome = res;
            },
          }),
          diagnostics:
            s.diagnostics && imposed.plan
              ? {
                  ...s.diagnostics,
                  signature_plan: imposed.plan,
                  estimated_spine_mm: resolveCompiledSpineMm(
                    s.volumeSettings?.compiled_spine_mm,
                    s.diagnostics.estimated_spine_mm,
                    imposed.plan.padded_pages,
                    settings.paper_caliper_mm,
                  ),
                }
              : s.diagnostics,
          compileState: 'ready',
        }));
        if (imposed.plan) {
          rt.lastImposedMeta = {
            volumeId: volId,
            plan: imposed.plan,
            imposition: imposed.imposition,
            outputPdfPages: imposed.outputPdfPages,
            stale: false,
          };
        }
        const after = get();
        const auth = rt.navAuthority?.volumeId === volId ? rt.navAuthority : null;
        if (!outcome.remapped) {
          if (auth && outcome.sheetResolved && imposed.plan && after.diagnostics) {
            auth.synced.imposed = true;
            auth.synced.spread = true;
          }
          const cached = rt.compiledByVol.get(volId);
          if (cached) cached.activeSpreadPage = after.activeSpreadPage;
        } else if (auth?.kind === 'imposed' && imposed.plan) {
          if (outcome.sheetResolved) auth.synced.imposed = true;
          // If the new print pass moved to a different physical sheet/side or changed the printed
          // pages on the displayed side (e.g. duplex back -> fronts_only front, or page_range),
          // invalidate prior Spread/Text sync so those views follow the new side.
          const nextPhysical = decodeOutputSide(
            after.activeSheetIndex,
            imposed.plan.total_sheets,
            imposed.imposition.duplex_mode,
            imposed.imposition.reverse_manual_backs,
          );
          const nextSidePages = sourcePagesOnSheet(
            imposed.plan,
            after.activeSheetIndex,
            imposed.imposition.duplex_mode,
            imposed.imposition.reverse_manual_backs,
          ).sidePages;
          const sidePagesChanged =
            priorSidePages !== null &&
            (priorSidePages.length !== nextSidePages.length ||
              priorSidePages.some((p, i) => p !== nextSidePages[i]));
          if (
            (priorPhysical !== null &&
              (priorPhysical.sheetNum !== nextPhysical.sheetNum ||
                priorPhysical.side !== nextPhysical.side)) ||
            sidePagesChanged
          ) {
            auth.synced.spread = false;
            auth.synced.edit = false;
          }
          // If the user already switched to Design or Manuscript while re-imposition was pending,
          // resolve and commit the displayed sheet's page/chapter now that sheets have settled.
          if (!after.isPdfProject && after.diagnostics) {
            if (after.canvasView === 'spread' && !auth.synced.spread) {
              const target = resolveImposedSheetTarget(
                after.diagnostics,
                imposed,
                after.activeSheetIndex,
                null,
              );
              if (target) {
                if (target.page !== after.activeSpreadPage) set({ activeSpreadPage: target.page });
                auth.synced.spread = true;
                const cached = rt.compiledByVol.get(volId);
                if (cached) cached.activeSpreadPage = target.page;
              }
            } else if (after.canvasView === 'edit' && !auth.synced.edit) {
              const target = resolveImposedSheetTarget(
                after.diagnostics,
                imposed,
                after.activeSheetIndex,
                null,
              );
              if (target?.chapterHit) {
                void internals.openChapterForPage(
                  target.chapterHit.chapter.node_id,
                  target.chapterHit.page,
                  target.chapterHit.chapter.start_page,
                  target.chapterHit.chapter.end_page,
                  { switchView: false, authToAck: auth },
                );
              }
            }
          }
        }
        return imposed;
      },
      automatic ? undefined : deps.i18n.t('busy.impose', { id: volId }),
    );
    rendering = { current, result };
    try {
      const imposed = await result;
      if (!imposed && impSeq === rt.imposeSeq) {
        finishInterrupted(current, gen, volId, 'imposing');
        // A write can interrupt the render and then leave the same book on screen.
        if (!current() && h.isStillActive(gen, volId) && get().reimposeOwed) scheduleAutoImpose(volId, 0);
      }
      return imposed;
    } finally {
      if (rendering?.result === result) rendering = null;
    }
  };

  const scheduleAutoImpose = (volId: number, delayMs = 160) => {
    if (rt.imposeTimer !== null) globalThis.clearTimeout(rt.imposeTimer);
    if (rt.disposed) return;
    const seq = rt.imposeSeq;
    const refresh = async () => {
      // Wait for writes already in progress without submitting a reopened Options dialog.
      await h.waitForPendingPatches({ releaseStaged: false });
      const state = get();
      // An edit can retire the last PDF without starting another imposition.
      if (rt.disposed || seq !== rt.imposeSeq || state.activeVolumeId !== volId ||
          !state.reimposeOwed || h.hasPendingPatches()) return;
      await imposePrepared(true);
    };
    rt.imposeTimer = globalThis.setTimeout(() => {
      rt.imposeTimer = null;
      void refresh();
    }, delayMs);
  };

  // A preview can finish while a consumer waits for the library or queued settings.
  // Only work overlapping that request can supply the result after the wait.
  const observeSheetWork = () => {
    const seq = rt.imposeSeq;
    const pending = rendering?.current;
    return () => {
      const state = get();
      if (state.compileState !== 'ready' || (seq === rt.imposeSeq && !pending?.())) return null;
      return selectCurrentSheets(state);
    };
  };

  const requestExport = async (kind: 'reading' | 'imposed', delivery?: ExportPreflightDelivery) => {
    const completed = observeSheetWork();
    if (kind === 'reading' && !get().capabilities.can_typeset) return;
    await withPrintRequest(async (approval) => {
      const { current } = approval;
      const { activeVolumeId: volId, projectGen: gen } = get();
      // A concurrent preview can replace the sheets. Retry only for the same request.
      const maxRounds = 3;
      for (let round = 0; round < maxRounds; round += 1) {
        const fetchPdf = kind === 'reading' ||
          (get().canvasView !== 'imposed' && get().memoryProfile !== 'low_memory');
        if (!(await ensureExportCompile(volId, current, fetchPdf)) || !current()) return;
        const preflight: ExportPreflightState = { kind, delivery };
        // A changed setting can leave fewer signatures than when the download was asked for:
        // the Signatures dialog maps the ones the book has now.
        const signatures = get().diagnostics?.signature_plan.sheets_per_sig.length;
        if (delivery?.type === 'signature' && signatures !== undefined && delivery.signatureIndex > signatures) {
          // Never replace a dialog the user opened while the book was being made.
          const open = get().activeModal?.kind;
          if (open && open !== 'signatures') interrupted();
          else get().setSignaturesDialogOpen(true, { view: 'map' });
          return;
        }
        if (delivery) {
          if (reviewExport(preflight).blocked) {
            openPreflight(preflight, approval);
            return;
          }
          const file = await renderSignatures(delivery, volId, current);
          if (!file || !current()) return;
          preflight.delivery = { ...delivery, file };
        } else if (kind === 'imposed') {
          const imposed = (round === 0 ? completed() : null) ?? await imposePrepared();
          if (!imposed || !current()) return;
          if (!get().diagnostics || get().imposedOutput !== imposed) continue;
          preflight.imposed = { output: imposed, gen, volId };
        }
        if (reviewExport(preflight).due) openPreflight(preflight, approval);
        else await downloadExport(preflight, current);
        return;
      }
      interrupted();
    }, ++rt.exportRequestSeq);
  };

  const actions: RenderSliceActions = {
    loadPreviewWindow: async (pageOffset, opts) => {
      const s = get();
      if (!s.client || !s.capabilities.can_preview_chapter) return;
      cancelQueuedPreview();
      const volId = s.activeVolumeId;
      const previewPick = selection.beginPreview({ volumeId: volId, checkNodeSeq: !!opts?.forSelection });
      const nodeId = (opts?.forSelection ? s.selectedNodeId : s.chapterPreview?.node_id ?? s.selectedNodeId) ?? undefined;
      if (opts?.forSelection) {
        // A missing reading PDF needs a preview of the current selection, without a page turn.
        selection.showForPick(previewPick, { preview: null });
      } else {
        rt.navAuthority = {
          kind: 'preview',
          volumeId: volId,
          synced: { edit: false, spread: true, imposed: false },
        };
      }
      const previewPages = opts?.maxPages ?? MEMORY_PROFILE_VIEW[s.memoryProfile].previewPages;
      await h.withBusy(
        deps.i18n.t('busy.preview'),
        async () => {
          await runOutput(() => !rt.disposed && selection.isPickCurrent(previewPick), async (c) => {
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
            const clamped = Math.max(start, Math.min(target, end));
            selection.showForPick(previewPick, {
              preview: prev,
              extra: { previewSpreadPage: clamped },
            });
          });
        },
        'preview',
      );
    },

    compileActiveVolume: async (opts?: { preservePage?: boolean }) => {
      const preservePage = opts?.preservePage ?? comparingPageBreaks(get().tutorialStep);
      const gen = get().projectGen;
      const volId = get().activeVolumeId;
      if (!(await waitForPrint()) || !h.isStillActive(gen, volId)) return null;
      const current = captureOutput();
      set({ compileState: 'compiling' });
      const res = await runOutput(
        current,
        async (client) => {
          const out = await compileVolume(client, volId, current, true, { preservePage });
          if (!out || !current()) return null;
          set({ compileState: 'ready' });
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

    imposeActiveVolume: async () => {
      const pick = selection.snapshot();
      const completed = observeSheetWork();
      const fromSheets = get().canvasView === 'imposed';
      const current = () => !rt.disposed && selection.isVolumePickCurrent(pick);
      if (!(await waitForPrint(current)) || !current()) return null;
      const sheets = completed() ?? await imposePrepared();
      const after = get();
      // A completed jump must not take a reader back from a later switch to Spread.
      if (sheets && current() && !fromSheets && (after.ribbonTab === 'print' || after.isPdfProject)) {
        after.setCanvasView('imposed');
      }
      return sheets;
    },

    setActiveSheetIndex: (idx) => {
      sheetNavigation += 1;
      rt.bookOpeningUntouched = false;
      rt.navAuthority = {
        kind: 'imposed',
        volumeId: get().activeVolumeId,
        synced: { edit: false, spread: false, imposed: true },
      };
      set({ activeSheetIndex: idx });
    },

    jumpToSignature: async (signature) => {
      const request = ++sheetNavigation;
      const pick = selection.snapshot();
      const ready = h.hasPendingPatches() ? null : selectCurrentSheets(get());
      const sheets = ready ?? await get().imposeActiveVolume();
      if (!sheets || request !== sheetNavigation || !selection.isVolumePickCurrent(pick)) return;
      const state = get();
      if (sheets !== selectCurrentSheets(state) || state.canvasView !== 'imposed') return;
      const plan = sheets.plan ?? state.diagnostics?.signature_plan;
      const spec = sheets.imposition;
      if (!plan || plan.sheets_per_sig.length === 0) return;
      // The first sheet and its PDF position both belong to the rendered plan and print pass.
      const clampedSig = Math.max(1, Math.min(signature, plan.sheets_per_sig.length));
      const range = signatureRange(plan, clampedSig);
      if (!range) return;
      const first = range.firstSheet + 1;
      const shownSide: 'front' | 'back' = spec.duplex_mode === 'backs_only' ? 'back' : 'front';
      const side = encodeOutputSide(
        first,
        shownSide,
        plan.total_sheets,
        spec.duplex_mode,
        spec.reverse_manual_backs,
      );
      const targetIdx = sheetIndex(side, sheets);
      rt.bookOpeningUntouched = false;
      rt.navAuthority = {
        kind: 'imposed',
        volumeId: state.activeVolumeId,
        synced: { edit: false, spread: false, imposed: true },
      };
      set({ activeSheetIndex: targetIdx });
    },

    downloadSignaturePdf: (signatureIndex: number) =>
      requestExport('imposed', { type: 'signature', signatureIndex }),

    downloadAllSignaturesZip: () => requestExport('imposed', { type: 'all_signatures_zip' }),

    downloadTestPrint: (opts) => withPrintRequest(({ current }) => {
      const volId = get().activeVolumeId;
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
    }),

    downloadReadingPdf: async () => {
      if (!get().capabilities.can_typeset) return;
      await withPrintRequest(({ current }) => deliverReadingPdf(current));
    },

    downloadCalibrationSheet: async () => {
      await withPrintRequest(({ current }) => runOutput(current, async (client) => {
        const s = get();
        const bytes = await client.calibrationSheetPdf(s.structure ? s.activeVolumeId : undefined);
        if (!current()) return;
        const sheetTag = sheetSizeSlug(s.volumeSettings?.imposition);
        const fname = `quire-calibration-${sheetTag}.pdf`;
        deps.triggerDownload(bytes, fname, 'application/pdf');
        h.pushToast('ok', deps.i18n.t('toast.downloaded', { filename: fname }));
      }));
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
      const match = chapterOnPage(diagnostics?.chapters ?? [], pageNumber, get().selectedNodeId);
      if (match) {
        await internals.openChapterForPage(
          match.node_id,
          pageNumber,
          match.start_page,
          match.end_page,
        );
      }
    },

    requestExportPdf: (kind) => requestExport(kind),

    confirmExportPreflight: async () => {
      const { exportPreflight: preflight } = get();
      const approval = preflightApproval;
      if (!preflight || !approval) return;
      const ready = await waitForPrint(() => get().exportPreflight === preflight && approval.current());
      if (get().exportPreflight !== preflight) return;
      if (!approval.current() || !get().diagnostics) {
        get().cancelExportPreflight();
        if (approval.active()) interrupted();
        return;
      }
      if (!ready || reviewExport(preflight).blocked) return;
      get().cancelExportPreflight();
      await downloadExport(preflight, approval.current);
      if (approval.active() && !approval.current()) interrupted();
    },

    cancelExportPreflight: () => {
      preflightApproval = null;
      set({ exportPreflight: null });
    },
  };

  return {
    actions,
    cancelQueuedPreview,
    refreshQuickPreview,
    previewSettled,
    scheduleQuickPreview,
    invalidateCompiled,
    scheduleAutoImpose,
  };
}
