import { humanizeError } from '@/client/humanizeError';
import type { ChapterOverridePatch, MemoryProfile } from '@/client/types';
import { activeImageWarnings, collectCountedEngineWarnings } from '@/features/panels/inspectorWarnings';
import {
  activeModalOf,
  clearedSplitReview,
  closeModalPatch,
  isDownloadPathname,
  trimCompiledVolumeCache,
  writeCompileLimitOverride,
  writeMemoryProfile,
  writeRibbonCollapsed,
  writeShowPrintGuides,
  writeStoredProblems,
} from './helpers';
import { ribbonTabEnabled, TAB_VIEW, VIEW_TAB } from './ribbonTabs';
import type { RuntimeHelpers } from './runtimeHelpers';
import type {
  AppRoute,
  CanvasViewMode,
  InspectorTabId,
  LeftPaneTab,
  PageDesignTarget,
  PrintCheckReturn,
  RibbonTabId,
  RightToolPanel,
  SliceSet,
  SliceStatePatch,
  StoreGet,
  StoreInternals,
  StudioActions,
  StudioDeps,
  StudioModalKind,
  StudioRuntime,
  StudioState,
} from './types';

export type UiSliceActions = Pick<
  StudioActions,
  | 'setMemoryProfile'
  | 'setMaxCompilePagesOverride'
  | 'setShowPrintGuides'
  | 'setRoute'
  | 'syncRouteFromLocation'
  | 'setRibbonTab'
  | 'finishTutorial'
  | 'setRibbonCollapsed'
  | 'setRibbonSheetOpen'
  | 'setPhoneKeyBarActive'
  | 'setPhoneFindKeyboardOpen'
  | 'setInspectorPeek'
  | 'setInspectorScrollTop'
  | 'returnToInspectorFromPeek'
  | 'setCanvasView'
  | 'switchCanvasView'
  | 'setLeftPaneTab'
  | 'setLeftPaneOpen'
  | 'fitLeftPaneToWidth'
  | 'setInspectorOpen'
  | 'setInspectorTab'
  | 'openInspector'
  | 'toggleInspectorSection'
  | 'setInspectorSections'
  | 'clearInspectorReveal'
  | 'setInspectorNudgeLimits'
  | 'setInspectorNudgeState'
  | 'seedInspectorOverride'
  | 'setInspectorOverrideDraft'
  | 'clearInspectorOverrideDrafts'
  | 'setSettingsOpen'
  | 'setBookshelfOpen'
  | 'setExportManuscriptOpen'
  | 'setPresetDialogOpen'
  | 'setReplaceSourceOpen'
  | 'setAssetsOpen'
  | 'setImagesModalOpen'
  | 'setBookOptionsOpen'
  | 'setPagePaperOpen'
  | 'setImposeOptionsOpen'
  | 'setSignaturesDialogOpen'
  | 'setRenameNodeTarget'
  | 'setGroupNodesOpen'
  | 'setPageDesignTarget'
  | 'retargetPageDesign'
  | 'setRightToolPanel'
  | 'openQuickFind'
  | 'closeQuickFind'
  | 'closeEditReview'
  | 'patchEditTool'
  | 'triggerEditToolRescan'
  | 'setCommandPaletteOpen'
  | 'pulseSpotlight'
  | 'clearSpotlight'
  | 'setSelectedImageAssetId'
  | 'setActiveSpreadPage'
  | 'setPreviewSpreadPage'
  | 'showBreakLines'
  | 'openSplitEditor'
  | 'closeSplitEditor'
  | 'setTutorialConfirmOpen'
  | 'setTutorialRemoveOpen'
  | 'setTutorialStep'
  | 'setDismissedOversize'
  | 'setLatestRelease'
  | 'pushToast'
  | 'dismissToast'
  | 'setToastsPaused'
  | 'openDiagnostics'
  | 'openSettingsAt'
  | 'setSettingsFocus'
  | 'clearProblemLog'
  | 'setCustomThemeCss'
>;

/** Wait after a Typeset dialog closes before its deferred preview refresh shows as busy. */
export const DEFERRED_PREVIEW_BUSY_DELAY_MS = 220;

