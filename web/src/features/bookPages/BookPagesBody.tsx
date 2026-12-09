import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react';
import { formatByteLimit, humanizeError } from '@/client/humanizeError';
import type {
  AddedPage,
  BookPageEntry,
  PageArtworkFraming,
} from '@/client/types';
import { computePreviewPlacement, DEFAULT_PAGE_FRAMING } from '@/features/panels/artworkFraming';
import { useI18n } from '@/i18n';
import {
  type PageDesignTarget,
  selectPageDesignTarget,
  useStudioShallow,
  useStudioStoreApi,
} from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import {
  BookPagesControls,
  type BookPagesFieldRefs,
  type BookPagesTextDrafts,
} from './BookPagesControls';
import {
  artworkAssignmentPatchForTarget,
  assetForBookPageTarget,
  type BookPagesTab,
  type BookPagesView,
  framingForBookPageTarget,
  framingPatchForTarget,
  keyToRailId,
  moveAddedPage,
  pageArtworkMinZoom,
  targetToRailId,
  uploadedArtworkAssetId,
} from './bookPagesModel';
import { BookPagesRail } from './BookPagesRail';
import { BookPagesStage } from './BookPagesStage';
import styles from './BookPages.module.css';

const FRAMING_DEBOUNCE_MS = 250;
const ACCEPTED_ARTWORK_TYPES =
  'image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg';

export interface BookPagesFooterState {
  exact: boolean;
  pages: number;
  sheets: number;
  blanks: number;
  deltaPages: number;
  deltaSheets: number;
  deltaBlanks: number;
  canShowInSpread: boolean;
  pendingRemove: { id: string; name: string } | null;
}

export interface BookPagesBodyHandle {
  flushBeforeClose: () => Promise<boolean>;
  showInSpread: () => void;
  confirmRemove: () => Promise<void>;
  cancelRemove: () => void;
}

export interface BookPagesBodyProps {
  bodyRef?: React.Ref<BookPagesBodyHandle>;
  onClose?: (opts?: { skipReturnToBookOptions?: boolean }) => void;
  onFooterStateChange?: (state: BookPagesFooterState) => void;
}

/**
 * Pure shell-agnostic Book Pages studio body (`DA-10`, `bookpages/spec.md` Variant A):
 * Mounts inside desktop `BookPagesDialog` and Wave 3 phone sheets without duplicating logic.
 */
