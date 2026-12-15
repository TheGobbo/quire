import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type { AddedPage, BookPageEntry, PageArtworkFraming } from '@/client/types';
import { computePreviewPlacement, DEFAULT_PAGE_FRAMING } from '@/features/panels/artworkFraming';
import { useI18n } from '@/i18n';
import {
  type PageDesignTarget,
  selectPageDesignTarget,
  useStudioShallow,
  useStudioStoreApi,
} from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QDialog,
  QOptionsDialog,
  type QOptionsDialogProps,
  QSwitch,
  usePhoneLayout,
} from '@/ui';
import { BookOpen, PageFrame } from '@/ui/icons';
import {
  type BookPagesFocusField,
  type BookPagesFormValues,
  type BookPagesOptionsContext,
  type BookPagesTextDrafts,
  buildBookPagesSections,
} from './bookPages.options';
import {
  BookPagesFooterEnd,
  BookPagesFooterStart,
  type BookPagesFooterState,
} from './BookPagesFooter';
import {
  assetForBookPageTarget,
  type BookPagesTab,
  type BookPagesView,
  framingForBookPageTarget,
  framingPatchForTarget,
  keyToRailId,
  moveAddedPage,
  pageArtworkMinZoom,
  positionToOptionValue,
  railEntryToTarget,
  targetToRailId,
} from './bookPagesModel';
import { useBookPagesRail } from './BookPagesRail';
import { BookPagesStage, formatBookPagesCaption } from './BookPagesStage';
import { usePageArtwork } from './usePageArtwork';
import styles from './BookPages.module.css';

const FRAMING_DEBOUNCE_MS = 250;
const ACCEPTED_ARTWORK_TYPES =
  'image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg';

/**
 * Book Pages dialog built on the shared `QOptionsDialog` shell (`Subjects` rail, `Text` /
 * `Artwork` / `Placement` tabs, and direct-manipulation artwork stage).
 * Live commit-on-blur with remove-first Escape handling and inline overwrite alert.
 */