export function createUiSlice(
  set: SliceSet,
  get: StoreGet,
  rt: StudioRuntime,
  deps: StudioDeps,
  h: RuntimeHelpers,
  internals: StoreInternals,
): UiSliceActions {
  /**
   * Closes `kind` when it is the active dialog and returns it, so callers run its close effects
   * only then; a late close of a replaced dialog returns null and changes nothing.
   */
  const closeModal = <K extends StudioModalKind>(kind: K) => {
    const closed = activeModalOf(get(), kind);
    if (closed) set({ activeModal: null });
    return closed;
  };

  /**
   * Flushes the preview refresh deferred while a Typeset dialog was open. The user waits for it
   * after Close, so it carries the preview busy signal (status bar, progress thread, canvas card)
   * from Close until the new pages are in, an engine reply still in flight included. The signal
   * goes up only when the wait passes `DEFERRED_PREVIEW_BUSY_DELAY_MS`, so a quick refresh never
   * flashes it, and it always comes down when the refresh settles. A book closed before then never
   * raises it; one closed after keeps it until the render in hand returns.
   */
  const flushDeferredPreview = () => {
    const owed = rt.pendingPreviewRefresh || rt.typoInFlight || rt.typoPendingByVol.size > 0;
    if (!owed) return;
    const gen = get().projectGen;
    const refresh = (async () => {
      await h.waitForPendingPatches();
      // A ribbon write can already have refreshed the spread while Close waited.
      // Consume only a refresh requested by a committed edit, once per queue.
      if (rt.disposed || get().projectGen !== gen || !rt.pendingPreviewRefresh) return;
      rt.pendingPreviewRefresh = false;
      const s = get();
      await internals.refreshQuickPreview(s.activeVolumeId, s.selectedNodeId);
      // A render already running took this request as its follow-up: wait for that one too.
      await internals.previewSettled();
    })();
    // A settled refresh clears the timer in a microtask, before any timer can fire.
    const timer = globalThis.setTimeout(() => {
      if (rt.disposed || get().projectGen !== gen) return;
      void h.withBusy(deps.i18n.t('busy.preview'), () => refresh, 'preview');
    }, DEFERRED_PREVIEW_BUSY_DELAY_MS);
    void refresh.finally(() => globalThis.clearTimeout(timer));
  };

  /** Flushes the preview refresh and re-impose deferred while a dialog that changes the sheets was open. */
  const flushDeferredImposeWork = () => {
    internals.flushImposition();
    flushDeferredPreview();
    // A running write schedules from its confirmed settings after the queue settles.
    if (rt.impInFlight || !rt.pendingReimpose) return;
    rt.pendingReimpose = false;
    const s = get();
    if (s.reimposeOwed) internals.scheduleAutoImpose(s.activeVolumeId, 0);
  };

  /** The new request waits for the changed settings and renders the sheets they make. */
  const requestPrintCheckAgain = (closed: PrintCheckReturn) => {
    if (!closed.returnToPrintCheck) return;
    const { delivery } = closed;
    if (delivery?.type === 'signature') void get().downloadSignaturePdf(delivery.signatureIndex);
    else if (delivery) void get().downloadAllSignaturesZip();
    else void get().requestExportPdf('imposed');
  };

  /** Shared reducer patch for every path that closes Edit Review or Quick Find cleanly. */
  const closeEditToolPatch = (
    state: StudioState,
    opts: { closeQuickFind?: boolean; returnToQuick?: boolean } = {},
  ) => {
    const returnToQuick = Boolean(opts.returnToQuick && state.rightToolPanel === 'find');
    const restoreLeftPane = state.rightToolPanel !== null && state.editTool.leftPaneAutoOpened;
    return {
      rightToolPanel: null as RightToolPanel,
      editFindBarOpen: returnToQuick
        ? true
        : opts.closeQuickFind
          ? false
          : state.editFindBarOpen,
      ...(restoreLeftPane && {
        leftPaneOpen: false,
        leftPaneBeforeNarrowing: state.leftPaneBeforeNarrowing === null ? null : false,
      }),
      ...(state.rightToolPanel === 'chapters' && { splitTool: clearedSplitReview(state.splitTool) }),
      editTool: {
        ...state.editTool,
        leftPaneAutoOpened: false,
        peeking: false,
        skippedKeys: [] as string[],
        skipsResetChapter: null,
        ...(!returnToQuick
          ? {
              nodeMatchCounts: {},
              activeChapterMarks: {},
              currentOccurrenceKey: null,
              peekItems: [],
            }
          : {}),
      },
    };
  };

  // Both controls change the same engine session. Send rapid choices in order, including a
  // return to the original value while the first request is still pending.
  type LimitChange = { memoryProfile: MemoryProfile } | { maxCompilePagesOverride: number | null };
  let pendingLimit: Promise<boolean> | null = null;
  let breakCueToken = 0;
  const latest: { profile?: LimitChange; override?: LimitChange } = {};
  const changeLimit = (change: LimitChange) => {
    const key = 'memoryProfile' in change ? 'profile' : 'override';
    latest[key] = change;
    const { client, projectGen, lastOversizeError, dismissedOversize, toasts } = get();
    const notice = lastOversizeError && toasts.find((toast) =>
      toast.tone === 'warn' && toast.action && toast.message === rt.lastProblem?.message,
    );
    const connected = () => !rt.disposed && get().client === client && !get().serverStopped;
    const apply = async () => {
      if (!connected()) return false;
      try {
        if ('memoryProfile' in change) {
          if (get().memoryProfile === change.memoryProfile) return true;
          if (client?.setMemoryProfile) await client.setMemoryProfile(change.memoryProfile);
          if (!connected()) return false;
          trimCompiledVolumeCache(rt.compiledByVol, change.memoryProfile, get().activeVolumeId);
          writeMemoryProfile(deps.localStorage, change.memoryProfile);
        } else {
          if (get().maxCompilePagesOverride === change.maxCompilePagesOverride) return true;
          if (client?.setMaxCompilePagesOverride) {
            await client.setMaxCompilePagesOverride(change.maxCompilePagesOverride);
          }
          if (!connected()) return false;
          writeCompileLimitOverride(deps.localStorage, change.maxCompilePagesOverride);
        }
      } catch (error) {
        if (connected() && latest[key] === change) {
          h.pushToast('danger', humanizeError(error, deps.i18n.t).message);
        }
        return false;
      }

      // Preferences span books. Retire only the failure the user saw, keeping the problem log.
      const s = get();
      const patch: SliceStatePatch = { ...change };
      if (s.projectGen === projectGen && !s.isPdfProject) {
        if (s.dismissedOversize === dismissedOversize) patch.dismissedOversize = null;
        if (lastOversizeError && s.lastOversizeError === lastOversizeError) {
          patch.lastOversizeError = null;
          patch.lastError = null;
          if (s.compileState === 'error' && s.activeVolumeId === lastOversizeError.volume_id) {
            patch.compileState = 'idle';
          }
          if (notice && s.toasts.includes(notice)) h.dismissToast(notice.id);
        }
      }
      set(patch);
      return true;
    };
    if (!client) return apply();
    const write = pendingLimit ? pendingLimit.then(apply) : apply();
    const tracked = write.finally(() => {
      if (pendingLimit === tracked) pendingLimit = null;
    });
    pendingLimit = tracked;
    return tracked;
  };

  /**
   * Selects `tab` and the view it pairs with. Only a tab the user chose unfolds a folded ribbon:
   * a view switch (Text, Spread, Sheets) changes the tab but leaves the ribbon as the user set it.
   */
  const selectRibbonTab = (tab: RibbonTabId, unfold: boolean, opts?: { syncPosition?: boolean }) => {
    const state = get();
    if (!ribbonTabEnabled(tab, state)) return;

    // Close Book Options cleanly (flushing any deferred preview refresh) when leaving Design.
    if (tab !== 'design' && state.activeModal?.kind === 'bookOptions') {
      get().setBookOptionsOpen(false);
    }
    // Page & Paper sets the page and the sheet: it opens from Design and from Print.
    if (tab !== 'design' && tab !== 'print' && state.activeModal?.kind === 'pagePaper') {
      get().setPagePaperOpen(false);
    }
    // Close Impose Options cleanly (flushing any deferred preview or re-impose) when leaving Print.
    if (tab !== 'print' && state.activeModal?.kind === 'imposeOptions') {
      get().setImposeOptionsOpen(false);
    }

    const prevCanvasView = state.canvasView;
    const nextCanvasView = tab === 'file' ? prevCanvasView : TAB_VIEW[tab];

    if (unfold) writeRibbonCollapsed(deps.localStorage, false);
    // Find & Replace and Smart Typography open from Manuscript, so leaving it closes them.
    const leavingEdit = tab !== 'manuscript';
    set({
      ribbonTab: tab,
      ...(unfold && { ribbonCollapsed: false }),
      ...(leavingEdit ? closeEditToolPatch(state, { closeQuickFind: true }) : {}),
      canvasView: nextCanvasView,
    });
    if (opts?.syncPosition !== false && prevCanvasView !== nextCanvasView) {
      internals.syncReadingPosition(prevCanvasView, nextCanvasView);
    }
  };

  return {
    setMemoryProfile: (memoryProfile) => changeLimit({ memoryProfile }),
    setMaxCompilePagesOverride: (maxCompilePagesOverride) => changeLimit({ maxCompilePagesOverride }),

    setShowPrintGuides: (show: boolean) => {
      set({ showPrintGuides: show });
      writeShowPrintGuides(deps.localStorage, show);
    },

    setRoute: (next: AppRoute) => {
      set((s) => ({
        route: next,
        downloadOpenedFromStudio:
          next === 'download' ? s.route === 'studio' || s.downloadOpenedFromStudio : false,
      }));
      const studioPath = get().client?.info.mode === 'local_native' ? '/' : '/studio';
      const targetPath = next === 'download' ? '/download' : studioPath;
      if (deps.getPathname() !== targetPath) {
        deps.pushPathname(targetPath);
      }
    },

    syncRouteFromLocation: (pathname: string) => {
      const next: AppRoute = isDownloadPathname(pathname) ? 'download' : 'studio';
      set((s) => ({
        route: next,
        downloadOpenedFromStudio:
          next === 'download' ? s.route === 'studio' || s.downloadOpenedFromStudio : false,
      }));
    },

    setRibbonCollapsed: (collapsed: boolean) => {
      set({ ribbonCollapsed: collapsed });
      writeRibbonCollapsed(deps.localStorage, collapsed);
    },

    setRibbonSheetOpen: (open: boolean) => set({ ribbonSheetOpen: open }),
    setPhoneKeyBarActive: (active: boolean) => set({ phoneKeyBarActive: active }),
    setPhoneFindKeyboardOpen: (open: boolean) => set({ phoneFindKeyboardOpen: open }),
    setInspectorPeek: (peek) =>
      set((s) => ({
        inspectorPeek: peek,
        inspectorOpen: peek ? false : s.inspectorOpen,
      })),
    setInspectorScrollTop: (top) => set({ inspectorScrollTop: top }),
    returnToInspectorFromPeek: () =>
      set(({ inspectorPeek, inspectorReveal }) => {
        const item = inspectorPeek?.items[inspectorPeek.index];
        const section = inspectorPeek?.section;
        return {
          inspectorPeek: null,
          inspectorOpen: true,
          inspectorReveal: section && item
            ? { section, item, token: (inspectorReveal?.token ?? 0) + 1 }
            : null,
        };
      }),

    setRibbonTab: (tab: RibbonTabId, opts?: { syncPosition?: boolean }) => selectRibbonTab(tab, true, opts),

    setCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
      const state = get();
      const prev = state.canvasView;
      if (view === 'edit' && !state.capabilities.can_edit_text) return;
      if (view === 'imposed' && !state.capabilities.can_impose) return;
      const leavingEdit = view !== 'edit';
      set({
        canvasView: view,
        ...(leavingEdit ? closeEditToolPatch(state, { closeQuickFind: true }) : {}),
      });
      if (opts?.syncPosition !== false && prev !== view) {
        internals.syncReadingPosition(prev, view);
      }
    },

    switchCanvasView: (view: CanvasViewMode, opts?: { syncPosition?: boolean }) => {
      set({ ribbonSheetOpen: false });
      // An imported PDF has no Design tab: its Spread view keeps the tab it was on.
      if (ribbonTabEnabled(VIEW_TAB[view], get())) {
        selectRibbonTab(VIEW_TAB[view], false, opts);
      } else {
        get().setCanvasView(view, opts);
      }
    },

    setLeftPaneTab: (tab: LeftPaneTab) => set({ leftPaneTab: tab }),
    setLeftPaneOpen: (open: boolean) =>
      set((s) => ({
        leftPaneOpen: open,
        ...(open ? { ribbonSheetOpen: false } : {}),
        // Manual pane toggle overrides auto-restore on review close (Edit spec 2.3).
        editTool: s.editTool.leftPaneAutoOpened
          ? { ...s.editTool, leftPaneAutoOpened: false }
          : s.editTool,
      })),
    fitLeftPaneToWidth: (wide: boolean) => {
      const { leftPaneOpen, leftPaneBeforeNarrowing } = get();
      if (wide === (leftPaneBeforeNarrowing === null)) return;
      // A desktop pane must never mount as a drawer and claim focus or a Back entry on resize.
      if (!wide) {
        set({ leftPaneBeforeNarrowing: leftPaneOpen, leftPaneOpen: false });
      } else {
        set({
          leftPaneBeforeNarrowing: null,
          ...(leftPaneBeforeNarrowing && !leftPaneOpen && { leftPaneOpen: true, ribbonSheetOpen: false }),
        });
      }
    },
    setInspectorOpen: (open: boolean) => {
      if (open) {
        get().openInspector();
        return;
      }
      set({ inspectorOpen: false, inspectorPeek: null, inspectorPrintReport: null, inspectorScrollTop: 0 });
    },
    setInspectorTab: (tab: InspectorTabId) => {
      set((s) => {
        const has = s.inspectorOpenSections.includes(tab);
        const nextSections = has ? s.inspectorOpenSections : [...s.inspectorOpenSections, tab];
        return {
          inspectorOpenSections: nextSections,
          inspectorReveal: { section: tab, token: (s.inspectorReveal?.token ?? 0) + 1 },
        };
      });
    },
    openInspector: (opts) => {
      set((s) => {
        const isPdf = s.isPdfProject;
        let nextSections = s.inspectorOpenSections;
        let reveal: InspectorTabId | undefined = opts?.reveal;

        if (isPdf) {
          nextSections = ['warnings'];
          reveal = 'warnings';
        } else if (opts?.sections) {
          nextSections = [...new Set(opts.sections)];
          reveal = reveal ?? nextSections[0];
        } else if (opts?.addSections) {
          nextSections = [...new Set([...s.inspectorOpenSections, ...opts.addSections])];
          reveal = reveal ?? opts.addSections[0];
        } else if (!s.inspectorHasOpened) {
          const initial: InspectorTabId[] = [];
          const diag = s.diagnostics;
          if (diag) {
            if (diag.short_trailing_pages.length > 0) initial.push('trailing');
            if (diag.widows_and_orphans.length > 0) initial.push('widows');
          }
          const volume = s.structure?.volumes.find((v) => v.volume_id === s.activeVolumeId);
          const warnings = activeImageWarnings(
            diag, s.images, s.volumeSettings?.artwork_diagnostics, s.isPdfProject,
            volume?.node_ids && new Set(volume.node_ids),
          );
          if (warnings.length > 0) initial.push('images');
          const engineWarns = collectCountedEngineWarnings(s, deps.i18n);
          if (engineWarns.length > 0) initial.push('warnings');
          nextSections = initial;
          reveal = reveal ?? initial[0];
        }

        const nextReveal = reveal
          ? { section: reveal, token: (s.inspectorReveal?.token ?? 0) + 1, changedOverrides: opts?.changedOverrides }
          : s.inspectorReveal;
        return {
          inspectorOpen: true,
          inspectorPeek: null,
          ribbonSheetOpen: false,
          ...(s.rightToolPanel !== null ? closeEditToolPatch(s, { returnToQuick: true }) : {}),
          inspectorHasOpened: true,
          inspectorOpenSections: nextSections,
          inspectorReveal: nextReveal,
          inspectorPrintReport: opts?.printReport && s.structure ? {
            ...opts.printReport, volumeId: s.activeVolumeId, version: s.structure.state_version,
          } : null,
        };
      });
    },
    toggleInspectorSection: (section: InspectorTabId) => {
      set((s) => {
        const has = s.inspectorOpenSections.includes(section);
        const nextSections = has
          ? s.inspectorOpenSections.filter((id) => id !== section)
          : [...s.inspectorOpenSections, section];
        return {
          inspectorOpenSections: nextSections,
        };
      });
    },
    setInspectorSections: (sections: InspectorTabId[]) =>
      set({ inspectorHasOpened: true, inspectorOpenSections: [...new Set(sections)] }),
    clearInspectorReveal: () => set({ inspectorReveal: null }),
    setInspectorNudgeLimits: (maxLeading, maxTracking) =>
      set({
        inspectorNudgeMaxLeading: maxLeading,
        inspectorNudgeMaxTracking: maxTracking,
      }),
    setInspectorNudgeState: (entry) => set({ inspectorNudgeState: entry }),
    seedInspectorOverride: (seed) =>
      set((s) => ({
        inspectorSeedOverride: seed
          ? { ...seed, token: (s.inspectorSeedOverride?.token ?? 0) + 1 }
          : null,
      })),
    setInspectorOverrideDraft: (nodeId, patch) =>
      set(({ inspectorOverrideDrafts: drafts }) => {
        const draft = { ...drafts[nodeId] };
        for (const field of Object.keys(patch) as (keyof ChapterOverridePatch)[]) {
          const value = patch[field];
          if (value !== undefined) draft[field] = { [field]: value };
        }
        return { inspectorOverrideDrafts: { ...drafts, [nodeId]: draft } };
      }),
    clearInspectorOverrideDrafts: (submitted, nodeId) =>
      set(({ inspectorOverrideDrafts: drafts }) => {
        // A reopened Inspector can change one field while a write is pending.
        const next = { ...drafts };
        const ids = nodeId === undefined ? Object.keys(submitted).map(Number) : [nodeId];
        for (const id of ids) {
          if (!submitted[id] || !drafts[id]) continue;
          const remaining = { ...drafts[id] };
          for (const field of Object.keys(submitted[id]) as (keyof ChapterOverridePatch)[]) {
            if (remaining[field] === submitted[id][field]) delete remaining[field];
          }
          if (Object.keys(remaining).length) next[id] = remaining;
          else delete next[id];
        }
        return { inspectorOverrideDrafts: next };
      }),
    setSettingsOpen: (open: boolean) =>
      set((s) => ({ settingsOpen: open, ribbonSheetOpen: open ? false : s.ribbonSheetOpen })),
    setBookshelfOpen: (open: boolean) => {
      set((s) => ({ bookshelfOpen: open, ribbonSheetOpen: open ? false : s.ribbonSheetOpen }));
      if (
        !open &&
        rt.draftBlockedByFull &&
        rt.shelfCapacityFreed &&
        rt.shelf?.kind === 'browser_storage'
      ) {
        const st = get().structure;
        rt.shelfCapacityFreed = false;
        if (st) {
          rt.draftBlockedByFull = false;
          h.scheduleDraftSnapshot(st.title, st.asset_bytes);
        }
      }
    },
    setExportManuscriptOpen: (open: boolean) =>
      set((s) => {
        if (!open) return closeModalPatch(s, 'exportManuscript');
        if (!s.structure) return s;
        return { activeModal: { kind: 'exportManuscript' }, ribbonSheetOpen: false };
      }),
    setRenameNodeTarget: (nodeId) =>
      set((s) => {
        if (nodeId === null) return closeModalPatch(s, 'renameNode');
        if (!s.structure || !s.capabilities.can_edit_structure) return s;
        return { activeModal: { kind: 'renameNode', nodeId }, ribbonSheetOpen: false };
      }),
    setGroupNodesOpen: (open, anchorNodeId) =>
      set((s) => {
        if (!open) return closeModalPatch(s, 'groupNodes');
        if (!s.structure || !s.capabilities.can_edit_structure) return s;
        return {
          activeModal: { kind: 'groupNodes', anchorNodeId: anchorNodeId ?? s.selectedNodeId },
          ribbonSheetOpen: false,
        };
      }),
    setPresetDialogOpen: (open: boolean) =>
      set((s) => {
        if (!open) return closeModalPatch(s, 'preset');
        if (!s.structure) return s;
        return { activeModal: { kind: 'preset' }, ribbonSheetOpen: false };
      }),
    setReplaceSourceOpen: (open: boolean) =>
      set((s) => {
        if (!open) return closeModalPatch(s, 'replaceSource');
        if (!s.structure || !s.capabilities.can_typeset) return s;
        return { activeModal: { kind: 'replaceSource' }, ribbonSheetOpen: false };
      }),
    setAssetsOpen: (open: boolean, options?: { returnToBookOptions?: boolean }) => {
      if (open) {
        set({
          activeModal: {
            kind: 'assets',
            returnToBookOptions: Boolean(options?.returnToBookOptions),
          },
        });
        return;
      }
      const closed = closeModal('assets');
      if (!closed) return;
      if (closed.returnToBookOptions) {
        // Book Options flushes any deferred preview refresh when it closes itself.
        get().setBookOptionsOpen(true);
        return;
      }
      flushDeferredPreview();
    },

    setImagesModalOpen: (open, focusAssetId, focusOccurrenceKey) => {
      if (!open) {
        if (!closeModal('images')) return;
        if (rt.pendingPreviewRefresh) {
          const closeGen = get().projectGen;
          void Promise.resolve().then(() => {
            if (
              !rt.pendingPreviewRefresh ||
              rt.disposed ||
              get().activeModal?.kind === 'images' ||
              get().projectGen !== closeGen
            ) {
              return;
            }
            flushDeferredPreview();
          });
        }
        return;
      }
      set((s) => ({
        activeModal: {
          kind: 'images',
          target: focusAssetId ? { assetId: focusAssetId, occurrenceKey: focusOccurrenceKey } : undefined,
        },
        selectedImageAssetId: focusAssetId !== undefined ? focusAssetId : s.selectedImageAssetId,
      }));
      const { client, activeVolumeId, projectGen, images, activeModal } = get();
      if (!client) return;
      client.inspectImages(activeVolumeId).then(
        (imgs) => {
          const cur = get();
          // An edit or a second opening can finish before this initial read.
          if (
            !rt.disposed && cur.projectGen === projectGen && cur.activeVolumeId === activeVolumeId &&
            cur.activeModal === activeModal && cur.images === images
          ) {
            set({ images: imgs });
          }
        },
        () => {
          // Keep the last known list if the engine cannot re-read it.
        },
      );
    },

    setBookOptionsOpen: (open: boolean) => {
      if (open) {
        set({ activeModal: { kind: 'bookOptions' } });
        return;
      }
      if (closeModal('bookOptions')) flushDeferredPreview();
    },

    setPagePaperOpen: (open: boolean, options?: PrintCheckReturn) => {
      if (open) {
        const delivery = options?.delivery;
        set({
          activeModal: options?.returnToPrintCheck
            ? { kind: 'pagePaper', returnToPrintCheck: true, ...(delivery && { delivery }) }
            : { kind: 'pagePaper' },
        });
        return;
      }
      const closed = closeModal('pagePaper');
      if (!closed) return;
      flushDeferredImposeWork();
      requestPrintCheckAgain(closed);
    },

    setImposeOptionsOpen: (open: boolean, options?: PrintCheckReturn) => {
      if (open) {
        const delivery = options?.delivery;
        set({
          activeModal: options?.returnToPrintCheck
            ? { kind: 'imposeOptions', returnToPrintCheck: true, ...(delivery && { delivery }) }
            : { kind: 'imposeOptions' },
        });
        return;
      }
      const closed = closeModal('imposeOptions');
      if (!closed) return;
      flushDeferredImposeWork();
      requestPrintCheckAgain(closed);
    },

    setSignaturesDialogOpen: (open, options) => {
      if (open) {
        internals.flushImposition();
        set({ activeModal: { kind: 'signatures', ...options } });
        return;
      }
      if (closeModal('signatures')) flushDeferredImposeWork();
    },

    setPageDesignTarget: (
      target: PageDesignTarget | null,
      opts?: { skipReturnToBookOptions?: boolean },
    ) => {
      if (target !== null) {
        if (!get().capabilities.can_typeset) return;
        set({ activeModal: { kind: 'pageDesign', target } });
        return;
      }
      const closed = closeModal('pageDesign');
      if (!closed) return;
      if (closed.target.returnToBookOptions && !opts?.skipReturnToBookOptions) {
        // Book Options flushes the deferred preview refresh when it closes itself.
        get().setBookOptionsOpen(true);
        return;
      }
      flushDeferredPreview();
    },

    retargetPageDesign: (target: PageDesignTarget) => {
      if (get().activeModal?.kind !== 'pageDesign') return;
      set({ activeModal: { kind: 'pageDesign', target } });
    },

    setRightToolPanel: (panel: RightToolPanel) => {
      const state = get();
      if (panel !== null) {
        if (!state.structure || !state.capabilities.can_edit_text) return;
        if (panel === 'chapters' && !state.capabilities.can_typeset) return;
        const prevCanvasView = state.canvasView;
        const needLeftPane = !state.leftPaneOpen && state.leftPaneBeforeNarrowing === null;
        const switchingMode = state.rightToolPanel !== panel;
        writeRibbonCollapsed(deps.localStorage, false);
        set((s) => ({
          ribbonTab: 'manuscript',
          ribbonCollapsed: false,
          ribbonSheetOpen: false,
          canvasView: 'edit',
          rightToolPanel: panel,
          editFindBarOpen: false,
          inspectorOpen: false,
          inspectorPeek: null,
          leftPaneOpen: needLeftPane ? true : s.leftPaneOpen,
          ...(switchingMode && s.rightToolPanel === 'chapters' && {
            splitTool: clearedSplitReview(s.splitTool),
          }),
          editTool: {
            ...s.editTool,
            leftPaneAutoOpened: needLeftPane ? true : s.editTool.leftPaneAutoOpened,
            peeking: false,
            skipsResetChapter: null,
            ...(switchingMode
              ? {
                  skippedKeys: [],
                  currentOccurrenceKey: null,
                  listScrollTop: 0,
                  peekItems: [],
                  // Split Chapters draws no text marks; a previous review's marks would linger.
                  ...(panel === 'chapters' && { nodeMatchCounts: {}, activeChapterMarks: {} }),
                }
              : {}),
          },
        }));
        if (prevCanvasView !== 'edit') {
          internals.syncReadingPosition(prevCanvasView, 'edit');
        }
        return;
      }
      set((s) => closeEditToolPatch(s));
    },

    openQuickFind: () => {
      const state = get();
      if (!state.structure || !state.capabilities.can_edit_text) return;
      const prevCanvasView = state.canvasView;
      writeRibbonCollapsed(deps.localStorage, false);
      set((s) => ({
        ribbonTab: 'manuscript',
        ribbonCollapsed: false,
        ribbonSheetOpen: false,
        canvasView: 'edit',
        ...closeEditToolPatch(s, { returnToQuick: false }),
        editFindBarOpen: true,
      }));
      if (prevCanvasView !== 'edit') {
        internals.syncReadingPosition(prevCanvasView, 'edit');
      }
    },

    closeQuickFind: () => {
      set((s) => closeEditToolPatch(s, { closeQuickFind: true }));
    },

    closeEditReview: (mode: 'close' | 'return_to_quick' = 'close') => {
      set((s) => closeEditToolPatch(s, { returnToQuick: mode === 'return_to_quick' }));
    },

    patchEditTool: (patch) =>
      set((s) => ({
        editTool: { ...s.editTool, ...patch },
      })),

    triggerEditToolRescan: (nodeId = null) => {
      // Split Chapters rescans its whole scope: an edit can move any candidate's block index.
      // The review's own rescan at the new book version then finds this scan already asked for.
      if (get().rightToolPanel === 'chapters') {
        void get().scanChapterBreaks({ force: true });
        return;
      }
      set((s) => ({
        editTool: {
          ...s.editTool,
          rescanToken: s.editTool.rescanToken + 1,
          rescanNodeId: nodeId,
        },
      }));
    },

    setCommandPaletteOpen: (open: boolean) =>
      set((s) =>
        open
          ? { activeModal: { kind: 'commandPalette' }, ribbonSheetOpen: false }
          : closeModalPatch(s, 'commandPalette'),
      ),

    clearSpotlight: () => {
      if (rt.spotlightTimer !== null) {
        globalThis.clearTimeout(rt.spotlightTimer);
        rt.spotlightTimer = null;
      }
      set({ spotlight: null });
    },

    pulseSpotlight: (selector: string, label?: string) => {
      if (rt.spotlightTimer !== null) {
        globalThis.clearTimeout(rt.spotlightTimer);
      }
      set({ spotlight: { selector, label } });
      if (!rt.disposed) {
        rt.spotlightTimer = globalThis.setTimeout(() => {
          rt.spotlightTimer = null;
          set({ spotlight: null });
        }, 4500);
      }
    },

    setSelectedImageAssetId: (assetId: string | null) => set({ selectedImageAssetId: assetId }),
    setActiveSpreadPage: (page: number) => {
      rt.spreadNavSeq += 1;
      rt.lastNavSource = 'spread';
      set({ activeSpreadPage: page });
    },
    showBreakLines: () => {
      const { canvasView, diagnostics, activeSpreadPage: page, selectedNodeId: nodeId } = get();
      if (canvasView !== 'spread' || !diagnostics) return;
      breakCueToken += 1;
      set({ breakCue: { token: breakCueToken, lines: diagnostics.widows_and_orphans, page, nodeId } });
    },
    setPreviewSpreadPage: (page: number) => {
      rt.spreadNavSeq += 1;
      rt.lastNavSource = 'spread';
      set({ previewSpreadPage: page });
    },
    openSplitEditor: async (targetPages?: number) => {
      const { capabilities, activeModal, projectGen } = get();
      if (!capabilities.can_split_volumes) return;
      if (h.hasPendingPatches() || h.pendingBookWrites()) {
        await h.waitForOutput();
        if (rt.disposed || get().projectGen !== projectGen || get().activeModal !== activeModal) return;
      }
      const ready = internals.ensureBookSelection();
      if (ready !== true && !(await ready)) return;
      if (rt.disposed || get().projectGen !== projectGen || get().activeModal !== activeModal) return;
      set({ activeModal: { kind: 'splitBooks', targetPages } });
    },
    closeSplitEditor: () => set((s) => closeModalPatch(s, 'splitBooks')),
    setTutorialConfirmOpen: (open: boolean) =>
      set((s) =>
        open ? { activeModal: { kind: 'tutorialConfirm' } } : closeModalPatch(s, 'tutorialConfirm'),
      ),
    setTutorialRemoveOpen: (open: boolean) =>
      set((s) =>
        open ? { activeModal: { kind: 'tutorialRemove' } } : closeModalPatch(s, 'tutorialRemove'),
      ),
    setTutorialStep: (step: number | null) => {
      // A step change leaves every notice its reading time. The toast stack retires a plain
      // success that would cover a new dialog's body, so in a short phone sheet the next
      // control stays clear.
      set({ tutorialStep: step });
      const progress = get().tutorialProgress;
      if (!get().tutorialBookOpen || step === null || progress?.status !== 'active') return;
      // The finish card ends the tutorial: the record is done from there on, so closing it or
      // reloading on it never offers to continue the last step again.
      if (step >= progress.total) {
        h.tutorial.update({
          ...progress,
          step: progress.total,
          status: 'done',
          updatedAt: Date.now(),
        });
        return;
      }
      const next = Math.max(step + 1, 1);
      if (next === progress.step) return;
      h.tutorial.update({ ...progress, step: next, updatedAt: Date.now() });
    },
    finishTutorial: () => {
      set({ tutorialStep: null });
      const progress = get().tutorialProgress;
      if (!get().tutorialBookOpen || !progress) return;
      h.tutorial.update({
        ...progress,
        step: progress.total,
        status: 'done',
        updatedAt: Date.now(),
      });
    },
    setDismissedOversize: (key: string | null) => set({ dismissedOversize: key }),
    setLatestRelease: (manifest) => set({ latestRelease: manifest }),

    pushToast: h.pushToast,
    dismissToast: h.dismissToast,
    setToastsPaused: h.setToastsPaused,

    openSettingsAt: (focus) => set({ settingsFocus: focus, settingsOpen: true, ribbonSheetOpen: false }),
    openDiagnostics: () => get().openSettingsAt('diagnostics'),
    setSettingsFocus: (focus) => set({ settingsFocus: focus }),
    clearProblemLog: () => {
      writeStoredProblems(deps.sessionStorage, []);
      set({ problemLog: [] });
    },

    setCustomThemeCss: async (file) => {
      if (rt.disposed || get().serverStopped || get().themeWrite) return false;
      const result = await h.runAction(async (client) => {
        const { projectGen } = get();
        const connected = () => !rt.disposed && get().client === client && !get().serverStopped;
        const current = () => connected() && get().projectGen === projectGen && !get().openingProject;
        // Closing Settings must not free the writer while it reads the file or waits for the server.
        set({ themeWrite: file ? 'upload' : 'reset' });
        try {
          let info;
          if (file) {
            if (!client.saveCustomThemeCss) return false;
            let text: string;
            try {
              text = await file.text();
            } catch (error) {
              if (current()) h.reportProblem(error, null, deps.i18n.t('errors.fileReadFailed'));
              return false;
            }
            if (!current()) return false;
            info = await client.saveCustomThemeCss(text);
          } else {
            if (!client.deleteCustomThemeCss) return false;
            await client.deleteCustomThemeCss();
          }
          // The installed theme belongs to the connection, even if a different book is open now.
          if (!connected()) return false;
          const present = info?.custom_theme_css_present ?? false;
          const path = info?.custom_theme_css_path;
          set((s) => ({
            runtime: s.runtime ? {
              ...s.runtime,
              customThemeCssPresent: present,
              customThemeCssPath: path ?? s.runtime.customThemeCssPath,
            } : null,
          }));
          deps.theme.reloadNativeThemeCss();
          h.pushToast(present ? 'ok' : 'neutral', deps.i18n.t(present ? 'toast.themeApplied' : 'toast.themeReset'));
          return true;
        } finally {
          set({ themeWrite: null });
        }
      });
      return result === true;
    },
  };
}