export function BookPagesBody({
  bodyRef,
  onClose,
  onFooterStateChange,
}: BookPagesBodyProps) {
  const { t } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    structure,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    images,
    localAssets,
    pageDesignTarget,
    retargetPageDesign,
    setBookOptionsOpen,
    setActiveSpreadPage,
    switchCanvasView,
    updateTypography,
    updateNode,
    registerCraftAsset,
    refreshAssets,
    pushToast,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    images: s.images,
    localAssets: s.localAssets,
    pageDesignTarget: selectPageDesignTarget(s),
    retargetPageDesign: s.retargetPageDesign,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setActiveSpreadPage: s.setActiveSpreadPage,
    switchCanvasView: s.switchCanvasView,
    updateTypography: s.updateTypography,
    updateNode: s.updateNode,
    registerCraftAsset: s.registerCraftAsset,
    refreshAssets: s.refreshAssets,
    pushToast: s.pushToast,
  }));

  const isPhone = usePhoneLayout();
  const [view, setView] = useState<BookPagesView>('page');
  const [activeTab, setActiveTab] = useState<BookPagesTab>('text');
  const [addPopoverOpen, setAddPopoverOpen] = useState(false);
  const [framingDraft, setFramingDraft] = useState<Partial<PageArtworkFraming> | null>(null);
  const [frameBoundHit, setFrameBoundHit] = useState<'min' | 'max' | null>(null);
  const [textDraftOverride, setTextDraftOverride] = useState<Partial<BookPagesTextDrafts> | null>(
    null,
  );
  const [textError, setTextError] = useState<string | null>(null);
  const [uploading, setUploading] = useState(false);
  const [thumbRev, setThumbRev] = useState(0);
  const [pendingOverwrite, setPendingOverwrite] = useState<{
    assetId: string;
    file: File;
    inBook?: boolean;
  } | null>(null);
  const [pendingRemove, setPendingRemove] = useState<{ id: string; name: string } | null>(null);

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const framingTimerRef = useRef<number | null>(null);
  const pendingFramingRef = useRef<Partial<PageArtworkFraming>>({});
  const textDraftOverrideRef = useRef<Partial<BookPagesTextDrafts> | null>(null);
  const textCommitInFlightRef = useRef<Promise<boolean> | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const dividerInputRef = useRef<HTMLInputElement | null>(null);
  const endTitleInputRef = useRef<HTMLInputElement | null>(null);
  const addedNameInputRef = useRef<HTMLInputElement | null>(null);
  const fieldRefs = useMemo<BookPagesFieldRefs>(
    () => ({
      title: titleInputRef,
      divider: dividerInputRef,
      endTitle: endTitleInputRef,
      addedName: addedNameInputRef,
    }),
    [],
  );

  useEffect(() => {
    if (!localAssets) void refreshAssets();
  }, [localAssets, refreshAssets]);

  const layout = volumeSettings?.layout ?? null;
  const bounds = volumeSettings?.bounds ?? structure?.bounds;
  const activeTarget = useMemo<PageDesignTarget>(
    () => pageDesignTarget ?? { kind: 'title_page' },
    [pageDesignTarget],
  );
  const activeRailId = targetToRailId(activeTarget);
  const layoutRef = useRef(layout);
  const activeTargetRef = useRef(activeTarget);
  useEffect(() => {
    layoutRef.current = layout;
    activeTargetRef.current = activeTarget;
  }, [layout, activeTarget]);

  // Capture opening metrics once so footer deltas show exact change since dialog opened.
  const activeVolEst = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const activePlan =
    volumeSettings?.compiled_signature_plan ??
    diagnostics?.signature_plan ??
    activeVolEst?.estimated_signature_plan ??
    null;
  const exactNumbers = Boolean(volumeSettings?.compiled_signature_plan ?? diagnostics);
  const curPages =
    diagnostics?.total_pages ??
    activePlan?.logical_pages ??
    activeVolEst?.estimated_pages ??
    0;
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

  // Reset per-page transient state when target changes
  const [prevRailId, setPrevRailId] = useState(activeRailId);
  if (prevRailId !== activeRailId) {
    setPrevRailId(activeRailId);
    setFramingDraft(null);
    setFrameBoundHit(null);
    setTextDraftOverride(null);
    setTextError(null);
    setPendingRemove(null);
  }

  // Flush any pending debounced framing patch and clear timer on unmount (matches IllustrationsBody).
  useEffect(() => {
    return () => {
      if (framingTimerRef.current !== null) {
        window.clearTimeout(framingTimerRef.current);
        framingTimerRef.current = null;
      }
      const pending = pendingFramingRef.current;
      pendingFramingRef.current = {};
      if (layoutRef.current && Object.keys(pending).length > 0) {
        void storeApi
          .getState()
          .updateTypography(framingPatchForTarget(layoutRef.current, activeTargetRef.current, pending));
      }
    };
  }, [storeApi]);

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

  const flushFraming = useCallback(async () => {
    if (!layout) return;
    if (framingTimerRef.current !== null) {
      window.clearTimeout(framingTimerRef.current);
      framingTimerRef.current = null;
    }
    const pending = pendingFramingRef.current;
    pendingFramingRef.current = {};
    if (Object.keys(pending).length > 0) {
      await updateTypography(framingPatchForTarget(layout, activeTarget, pending));
      setFramingDraft(null);
    }
  }, [layout, activeTarget, updateTypography]);

  // Commit-on-blur / Enter / selection-change / close text handler (spec 2.10) with in-flight guard.
  const commitText = useCallback(async (): Promise<boolean> => {
    if (textCommitInFlightRef.current) {
      const prevOk = await textCommitInFlightRef.current;
      if (!prevOk || textDraftOverrideRef.current === null) return prevOk;
    }
    const overrideSnapshot = textDraftOverrideRef.current;
    if (!layout || !overrideSnapshot) return true;
    const d = { ...savedText, ...overrideSnapshot };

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
          focusRef.current?.focus();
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
        titleInputRef.current?.focus();
        return false;
      }
      const nextSub = d.subtitle.trim() || null;
      const nextAuth = d.author.trim() || null;
      if (
        nextTitle === savedText.title.trim() &&
        (nextSub ?? '') === savedText.subtitle.trim() &&
        (nextAuth ?? '') === savedText.author.trim()
      ) {
        clearDraftIfUnchanged();
        return true;
      }
      return runCommit(
        () =>
          updateTypography({
            title: nextTitle,
            subtitle: nextSub,
            author_line: nextAuth,
          }),
        titleInputRef,
      );
    }

    if (activeTarget.kind === 'divider_page') {
      const next = d.dividerTitle.trim();
      if (!next) {
        setTextError(t('pageDesign.dividerEmpty'));
        dividerInputRef.current?.focus();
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
        addedNameInputRef.current?.focus();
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
      const nextAdded = addedPages.map((p) =>
        p.id === activeAddedPage.id
          ? { ...p, name: nextName, text: nextText, source: nextSource }
          : p,
      );
      return runCommit(
        () => updateTypography({ added_pages: nextAdded }),
        addedNameInputRef,
      );
    }

    return true;
  }, [
    layout,
    savedText,
    activeTarget,
    activeAddedPage,
    addedPages,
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
      await flushFraming();
      retargetPageDesign(next);
    },
    [activeRailId, commitText, flushFraming, retargetPageDesign],
  );

  const flushBeforeClose = useCallback(async (): Promise<boolean> => {
    const ok = await commitText();
    if (!ok) return false;
    await flushFraming();
    setAddPopoverOpen(false);
    setPendingRemove(null);
    return true;
  }, [commitText, flushFraming]);

  const canShowInSpread = Boolean(
    diagnostics && activeEntry && activeEntry.enabled && !activeEntry.inactive_reason && activeEntry.page != null,
  );

  const showInSpread = useCallback(async () => {
    if (!canShowInSpread || !activeEntry?.page) return;
    const ok = await flushBeforeClose();
    if (!ok) return;
    onClose?.({ skipReturnToBookOptions: true });
    switchCanvasView('spread', { syncPosition: false });
    setActiveSpreadPage(activeEntry.page);
  }, [canShowInSpread, activeEntry, flushBeforeClose, onClose, switchCanvasView, setActiveSpreadPage]);

  const confirmRemove = useCallback(async () => {
    if (!pendingRemove) return;
    const remaining = addedPages.filter((p) => p.id !== pendingRemove.id);
    const ok = await updateTypography({ added_pages: remaining });
    if (ok) {
      setPendingRemove(null);
      retargetPageDesign({
        kind: 'title_page',
        returnToBookOptions: activeTarget.returnToBookOptions,
      });
    }
  }, [pendingRemove, addedPages, updateTypography, retargetPageDesign, activeTarget.returnToBookOptions]);

  useImperativeHandle(
    bodyRef,
    () => ({
      flushBeforeClose,
      showInSpread: () => {
        void showInSpread();
      },
      confirmRemove,
      cancelRemove: () => setPendingRemove(null),
    }),
    [flushBeforeClose, showInSpread, confirmRemove],
  );

  useEffect(() => {
    const base = initialMetrics ?? {
      pages: curPages,
      sheets: curSheets,
      blanks: curBlanks,
    };
    onFooterStateChange?.({
      exact: exactNumbers,
      pages: curPages,
      sheets: curSheets,
      blanks: curBlanks,
      deltaPages: curPages - base.pages,
      deltaSheets: curSheets - base.sheets,
      deltaBlanks: curBlanks - base.blanks,
      canShowInSpread,
      pendingRemove,
    });
  }, [
    onFooterStateChange,
    exactNumbers,
    curPages,
    curSheets,
    curBlanks,
    initialMetrics,
    canShowInSpread,
    pendingRemove,
  ]);

  if (!volumeSettings || !layout || !bounds) return null;

  const scheduleFramingPatch = (patch: Partial<PageArtworkFraming>) => {
    setFramingDraft((prev) => ({ ...(prev ?? {}), ...patch }));
    pendingFramingRef.current = { ...pendingFramingRef.current, ...patch };
    if (framingTimerRef.current !== null) window.clearTimeout(framingTimerRef.current);
    framingTimerRef.current = window.setTimeout(() => {
      framingTimerRef.current = null;
      const toSend = pendingFramingRef.current;
      pendingFramingRef.current = {};
      if (Object.keys(toSend).length > 0) {
        void updateTypography(framingPatchForTarget(layout, activeTarget, toSend)).then(() => {
          setFramingDraft(null);
        });
      }
    }, FRAMING_DEBOUNCE_MS);
  };

  const commitFramingImmediate = (patch: Partial<PageArtworkFraming>) => {
    if (framingTimerRef.current !== null) {
      window.clearTimeout(framingTimerRef.current);
      framingTimerRef.current = null;
    }
    const merged = { ...pendingFramingRef.current, ...patch };
    pendingFramingRef.current = {};
    setFramingDraft(null);
    setFrameBoundHit(null);
    void updateTypography(framingPatchForTarget(layout, activeTarget, merged));
  };

  const assignArtwork = async (assetId: string | null, forceReset = false) => {
    if (framingTimerRef.current !== null) {
      window.clearTimeout(framingTimerRef.current);
      framingTimerRef.current = null;
      pendingFramingRef.current = {};
    }
    setFramingDraft(null);
    const resetFraming = assetId !== null && (forceReset || assetId !== currentAssetId);
    await updateTypography(artworkAssignmentPatchForTarget(layout, activeTarget, assetId, resetFraming));
  };

  const uploadArtwork = async (assetId: string, file: File, overwrite: boolean) => {
    setUploading(true);
    try {
      const ok = await registerCraftAsset('pages', assetId, file, overwrite, {
        onConflict: () => setPendingOverwrite({ assetId, file, inBook: true }),
      });
      if (!ok) return;
      setThumbRev((n) => n + 1);
      await assignArtwork(assetId, true);
      setActiveTab('artwork');
    } finally {
      setUploading(false);
    }
  };

  const handleUploadFile = async (file: File) => {
    const maxBytes = bounds?.image.max_asset_bytes;
    if (typeof maxBytes === 'number' && file.size > maxBytes) {
      pushToast('danger', t('errors.imageTooLarge', { size: formatByteLimit(maxBytes, t) }));
      return;
    }
    const assetId = uploadedArtworkAssetId(file.name, activeTarget);
    if (localAssets?.pages.includes(assetId)) {
      setPendingOverwrite({ assetId, file });
      return;
    }
    await uploadArtwork(assetId, file, false);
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

  // Layout asset map for rail thumb glyphs
  const layoutAssets = {
    title: {
      assetId: layout.title_page_asset ?? null,
      fit: layout.title_page_framing?.fit ?? 'contain',
    },
    dividers: Object.fromEntries(
      Object.entries(layout.divider_page_assets ?? {}).map(([k, v]) => [
        k,
        { assetId: v, fit: layout.divider_page_framings?.[k]?.fit ?? 'contain' },
      ]),
    ),
    end: {
      assetId: layout.end_page_asset ?? null,
      fit: layout.end_page_framing?.fit ?? 'contain',
    },
    added: Object.fromEntries(
      addedPages.map((p) => [p.id, { assetId: p.asset_id ?? null, fit: p.framing.fit }]),
    ),
  };

  // Signature for core SVG preview cache invalidation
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

  const activePageTitle =
    activeTarget.kind === 'title_page'
      ? t('pageDesign.slotTitle')
      : activeTarget.kind === 'end_page'
        ? t('pageDesign.slotEnd')
        : activeTarget.kind === 'divider_page'
          ? activeEntry?.title ?? activeTarget.title
          : activeAddedPage?.name ?? activeEntry?.title ?? '';

  return (
    <div className={styles.studioHost}>
      <div className={styles.studioBody} data-testid="book-pages-workspace">
      <input
        ref={fileInputRef}
        type="file"
        accept={ACCEPTED_ARTWORK_TYPES}
        aria-label={t('pageDesign.importArtwork')}
        className="q-sr-only"
        data-testid="page-design-file-input"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = '';
          if (file) void handleUploadFile(file);
        }}
      />

      {/* Left Rail (desktop/tablet) or Phone Picker Bar + Sheets */}
      <BookPagesRail
        phoneMode={isPhone}
        activeTitle={activePageTitle}
        bookPages={bookPages}
        addedPages={addedPages}
        artworkDiagnostics={volumeSettings.artwork_diagnostics ?? []}
        bookImageIds={bookImageIds}
        layoutAssets={layoutAssets}
        bounds={bounds}
        activeTarget={activeTarget}
        addPopoverOpen={addPopoverOpen}
        onAddPopoverOpenChange={setAddPopoverOpen}
        onSelectTarget={(next) => void selectTarget(next)}
        onOpenBookOptions={async () => {
          const ok = await flushBeforeClose();
          if (!ok) return;
          onClose?.({ skipReturnToBookOptions: true });
          setBookOptionsOpen(true);
        }}
        onAddPage={async (page) => {
          const ok = await commitText();
          if (!ok) return;
          const nextAdded = [...addedPages, page];
          const saved = await updateTypography({ added_pages: nextAdded });
          if (saved) {
            setActiveTab('text');
            retargetPageDesign({
              kind: 'added_page',
              id: page.id,
              returnToBookOptions: activeTarget.returnToBookOptions,
            });
          }
        }}
      />

      {/* Center Preview Stage */}
      <BookPagesStage
        activeTarget={activeTarget}
        activeEntry={activeEntry}
        activeAddedPage={activeAddedPage}
        layout={layout}
        bounds={bounds}
        assetId={currentAssetId}
        bookImageIds={bookImageIds}
        framing={currentFraming}
        rev={thumbRev}
        view={view}
        onViewChange={setView}
        activeTab={activeTab}
        exactNumbers={exactNumbers}
        renderSignature={renderSignature}
        onDraftFraming={(next, boundHit) => {
          setFramingDraft((prev) => ({ ...(prev ?? {}), ...next }));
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

      {/* Right Controls Column */}
      <BookPagesControls
        activeTarget={activeTarget}
        activeEntry={activeEntry}
        activeAddedPage={activeAddedPage}
        volumeSettings={volumeSettings}
        bookPages={bookPages}
        addedPages={addedPages}
        images={images}
        savedPageAssets={localAssets?.pages ?? []}
        bounds={bounds}
        activeTab={activeTab}
        onTabChange={setActiveTab}
        textDrafts={textDrafts}
        textError={textError}
        fieldRefs={fieldRefs}
        onTextChange={(patch) => {
          const nextOverride = { ...(textDraftOverrideRef.current ?? {}), ...patch };
          textDraftOverrideRef.current = nextOverride;
          setTextDraftOverride(nextOverride);
          if (textError) setTextError(null);
        }}
        onCommitText={commitText}
        onToggleInclude={(enabled) => {
          if (activeTarget.kind === 'title_page') {
            void updateTypography({ include_title_page: enabled });
          } else if (activeTarget.kind === 'end_page') {
            void updateTypography({ include_end_page: enabled });
          } else if (activeAddedPage) {
            const nextAdded = addedPages.map((p) =>
              p.id === activeAddedPage.id ? { ...p, enabled } : p,
            );
            void updateTypography({ added_pages: nextAdded });
          }
        }}
        currentAssetId={currentAssetId}
        currentFraming={currentFraming}
        artworkDiagnostic={currentArtworkDiagnostic}
        frameBoundHit={frameBoundHit}
        canPanX={samplePlacement.canPanX}
        canPanY={samplePlacement.canPanY}
        uploading={uploading}
        onAssignArtwork={(assetId) => void assignArtwork(assetId)}
        onTriggerUpload={() => fileInputRef.current?.click()}
        onChangeFramingImmediate={commitFramingImmediate}
        onChangeFramingDebounced={scheduleFramingPatch}
        onResetFraming={() => commitFramingImmediate({ ...DEFAULT_PAGE_FRAMING })}
        onUpdateAddedPage={(patch, bringSpreadForward) => {
          if (!activeAddedPage) return;
          if (bringSpreadForward) setView('spread');
          const nextAdded = addedPages.map((p) =>
            p.id === activeAddedPage.id ? { ...p, ...patch } : p,
          );
          void updateTypography({ added_pages: nextAdded });
        }}
        onMoveAddedPage={(dir) => {
          if (!activeAddedPage) return;
          const next = moveAddedPage(addedPages, bookPages, activeAddedPage.id, dir);
          if (next) void updateTypography({ added_pages: next });
        }}
        onRequestRemoveAddedPage={() => {
          if (activeAddedPage) {
            setPendingRemove({ id: activeAddedPage.id, name: activeAddedPage.name });
          }
        }}
      />

      {/* Overwrite confirm dialog for artwork import */}
      <QDialog
        open={pendingOverwrite !== null}
        onOpenChange={(next) => {
          if (!next) setPendingOverwrite(null);
        }}
        title={t('assets.overwriteTitle')}
        size="sm"
        testId="page-design-overwrite-confirm"
        confirm
        footer={
          pendingOverwrite && (
            <>
              <QButton variant="secondary" size="sm" onClick={() => setPendingOverwrite(null)}>
                {t('common.cancel')}
              </QButton>
              <QButton
                variant="primary"
                size="sm"
                testId="confirm-page-design-overwrite"
                onClick={() => {
                  const target = pendingOverwrite;
                  setPendingOverwrite(null);
                  void uploadArtwork(target.assetId, target.file, true);
                }}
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
      </div>
    </div>
  );
}