export function BookPagesDialog() {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const isPhone = usePhoneLayout();
  const {
    structure,
    projectGen,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    images,
    localAssets,
    pageDesignTarget,
    setPageDesignTarget,
    retargetPageDesign,
    setBookOptionsOpen,
    jumpToSpreadPage,
    updateTypography,
    updateNode,
    refreshAssets,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    projectGen: s.projectGen,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    images: s.images,
    localAssets: s.localAssets,
    pageDesignTarget: selectPageDesignTarget(s),
    setPageDesignTarget: s.setPageDesignTarget,
    retargetPageDesign: s.retargetPageDesign,
    setBookOptionsOpen: s.setBookOptionsOpen,
    jumpToSpreadPage: s.jumpToSpreadPage,
    updateTypography: s.updateTypography,
    updateNode: s.updateNode,
    refreshAssets: s.refreshAssets,
  }));

  const open = pageDesignTarget !== null;
  const [display, setDisplay] = useState<{ tab: BookPagesTab; view: BookPagesView }>({
    tab: pageDesignTarget?.openArtwork ? 'artwork' : 'text',
    view: 'page',
  });
  const { tab: activeTab, view } = display;
  const [stagePending, setStagePending] = useState(false);
  const [addPopoverOpen, setAddPopoverOpen] = useState(false);
  const [framingDraft, setFramingDraft] = useState<Partial<PageArtworkFraming> | null>(null);
  const [frameBoundHit, setFrameBoundHit] = useState<'min' | 'max' | null>(null);
  const [textDraftOverride, setTextDraftOverride] = useState<Partial<BookPagesTextDrafts> | null>(
    null,
  );
  const [textError, setTextError] = useState<string | null>(null);
  const [pendingRemove, setPendingRemove] = useState<{ id: string; name: string } | null>(null);

  const framingTimerRef = useRef<number | null>(null);
  const pendingFramingRef = useRef<Partial<PageArtworkFraming>>({});
  const framingRevision = useRef(0);
  const framingSave = useRef<Promise<boolean> | null>(null);
  const textDraftOverrideRef = useRef<Partial<BookPagesTextDrafts> | null>(null);
  const textCommitInFlightRef = useRef<Promise<boolean> | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const dividerInputRef = useRef<HTMLInputElement | null>(null);
  const endTitleInputRef = useRef<HTMLInputElement | null>(null);
  const addedNameInputRef = useRef<HTMLInputElement | null>(null);
  const pendingTextFocusRef = useRef<React.RefObject<HTMLInputElement | null> | null>(null);
  // Focuses a refused text field once the Text section has mounted it (see `showTextError`).
  useLayoutEffect(() => {
    const el = pendingTextFocusRef.current?.current;
    if (!el) return;
    pendingTextFocusRef.current = null;
    el.focus();
  });
  const registerInput = useCallback((field: BookPagesFocusField, el: HTMLInputElement | null) => {
    if (field === 'title') titleInputRef.current = el;
    else if (field === 'divider') dividerInputRef.current = el;
    else if (field === 'endTitle') endTitleInputRef.current = el;
    else addedNameInputRef.current = el;
  }, []);

  useEffect(() => {
    if (open) void refreshAssets();
  }, [open, refreshAssets]);

  const layout = volumeSettings?.layout ?? null;
  const bounds = volumeSettings?.bounds ?? structure?.bounds;
  const activeTarget = useMemo<PageDesignTarget>(
    () => pageDesignTarget ?? { kind: 'title_page' },
    [pageDesignTarget],
  );
  const activeRailId = targetToRailId(activeTarget);
  const activeTargetRef = useRef(activeTarget);
  useEffect(() => {
    activeTargetRef.current = activeTarget;
  }, [activeTarget]);

  // Capture opening metrics once so footer deltas show exact change since dialog opened.
  const activeVolEst = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const activePlan =
    volumeSettings?.compiled_signature_plan ??
    diagnostics?.signature_plan ??
    activeVolEst?.estimated_signature_plan ??
    null;
  const exactNumbers = Boolean(volumeSettings?.compiled_signature_plan ?? diagnostics);
  const curPages = diagnostics?.total_pages ?? activeVolEst?.estimated_pages ?? 0;
  const curSheets = activePlan?.total_sheets ?? 0;
  const curBlanks = activePlan?.blank_pages ?? 0;

  const [initialMetrics, setInitialMetrics] = useState<{
    pages: number;
    sheets: number;
    blanks: number;
  } | null>(() => (volumeSettings ? { pages: curPages, sheets: curSheets, blanks: curBlanks } : null));
  if (initialMetrics === null && volumeSettings) {
    setInitialMetrics({ pages: curPages, sheets: curSheets, blanks: curBlanks });
  }

  useEffect(() => {
    textDraftOverrideRef.current = textDraftOverride;
  }, [textDraftOverride]);

  // Reset per-page transient state when target changes.
  const [prevRailId, setPrevRailId] = useState(activeRailId);
  if (prevRailId !== activeRailId) {
    setPrevRailId(activeRailId);
    setFramingDraft(null);
    setFrameBoundHit(null);
    setTextDraftOverride(null);
    setTextError(null);
    setPendingRemove(null);
  }

  // Flush any pending debounced framing patch and clear timer on unmount.
  useEffect(() => {
    return () => {
      if (framingTimerRef.current !== null) {
        window.clearTimeout(framingTimerRef.current);
        framingTimerRef.current = null;
      }
      const pending = pendingFramingRef.current;
      pendingFramingRef.current = {};
      const state = storeApi.getState();
      if (state.projectGen !== projectGen || state.activeVolumeId !== activeVolumeId) return;
      const saved = state.volumeSettings;
      if (saved?.volume_id === activeVolumeId && Object.keys(pending).length > 0) {
        void state.updateTypography(framingPatchForTarget(saved.layout, activeTargetRef.current, pending));
      }
    };
  }, [storeApi, projectGen, activeVolumeId]);

  const bookPages = useMemo<BookPageEntry[]>(
    () => volumeSettings?.book_pages ?? [],
    [volumeSettings?.book_pages],
  );
  const addedPages = useMemo<AddedPage[]>(
    () => layout?.added_pages ?? [],
    [layout?.added_pages],
  );
  const activeEntry = useMemo(
    () => bookPages.find((r) => keyToRailId(r.key) === activeRailId) ?? null,
    [bookPages, activeRailId],
  );
  const activeAddedPage = useMemo(
    () =>
      activeTarget.kind === 'added_page'
        ? addedPages.find((p) => p.id === activeTarget.id) ?? null
        : null,
    [activeTarget, addedPages],
  );

  const bookImageIds = useMemo(() => new Set(images.map((i) => i.asset_id)), [images]);

  const savedText: BookPagesTextDrafts = useMemo(
    () => ({
      title: volumeSettings?.title ?? '',
      subtitle: volumeSettings?.subtitle ?? '',
      author: volumeSettings?.author_line ?? '',
      dividerTitle:
        activeTarget.kind === 'divider_page'
          ? activeEntry?.title ?? activeTarget.title
          : '',
      endTitle: layout?.end_page_title ?? '',
      endSubtitle: layout?.end_page_subtitle ?? '',
      addedName: activeAddedPage?.name ?? '',
      addedText: activeAddedPage?.text ?? '',
      addedSource: activeAddedPage?.source ?? '',
    }),
    [volumeSettings, activeTarget, activeEntry, layout, activeAddedPage],
  );

  const textDrafts: BookPagesTextDrafts = useMemo(
    () => ({ ...savedText, ...(textDraftOverride ?? {}) }),
    [savedText, textDraftOverride],
  );

  const currentAssetId = layout ? assetForBookPageTarget(layout, activeTarget) : null;
  const savedFraming = layout ? framingForBookPageTarget(layout, activeTarget) : DEFAULT_PAGE_FRAMING;
  const currentFraming: PageArtworkFraming = useMemo(
    () => ({ ...savedFraming, ...(framingDraft ?? {}) }),
    [savedFraming, framingDraft],
  );

  const currentArtworkDiagnostic = useMemo(() => {
    if (!currentAssetId || !volumeSettings) return null;
    return (
      (volumeSettings.artwork_diagnostics ?? []).find(
        (d) =>
          d.asset_id === currentAssetId &&
          d.role === activeTarget.kind &&
          (activeTarget.kind !== 'divider_page' || d.node_id === activeTarget.nodeId) &&
          (activeTarget.kind !== 'added_page' || d.added_page_id === activeTarget.id),
      ) ?? null
    );
  }, [currentAssetId, volumeSettings, activeTarget]);

  // Added-page edits replace the whole list. Read it after any prior text or artwork save.
  const currentLayout = useCallback(() => {
    const state = storeApi.getState();
    if (
      state.openingProject || state.projectGen !== projectGen ||
      state.activeVolumeId !== activeVolumeId || state.volumeSettings?.volume_id !== activeVolumeId
    ) return null;
    const target = selectPageDesignTarget(state);
    if (!target || targetToRailId(target) !== activeRailId) return null;
    const latest = state.volumeSettings.layout;
    if (target.kind === 'added_page' && !latest.added_pages?.some((p) => p.id === target.id)) return null;
    return latest;
  }, [activeRailId, activeVolumeId, projectGen, storeApi]);

  const patchAddedPage = useCallback((patch: Partial<AddedPage>) => {
    const pages = currentLayout()?.added_pages;
    if (activeTarget.kind !== 'added_page' || !pages) return Promise.resolve(false);
    const next = pages.map((p) => p.id === activeTarget.id ? { ...p, ...patch } : p);
    return updateTypography({ added_pages: next });
  }, [activeTarget, currentLayout, updateTypography]);

  // The stage can move again while a write is in flight. Only its own revision can
  // clear a draft or restore a rejected patch, including when the user changes pages.
  const saveFraming = useCallback((patch: Partial<PageArtworkFraming> = {}): Promise<boolean> => {
    if (framingTimerRef.current !== null) {
      window.clearTimeout(framingTimerRef.current);
      framingTimerRef.current = null;
    }
    const pending = { ...pendingFramingRef.current, ...patch };
    if (Object.keys(pending).length === 0) return framingSave.current ?? Promise.resolve(true);
    const latestLayout = currentLayout();
    if (!latestLayout) return Promise.resolve(false);
    pendingFramingRef.current = {};
    const revision = ++framingRevision.current;
    const save = updateTypography(framingPatchForTarget(latestLayout, activeTarget, pending)).then((ok) => {
      if (framingSave.current === save) framingSave.current = null;
      if (revision !== framingRevision.current || !currentLayout()) return false;
      if (ok) {
        setFramingDraft(null);
      } else {
        pendingFramingRef.current = pending;
        setFramingDraft((prev) => ({ ...prev, ...pending }));
      }
      return ok;
    });
    framingSave.current = save;
    return save;
  }, [activeTarget, currentLayout, updateTypography]);

  const commitText = useCallback(async (): Promise<boolean> => {
    if (textCommitInFlightRef.current) {
      const prevOk = await textCommitInFlightRef.current;
      if (!prevOk || textDraftOverrideRef.current === null) return prevOk;
    }
    const overrideSnapshot = textDraftOverrideRef.current;
    if (!layout || !overrideSnapshot) return true;
    const d = { ...savedText, ...overrideSnapshot };

    // A refused field may sit in a section that is not mounted (a save the server refuses after
    // the user moved on, rail select, close): show the Text section, and focus the field now or,
    // if it is not mounted yet, in the layout effect after the section renders.
    const showTextError = (focusRef: React.RefObject<HTMLInputElement | null>) => {
      setDisplay((current) => ({ ...current, tab: 'text' }));
      const el = focusRef.current;
      if (el?.isConnected) el.focus();
      else pendingTextFocusRef.current = focusRef;
    };

    const clearDraftIfUnchanged = () => {
      if (textDraftOverrideRef.current === overrideSnapshot) {
        textDraftOverrideRef.current = null;
        setTextDraftOverride(null);
        setTextError(null);
      }
    };

    const runCommit = async (
      save: () => Promise<boolean>,
      focusRef: React.RefObject<HTMLInputElement | null>,
      onSuccess?: () => void,
    ): Promise<boolean> => {
      const promise = (async (): Promise<boolean> => {
        const ok = await save();
        if (!ok) {
          const raw = storeApi.getState().lastError;
          setTextError(raw ? humanizeError(raw, t).message : t('errors.invalidSettings'));
          showTextError(focusRef);
          return false;
        }
        onSuccess?.();
        clearDraftIfUnchanged();
        return true;
      })();
      textCommitInFlightRef.current = promise;
      try {
        return await promise;
      } finally {
        if (textCommitInFlightRef.current === promise) {
          textCommitInFlightRef.current = null;
        }
      }
    };

    if (activeTarget.kind === 'title_page') {
      const nextTitle = d.title.trim();
      if (!nextTitle) {
        setTextError(t('pageDesign.titleEmpty'));
        showTextError(titleInputRef);
        return false;
      }
      const nextSub = d.subtitle.trim() || null;
      const subtitleChanged = (nextSub ?? '') !== savedText.subtitle.trim();
      const nextAuth = d.author.trim() || null;
      if (
        nextTitle === savedText.title.trim() &&
        !subtitleChanged &&
        (nextAuth ?? '') === savedText.author.trim()
      ) {
        clearDraftIfUnchanged();
        return true;
      }
      return runCommit(
        () =>
          updateTypography({
            title: nextTitle,
            ...(subtitleChanged && { subtitle: nextSub }),
            author_line: nextAuth,
          }),
        titleInputRef,
      );
    }

    if (activeTarget.kind === 'divider_page') {
      const next = d.dividerTitle.trim();
      if (!next) {
        setTextError(t('pageDesign.dividerEmpty'));
        showTextError(dividerInputRef);
        return false;
      }
      if (next === savedText.dividerTitle.trim()) {
        clearDraftIfUnchanged();
        return true;
      }
      const targetNodeId = activeTarget.nodeId;
      const returnToBookOptions = activeTarget.returnToBookOptions;
      return runCommit(
        () => updateNode(targetNodeId, next),
        dividerInputRef,
        () => {
          retargetPageDesign({
            kind: 'divider_page',
            nodeId: targetNodeId,
            title: next,
            returnToBookOptions,
          });
        },
      );
    }

    if (activeTarget.kind === 'end_page') {
      const nextTitle = d.endTitle.trim() || null;
      const nextSub = d.endSubtitle.trim() || null;
      if (
        (nextTitle ?? '') === savedText.endTitle.trim() &&
        (nextSub ?? '') === savedText.endSubtitle.trim()
      ) {
        clearDraftIfUnchanged();
        return true;
      }
      return runCommit(
        () =>
          updateTypography({
            end_page_title: nextTitle,
            end_page_subtitle: nextSub,
          }),
        endTitleInputRef,
      );
    }

    if (activeAddedPage) {
      const nextName = d.addedName.trim();
      if (!nextName) {
        setTextError(t('pageDesign.titleEmpty'));
        showTextError(addedNameInputRef);
        return false;
      }
      const nextText = d.addedText.trim() ? d.addedText : null;
      const nextSource = d.addedSource.trim() || null;
      if (
        nextName === savedText.addedName.trim() &&
        (nextText ?? '') === savedText.addedText &&
        (nextSource ?? '') === savedText.addedSource.trim()
      ) {
        clearDraftIfUnchanged();
        return true;
      }
      return runCommit(
        () => patchAddedPage({ name: nextName, text: nextText, source: nextSource }),
        addedNameInputRef,
      );
    }

    return true;
  }, [
    layout,
    savedText,
    activeTarget,
    activeAddedPage,
    patchAddedPage,
    updateTypography,
    updateNode,
    retargetPageDesign,
    storeApi,
    t,
  ]);

  const selectTarget = useCallback(
    async (next: PageDesignTarget) => {
      if (targetToRailId(next) === activeRailId) return;
      const ok = await commitText();
      if (!ok) return;
      const framingOk = await saveFraming();
      if (!framingOk) return;
      retargetPageDesign(next);
    },
    [activeRailId, commitText, saveFraming, retargetPageDesign],
  );

  const flushBeforeClose = useCallback(async (): Promise<boolean> => {
    const ok = await commitText();
    if (!ok) return false;
    const framingOk = await saveFraming();
    if (!framingOk) return false;
    setAddPopoverOpen(false);
    setPendingRemove(null);
    return true;
  }, [commitText, saveFraming]);

  const dismiss = useCallback(
    (opts?: { skipReturnToBookOptions?: boolean }) => setPageDesignTarget(null, opts),
    [setPageDesignTarget],
  );

  const canShowInSpread = Boolean(
    diagnostics &&
      activeEntry &&
      activeEntry.enabled &&
      !activeEntry.inactive_reason &&
      activeEntry.page != null,
  );

  const showInSpread = useCallback(async () => {
    if (!canShowInSpread || !activeEntry?.page) return;
    const ok = await flushBeforeClose();
    if (!ok) return;
    dismiss({ skipReturnToBookOptions: true });
    jumpToSpreadPage(activeEntry.page);
  }, [canShowInSpread, activeEntry, flushBeforeClose, dismiss, jumpToSpreadPage]);

  const confirmRemove = useCallback(async () => {
    if (!pendingRemove || !(await saveFraming())) return;
    const modal = storeApi.getState().activeModal;
    const latest = currentLayout();
    if (!latest) return;
    const remaining = (latest.added_pages ?? []).filter((p) => p.id !== pendingRemove.id);
    const ok = await updateTypography({ added_pages: remaining });
    if (ok && storeApi.getState().activeModal === modal) {
      setPendingRemove(null);
      retargetPageDesign({
        kind: 'title_page',
        returnToBookOptions: activeTarget.returnToBookOptions,
      });
    }
  }, [
    pendingRemove,
    saveFraming,
    storeApi,
    currentLayout,
    updateTypography,
    retargetPageDesign,
    activeTarget.returnToBookOptions,
  ]);

  const activePageTitle =
    activeTarget.kind === 'title_page'
      ? t('pageDesign.slotTitle')
      : activeTarget.kind === 'end_page'
        ? t('pageDesign.slotEnd')
        : activeTarget.kind === 'divider_page'
          ? activeEntry?.title ?? activeTarget.title
          : activeAddedPage?.name ?? activeEntry?.title ?? '';

  const rail = useBookPagesRail({
    bookPages,
    addedPages,
    artworkDiagnostics: volumeSettings?.artwork_diagnostics ?? [],
    maxAddedPages: bounds?.page_design.max_added_pages ?? 0,
    activeTarget,
    activeTitle: activePageTitle,
    addPopoverOpen,
    onAddPopoverOpenChange: setAddPopoverOpen,
    onSelectTarget: (next) => void selectTarget(next),
    onOpenBookOptions: async () => {
      const ok = await flushBeforeClose();
      if (!ok) return;
      dismiss({ skipReturnToBookOptions: true });
      setBookOptionsOpen(true);
    },
    onAddPage: async (page) => {
      if (!(await commitText()) || !(await saveFraming())) return false;
      const latest = currentLayout();
      if (!latest) return false;
      const modal = storeApi.getState().activeModal;
      const nextAdded = [...(latest.added_pages ?? []), page];
      const saved = await updateTypography({ added_pages: nextAdded });
      if (saved && storeApi.getState().activeModal === modal) {
        setDisplay({ tab: 'text', view: 'page' });
        retargetPageDesign({
          kind: 'added_page',
          id: page.id,
          returnToBookOptions: activeTarget.returnToBookOptions,
        });
      }
      return saved;
    },
    isPhone,
  });

  const handleClose = useCallback(async () => {
    if (addPopoverOpen) {
      rail.closeAddPopover(true);
      return;
    }
    if (pendingRemove) {
      setPendingRemove(null);
      return;
    }
    const ok = await flushBeforeClose();
    if (!ok) return;
    dismiss();
  }, [addPopoverOpen, rail, pendingRemove, flushBeforeClose, dismiss]);

  const {
    input: artworkInput,
    uploading,
    accept: acceptArtwork,
    supersede: cancelAssignment,
    select: selectArtwork,
    pick: pickArtwork,
    overwrite: pendingOverwrite,
    cancel: cancelOverwrite,
    confirm: confirmOverwrite,
  } = usePageArtwork(
    activeTarget,
    async () => (await commitText()) && saveFraming(),
    () => setDisplay((current) => current === display ? { tab: 'artwork', view: 'page' } : current),
  );

  if (!volumeSettings || !layout || !bounds) return null;

  const draftFraming = (patch: Partial<PageArtworkFraming>) => {
    cancelAssignment();
    framingRevision.current += 1;
    setFramingDraft((prev) => ({ ...prev, ...patch }));
  };

  const scheduleFramingPatch = (patch: Partial<PageArtworkFraming>) => {
    draftFraming(patch);
    pendingFramingRef.current = { ...pendingFramingRef.current, ...patch };
    if (framingTimerRef.current !== null) window.clearTimeout(framingTimerRef.current);
    framingTimerRef.current = window.setTimeout(() => void saveFraming(), FRAMING_DEBOUNCE_MS);
  };

  const commitFramingImmediate = (patch: Partial<PageArtworkFraming>) => {
    cancelAssignment();
    setFrameBoundHit(null);
    void saveFraming(patch);
  };

  // Compute pan room for X/Y number input disabling
  const minZoom = pageArtworkMinZoom(currentFraming.fit, bounds.page_artwork);
  const diagW = currentArtworkDiagnostic?.width_px ?? 4;
  const diagH = currentArtworkDiagnostic?.height_px ?? 3;
  const samplePlacement = computePreviewPlacement({
    srcW: diagW,
    srcH: diagH,
    frameW:
      currentFraming.fit === 'margins'
        ? Math.max(20, layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm)
        : layout.trim_width_mm,
    frameH:
      currentFraming.fit === 'margins'
        ? Math.max(20, layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm)
        : layout.trim_height_mm,
    fit: currentFraming.fit,
    rotation: currentFraming.rotation,
    zoom: currentFraming.zoom,
    minZoom,
    offsetX: currentFraming.offset_x,
    offsetY: currentFraming.offset_y,
  });

  const renderSignature = [
    volumeSettings.state_version,
    volumeSettings.title,
    volumeSettings.subtitle ?? '',
    volumeSettings.author_line ?? '',
    layout.end_page_title ?? '',
    layout.end_page_subtitle ?? '',
    activeEntry?.title ?? '',
    activeAddedPage
      ? `${activeAddedPage.kind}:${activeAddedPage.name}:${activeAddedPage.text ?? ''}:${activeAddedPage.source ?? ''}`
      : '',
  ].join('|');

  const includeChecked =
    activeTarget.kind === 'title_page'
      ? layout.include_title_page
      : activeTarget.kind === 'end_page'
        ? layout.include_end_page
        : activeTarget.kind === 'divider_page'
          ? true
          : (activeAddedPage?.enabled ?? true);

  const includeTip =
    activeTarget.kind === 'title_page'
      ? t('pageDesign.includeTitleTip')
      : activeTarget.kind === 'end_page'
        ? t('pageDesign.includeEndTip')
        : activeTarget.kind === 'divider_page'
          ? t('pageDesign.includeDividerTip')
          : t('pageDesign.includeAddedTip');

  const identityLine2 = activeEntry?.inactive_reason
    ? activeEntry.inactive_reason === 'divider_continued'
      ? t('pageDesign.inactiveContinued')
      : t('pageDesign.inactiveMissingDivider')
    : !includeChecked
      ? t('pageDesign.notPrinted')
      : activeEntry?.page != null
        ? `${activeEntry.exact ? '' : '~'}${t('canvas.pageNum', { page: activeEntry.page })}`
        : '';

  const handleToggleInclude = (enabled: boolean) => {
    if (activeTarget.kind === 'title_page') {
      void updateTypography({ include_title_page: enabled });
    } else if (activeTarget.kind === 'end_page') {
      void updateTypography({ include_end_page: enabled });
    } else if (activeAddedPage) {
      void patchAddedPage({ enabled });
    }
  };

  const formValues: BookPagesFormValues = {
    targetKind: activeTarget.kind,
    hasArtwork: Boolean(currentAssetId),
    fit: currentFraming.fit,
    rotation: currentFraming.rotation,
    zoom: currentFraming.zoom,
    offset_x: currentFraming.offset_x,
    offset_y: currentFraming.offset_y,
    addedKind: activeAddedPage?.kind ?? 'dedication',
    addedPosition: activeAddedPage ? positionToOptionValue(activeAddedPage.position) : 'after_title',
    addedStartsOn: activeAddedPage?.starts_on ?? 'recto',
    addedListInContents: activeAddedPage?.list_in_contents ?? false,
  };

  const sectionsContext: BookPagesOptionsContext = {
    activeTarget,
    activeAddedPage,
    volumeSettings,
    bookPages,
    addedPages,
    images,
    savedPageAssets: localAssets?.pages ?? [],
    bounds,
    textDrafts,
    textError,
    onRegisterInput: registerInput,
    currentAssetId,
    currentFraming,
    artworkDiagnostic: currentArtworkDiagnostic,
    frameBoundHit,
    canPanX: samplePlacement.canPanX,
    canPanY: samplePlacement.canPanY,
    uploading,
    t,
    onTextChange: (patch) => {
      cancelAssignment();
      const nextOverride = { ...(textDraftOverrideRef.current ?? {}), ...patch };
      textDraftOverrideRef.current = nextOverride;
      setTextDraftOverride(nextOverride);
      if (textError) setTextError(null);
    },
    onCommitText: commitText,
    onAssignArtwork: selectArtwork,
    onTriggerUpload: pickArtwork,
    onChangeFramingImmediate: commitFramingImmediate,
    onChangeFramingDebounced: scheduleFramingPatch,
    onResetFraming: () => commitFramingImmediate({ ...DEFAULT_PAGE_FRAMING }),
    onUpdateAddedPage: async (patch, bringSpreadForward) => {
      if (await patchAddedPage(patch) && bringSpreadForward && currentLayout()) {
        setDisplay((current) => current === display ? { ...current, view: 'spread' } : current);
      }
    },
    onMoveAddedPage: (dir) => {
      const pages = currentLayout()?.added_pages;
      if (!activeAddedPage || !pages) return;
      const next = moveAddedPage(pages, bookPages, activeAddedPage.id, dir);
      if (next) void updateTypography({ added_pages: next });
    },
    onRequestRemoveAddedPage: () => {
      if (activeAddedPage) {
        setPendingRemove({ id: activeAddedPage.id, name: activeAddedPage.name });
      }
    },
  };

  const baseMetrics = initialMetrics ?? {
    pages: curPages,
    sheets: curSheets,
    blanks: curBlanks,
  };
  const footerState: BookPagesFooterState = {
    exact: exactNumbers,
    pages: curPages,
    sheets: curSheets,
    blanks: curBlanks,
    deltaPages: curPages - baseMetrics.pages,
    deltaSheets: curSheets - baseMetrics.sheets,
    deltaBlanks: curBlanks - baseMetrics.blanks,
    canShowInSpread,
    pendingRemove,
  };

  const pageOff = activeEntry ? !activeEntry.enabled || Boolean(activeEntry.inactive_reason) : false;
  const multiBook = (structure?.volumes.length ?? 0) > 1;
  const dialogTitle = multiBook
    ? `${t('pageDesign.dialogTitle')} · ${t('pane.volBadge', { id: activeVolumeId })}`
    : t('pageDesign.dialogTitle');

  const stageTools =
    pageOff || !exactNumbers ? (
      <>
        {pageOff && (
          <QBadge tone="neutral" testId="book-pages-not-printed-badge">
            {t('pageDesign.notPrinted')}
          </QBadge>
        )}
        {!exactNumbers && (
          <QBadge tone="neutral" title={t('bookOpt.previewEstimatedTip')}>
            {t('bookOpt.previewEstimated')}
          </QBadge>
        )}
      </>
    ) : undefined;

  return (
    <>
      <input
        ref={artworkInput}
        disabled={uploading}
        type="file"
        accept={ACCEPTED_ARTWORK_TYPES}
        aria-label={t('pageDesign.importArtwork')}
        className="q-sr-only"
        data-testid="page-design-file-input"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = '';
          if (file) acceptArtwork(file);
        }}
      />

      <BookPagesOptionsShell
        sectionsContext={sectionsContext}
        open={open}
        onOpenChange={(next) => {
          if (!next) void handleClose();
        }}
        title={dialogTitle}
        size="xl"
        testId="page-design-dialog"
        workspaceTestId="book-pages-workspace"
        values={formValues}
        bounds={bounds.page_artwork}
        onChange={() => {}}
        sectionId={activeTab}
        onSectionChange={(id) => setDisplay((current) => ({ ...current, tab: id as BookPagesTab }))}
        float={rail.float}
        subjects={{
          label: t('pageDesign.dialogTitle'),
          tabsLabel: t('images.tabsLabel'),
          listTestId: 'book-pages-rail-list',
          activeId: activeRailId,
          items: () => rail.items,
          onSelect: (id) => {
            const entry = bookPages.find((r) => keyToRailId(r.key) === id);
            if (!entry) return;
            const next = railEntryToTarget(entry, activeTarget.returnToBookOptions);
            if (next) void selectTarget(next);
          },
          top: rail.top,
          bottom: rail.bottom,
          phoneRail: rail.phoneRail,
          head: (
            <div className={styles.identityHeader} data-testid="book-pages-controls">
              <div className={styles.identityLine1}>
                <h3 className={styles.identityTitle}>
                  <PageFrame size={15} aria-hidden="true" />
                  <span data-testid="book-pages-active-title">{activePageTitle}</span>
                </h3>
                <span className={`${styles.identityLine2} q-mono`}>{identityLine2}</span>
              </div>
              <div className={styles.includeRow} title={includeTip}>
                <span className={styles.includeLabel}>{t('pageDesign.include')}</span>
                <QSwitch
                  label={t('pageDesign.include')}
                  hideLabel
                  checked={includeChecked}
                  disabled={activeTarget.kind === 'divider_page'}
                  title={includeTip}
                  testId="page-design-include-switch"
                  onChange={handleToggleInclude}
                />
              </div>
            </div>
          ),
        }}
        preview={{
          ariaLabel: t('pageDesign.dialogTitle'),
          viewSwitchAriaLabel: t('impose.preview.tabsLabel'),
          viewSwitchTestId: 'book-pages-view-switch',
          testId: 'book-pages-stage',
          stageTestId: 'book-pages-stage-surface',
          pending: stagePending,
          pendingLabel: t('common.loading'),
          view,
          onViewChange: (next) => setDisplay((current) => ({ ...current, view: next })),
          views: [
            { id: 'page', label: t('images.viewPage'), icon: <PageFrame size={13} /> },
            { id: 'spread', label: t('topbar.viewSpread'), icon: <BookOpen size={13} /> },
          ],
          render: ({ view: activeView }) => ({
            tools: stageTools,
            caption:
              activeView === 'page'
                ? formatBookPagesCaption(activeEntry, layout, t, formatNumber)
                : undefined,
            figure: (
              <BookPagesStage
                activeTarget={activeTarget}
                activeEntry={activeEntry}
                activeAddedPage={activeAddedPage}
                layout={layout}
                bounds={bounds}
                assetId={currentAssetId}
                bookImageIds={bookImageIds}
                framing={currentFraming}
                view={activeView}
                activeTab={activeTab}
                renderSignature={renderSignature}
                onPendingChange={setStagePending}
                onDraftFraming={(next, boundHit) => {
                  draftFraming(next);
                  if (boundHit !== undefined) setFrameBoundHit(boundHit);
                }}
                onCommitFraming={(next) => commitFramingImmediate(next)}
                onCancelFraming={() => {
                  setFramingDraft(null);
                  setFrameBoundHit(null);
                }}
                onStepFraming={(next, boundHit) => {
                  if (boundHit !== undefined) setFrameBoundHit(boundHit);
                  scheduleFramingPatch(next);
                }}
              />
            ),
          }),
        }}
        footer={{
          start: <BookPagesFooterStart state={footerState} />,
          end: () => (
            <BookPagesFooterEnd
              state={footerState}
              onShowInSpread={() => void showInSpread()}
              onCancelRemove={() => setPendingRemove(null)}
              onConfirmRemove={() => void confirmRemove()}
              onRequestClose={() => void handleClose()}
            />
          ),
        }}
      />

      {/* Overwrite confirm dialog for artwork import */}
      <QDialog
        open={pendingOverwrite !== null}
        onOpenChange={(next) => {
          if (!next) cancelOverwrite();
        }}
        title={t('assets.overwriteTitle')}
        size="sm"
        testId="page-design-overwrite-confirm"
        confirm
        footer={
          pendingOverwrite && (
            <>
              <QButton variant="secondary" size="sm" onClick={cancelOverwrite}>
                {t('common.cancel')}
              </QButton>
              <QButton
                variant="primary"
                size="sm"
                testId="confirm-page-design-overwrite"
                onClick={confirmOverwrite}
              >
                {t('assets.replaceAll')}
              </QButton>
            </>
          )
        }
      >
        {pendingOverwrite && (
          <p className={styles.overwriteText}>
            {t(pendingOverwrite.inBook ? 'assets.overwriteInBook' : 'assets.overwriteSingle', {
              id: pendingOverwrite.assetId,
              file: pendingOverwrite.file.name,
            })}
          </p>
        )}
      </QDialog>
    </>
  );
}

type BookPagesOptionsShellProps = Omit<
  QOptionsDialogProps<BookPagesFormValues, never, BookPagesView>,
  'sections'
> & { sectionsContext: BookPagesOptionsContext };

/**
 * Builds the sections from props, not in the dialog's render: the context carries callbacks that
 * read the dialog's refs, and the React Compiler lint forbids passing those to a plain call there.
 */
function BookPagesOptionsShell({ sectionsContext, ...props }: BookPagesOptionsShellProps) {
  return <QOptionsDialog {...props} sections={buildBookPagesSections(sectionsContext)} />;
}
