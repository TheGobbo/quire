import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { rangeFieldPath } from '@/client/humanizeError';
import type { AddedPage, BookPageEntry, PageArtworkFraming } from '@/client/types';
import { DEFAULT_PAGE_FRAMING, isDefaultPageFraming } from '@/features/panels/artworkFraming';
import { useOptionDrafts } from '@/features/useOptionDrafts';
import { useSectionReset } from '@/features/useSectionReset';
import { useI18n } from '@/i18n';
import { isCompileCurrent, suspendedModalsOf } from '@/state/store/helpers';
import type { BookEditGuard, FieldRefusal } from '@/state/store/types';
import { findNodeSummary } from '@/state/structureTree';
import {
  type PageDesignTarget,
  type StudioState,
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
import { BookOpen, PageFrame, RotateCcw } from '@/ui/icons';
import { canShowFieldError } from '@/ui/options/QOptionsFieldNote';
import {
  BOOK_PAGES_RESET_FIELDS,
  bookPagesBounds,
  type BookPagesFocusField,
  type BookPagesFormValues,
  type BookPagesOptionsContext,
  type BookPagesTextDrafts,
  buildBookPagesSections,
  ornamentPatch,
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
  isArtworkOnAnotherPage,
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
import { usePageArtworkImage } from './usePageArtworkImage';
import styles from './BookPages.module.css';

const FRAMING_DEBOUNCE_MS = 250;
const ACCEPTED_ARTWORK_TYPES =
  'image/png,image/jpeg,image/webp,image/gif,image/svg+xml,.png,.jpg,.jpeg,.webp,.gif,.svg';

const pageTextFields: Record<string, BookPagesFocusField> = {
  'volume title': 'title',
  'volume subtitle': 'subtitle',
  'volume author_line': 'author',
  end_page_title: 'endTitle',
  end_page_subtitle: 'endSubtitle',
  'added_pages.name': 'addedName',
  'added_pages.text': 'addedText',
  'added_pages.source': 'addedSource',
};

function textChanged(saved: BookPagesTextDrafts, draft: Partial<BookPagesTextDrafts>) {
  return (Object.keys(draft) as BookPagesFocusField[]).some((field) => {
    const next = draft[field] ?? '';
    // The body preserves whitespace unless the entire field is blank.
    if (field === 'addedText') return (next.trim() ? next : '') !== saved[field];
    return next.trim() !== saved[field].trim();
  });
}

function compiledPages(state: StudioState) {
  return isCompileCurrent(state) ? state.diagnostics?.total_pages ?? 0 : 0;
}

function spreadDestination(entry: BookPageEntry | null | undefined, pages: number) {
  if (!entry?.enabled || entry.inactive_reason) return 'inactive';
  return entry.exact && entry.page && entry.page <= pages ? entry.page : 'estimated';
}

/**
 * Book Pages dialog built on the shared `QOptionsDialog` shell (`Subjects` rail, `Text` /
 * `Ornament` / `Artwork` / `Placement` tabs, and direct-manipulation artwork stage).
 * Live commit-on-blur with remove-first Escape handling and inline overwrite alert.
 */
export function BookPagesDialog() {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const { begin, invalidate } = useOptionDrafts('pageDesign');
  const sectionReset = useSectionReset();
  const isPhone = usePhoneLayout();
  const {
    structure,
    projectGen,
    assetVersion,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    compiledPageCount,
    images,
    localAssets,
    open,
    suspended,
    pageDesignTarget,
    setPageDesignTarget,
    retargetPageDesign,
    setBookOptionsOpen,
    setAssetsOpen,
    jumpToSpreadPage,
    updateTypography,
    updateNode,
    refreshAssets,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    projectGen: s.projectGen,
    assetVersion: s.assetVersion,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    compiledPageCount: compiledPages(s),
    images: s.images,
    localAssets: s.localAssets,
    open: s.activeModal?.kind === 'pageDesign',
    suspended: suspendedModalsOf(s).includes('pageDesign'),
    pageDesignTarget: selectPageDesignTarget(s),
    setPageDesignTarget: s.setPageDesignTarget,
    retargetPageDesign: s.retargetPageDesign,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setAssetsOpen: s.setAssetsOpen,
    jumpToSpreadPage: s.jumpToSpreadPage,
    updateTypography: s.updateTypography,
    updateNode: s.updateNode,
    refreshAssets: s.refreshAssets,
  }));

  const [display, setDisplay] = useState<{ tab: BookPagesTab; view: BookPagesView }>({
    tab: pageDesignTarget?.openTab ?? 'text',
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
  const [textError, setTextError] = useState<BookPagesOptionsContext['textError']>(null);
  const [pendingRemove, setPendingRemove] = useState<{ id: string; name: string } | null>(null);

  const framingTimerRef = useRef<number | null>(null);
  const pendingFramingRef = useRef<Partial<PageArtworkFraming>>({});
  const framingRevision = useRef(0);
  const framingGuard = useRef<BookEditGuard | null>(null);
  const framingSave = useRef<Promise<boolean> | null>(null);
  const textDraftOverrideRef = useRef<Partial<BookPagesTextDrafts> | null>(null);
  const textCommitInFlightRef = useRef<{
    draft: Partial<BookPagesTextDrafts>;
    promise: Promise<boolean>;
  } | null>(null);
  const textInputs = useRef<
    Partial<Record<BookPagesFocusField, HTMLInputElement | HTMLTextAreaElement | null>>
  >({});
  const editedField = useRef<BookPagesFocusField>('title');
  const textEdits = useRef<Partial<Record<BookPagesFocusField, number>>>({});
  const pendingTextFocusRef = useRef<BookPagesFocusField | null>(null);
  useLayoutEffect(() => {
    const field = pendingTextFocusRef.current;
    if (!field) return;
    pendingTextFocusRef.current = null;
    textInputs.current[field]?.focus();
  });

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

  // Queued gestures on one image advance together, only on an acknowledged edit.
  const writeFraming = useCallback((target: PageDesignTarget, pending: Partial<PageArtworkFraming>) => {
    const state = storeApi.getState();
    const saved = state.volumeSettings;
    if (state.projectGen !== projectGen || state.assetVersion !== assetVersion ||
        state.activeVolumeId !== activeVolumeId || saved?.volume_id !== activeVolumeId) return Promise.resolve(false);
    if (!framingGuard.current || !framingSave.current) {
      framingGuard.current = {
        expectedStateVersion: saved.state_version,
        onApplied(version) { this.expectedStateVersion = version; },
      };
    }
    return state.updateTypography(framingPatchForTarget(saved.layout, target, pending), true, {
      guard: framingGuard.current,
    });
  }, [storeApi, projectGen, activeVolumeId, assetVersion]);

  // A library refresh retires the old draft. Only an ordinary exit may flush it.
  useLayoutEffect(() => {
    return () => {
      if (framingTimerRef.current !== null) {
        window.clearTimeout(framingTimerRef.current);
        framingTimerRef.current = null;
      }
      const pending = pendingFramingRef.current;
      pendingFramingRef.current = {};
      if (Object.keys(pending).length) void writeFraming(activeTargetRef.current, pending);
      framingRevision.current++;
      framingSave.current = null;
      setFramingDraft(null);
      setFrameBoundHit(null);
    };
  }, [writeFraming]);

  const bookPages = useMemo<BookPageEntry[]>(
    () => volumeSettings?.book_pages ?? [],
    [volumeSettings?.book_pages],
  );
  const addedPages = useMemo<AddedPage[]>(
    () => layout?.added_pages ?? [],
    [layout?.added_pages],
  );
  const findEntry = useCallback(
    (settings: StudioState['volumeSettings']) =>
      settings?.book_pages?.find((entry) => keyToRailId(entry.key) === activeRailId) ?? null,
    [activeRailId],
  );
  const activeEntry = useMemo(() => findEntry(volumeSettings), [findEntry, volumeSettings]);
  const activeAddedPage = useMemo(
    () =>
      activeTarget.kind === 'added_page'
        ? addedPages.find((p) => p.id === activeTarget.id) ?? null
        : null,
    [activeTarget, addedPages],
  );

  // A queued edit compares against the latest saved text, including a preceding divider rename.
  const readText = useCallback(({
    volumeSettings: settings, structure: book,
  }: Pick<StudioState, 'volumeSettings' | 'structure'>): BookPagesTextDrafts => {
    const dividerTitle = activeTarget.kind === 'divider_page'
      ? findEntry(settings)?.title ??
        findNodeSummary(book?.tree ?? [], activeTarget.nodeId)?.title ?? activeTarget.title
      : '';
    const added = activeTarget.kind === 'added_page'
      ? settings?.layout.added_pages?.find((p) => p.id === activeTarget.id)
      : null;
    return {
      title: settings?.title ?? '',
      subtitle: settings?.subtitle ?? '',
      author: settings?.author_line ?? '',
      dividerTitle,
      endTitle: settings?.layout.end_page_title ?? '',
      endSubtitle: settings?.layout.end_page_subtitle ?? '',
      addedName: added?.name ?? '',
      addedText: added?.text ?? '',
      addedSource: added?.source ?? '',
    };
  }, [activeTarget, findEntry]);

  const savedText = useMemo(
    () => readText({ volumeSettings, structure }),
    [readText, volumeSettings, structure],
  );
  const textDrafts: BookPagesTextDrafts = useMemo(
    () => ({ ...savedText, ...textDraftOverride }),
    [savedText, textDraftOverride],
  );

  const currentAssetId = layout ? assetForBookPageTarget(layout, activeTarget) : null;
  // Artwork that does not load leaves the page its words, so every control and the preview follow them.
  const printedAssetId = activeEntry?.artwork_fallback ? null : currentAssetId;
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
  const artworkImage = usePageArtworkImage(printedAssetId, currentArtworkDiagnostic, images, volumeSettings);

  // Added-page edits replace the whole list. Read it after any prior text or artwork save.
  const currentLayout = useCallback(() => {
    const state = storeApi.getState();
    if (
      state.openingProject || state.projectGen !== projectGen ||
      state.activeVolumeId !== activeVolumeId || state.volumeSettings?.volume_id !== activeVolumeId
    ) return null;
    const target = selectPageDesignTarget(state);
    if (target !== activeTarget) return null;
    const latest = state.volumeSettings.layout;
    if (target.kind === 'added_page' && !latest.added_pages?.some((p) => p.id === target.id)) return null;
    return latest;
  }, [activeTarget, activeVolumeId, projectGen, storeApi]);

  const patchAddedPage = useCallback((patch: Partial<AddedPage>, onInvalid?: FieldRefusal) => {
    const pages = currentLayout()?.added_pages;
    if (activeTarget.kind !== 'added_page' || !pages) return Promise.resolve(false);
    const next = pages.map((p) => p.id === activeTarget.id ? { ...p, ...patch } : p);
    return updateTypography({ added_pages: next }, true, { onInvalid });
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
    if (!currentLayout()) return Promise.resolve(false);
    pendingFramingRef.current = {};
    const revision = ++framingRevision.current;
    const save = writeFraming(activeTarget, pending).then((ok) => {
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
  }, [activeTarget, currentLayout, writeFraming]);

  const commitText = useCallback(async (): Promise<boolean> => {
    const opening = storeApi.getState().activeModal;
    const isCurrent = () => storeApi.getState().activeModal === opening && !!currentLayout();
    const overrideSnapshot = textDraftOverrideRef.current;
    if (!layout || !overrideSnapshot) return true;
    // Blur, Enter and navigation can request the same save. Only a different
    // submitted draft waits for its predecessor, including a refused write.
    while (textCommitInFlightRef.current) {
      const previous = textCommitInFlightRef.current;
      if (previous.draft === overrideSnapshot) return previous.promise;
      await previous.promise;
      if (!isCurrent()) return false;
      // A sibling request can already have cleared the same no-op correction.
      if (textDraftOverrideRef.current !== overrideSnapshot) return textDraftOverrideRef.current === null;
    }
    const savedText = readText(storeApi.getState());
    const d = { ...savedText, ...overrideSnapshot };

    const clearDraftIfUnchanged = () => {
      if (textDraftOverrideRef.current === overrideSnapshot) {
        textDraftOverrideRef.current = null;
        setTextDraftOverride(null);
        setTextError(null);
      }
    };

    const refuse = (field: BookPagesFocusField, message: string) => {
      editedField.current = field;
      setTextError({ field, message });
      return false;
    };

    const runCommit = async (save: (onInvalid: FieldRefusal) => Promise<boolean>): Promise<boolean> => {
      if (!textChanged(savedText, overrideSnapshot)) {
        clearDraftIfUnchanged();
        return true;
      }
      const promise = (async (): Promise<boolean> => {
        let message: string | undefined;
        let field = editedField.current;
        // A sibling edit cannot accept or clear this draft, but an unchanged
        // field can still show its own reason without taking focus.
        const edits = { ...textEdits.current };
        const sameField = () => overrideSnapshot[field] !== undefined &&
          edits[field] === textEdits.current[field];
        const ok = await save((reason, path) => {
          message = reason;
          if (path) field = pageTextFields[rangeFieldPath(path)] ?? field;
          return isCurrent() && sameField() && canShowFieldError(textInputs.current[field]);
        });
        if (!isCurrent()) return false;
        if (textDraftOverrideRef.current !== overrideSnapshot) {
          if (message && sameField()) setTextError({ field, message });
          return ok;
        }
        if (!ok) return refuse(field, message ?? t('errors.invalidSettings'));
        clearDraftIfUnchanged();
        return true;
      })();
      textCommitInFlightRef.current = { draft: overrideSnapshot, promise };
      try {
        return await promise;
      } finally {
        if (textCommitInFlightRef.current?.promise === promise) {
          textCommitInFlightRef.current = null;
        }
      }
    };

    if (activeTarget.kind === 'title_page') {
      const nextTitle = d.title.trim();
      if (!nextTitle) {
        return refuse('title', t('errors.requiredField', { field: t('pageDesign.bookTitle') }));
      }
      const nextSub = d.subtitle.trim() || null;
      const subtitleChanged = (nextSub ?? '') !== savedText.subtitle.trim();
      const nextAuth = d.author.trim() || null;
      return runCommit((onInvalid) =>
        updateTypography({
          title: nextTitle,
          ...(subtitleChanged && { subtitle: nextSub }),
          author_line: nextAuth,
        }, true, { onInvalid }),
      );
    }

    if (activeTarget.kind === 'divider_page') {
      const next = d.dividerTitle.trim();
      if (!next) {
        return refuse('dividerTitle', t('errors.requiredField', { field: t('structure.nodeTitle') }));
      }
      return runCommit((onInvalid) => updateNode(activeTarget.nodeId, next, undefined, undefined, onInvalid));
    }

    if (activeTarget.kind === 'end_page') {
      const nextTitle = d.endTitle.trim() || null;
      const nextSub = d.endSubtitle.trim() || null;
      return runCommit((onInvalid) =>
        updateTypography({ end_page_title: nextTitle, end_page_subtitle: nextSub }, true, { onInvalid }),
      );
    }

    if (activeAddedPage) {
      const nextName = d.addedName.trim();
      if (!nextName) {
        return refuse('addedName', t('errors.requiredField', { field: t('pageDesign.name') }));
      }
      const nextText = d.addedText.trim() ? d.addedText : null;
      const nextSource = d.addedSource.trim() || null;
      return runCommit((onInvalid) =>
        patchAddedPage({ name: nextName, text: nextText, source: nextSource }, onInvalid),
      );
    }

    return true;
  }, [
    layout,
    readText,
    activeTarget,
    activeAddedPage,
    patchAddedPage,
    updateTypography,
    updateNode,
    currentLayout,
    storeApi,
    t,
  ]);

  const flushEdits = useCallback(async () => {
    const current = begin();
    const focused = document.activeElement;
    if (!(await commitText())) {
      // Blur alone should not take focus back from another field. Only the
      // current departure request can reveal a refusal, even if it joined a blur.
      if (current() && currentLayout() && document.activeElement === focused) {
        pendingTextFocusRef.current = editedField.current;
        setDisplay((current) => ({ ...current, tab: 'text' }));
      }
      return null;
    }
    if (!current() || !(await saveFraming()) || !current()) return null;
    return current;
  }, [begin, commitText, currentLayout, saveFraming]);

  const selectTarget = useCallback(
    async (next: PageDesignTarget) => {
      if (targetToRailId(next) === activeRailId) {
        invalidate();
        return;
      }
      if (await flushEdits()) retargetPageDesign(next);
    },
    [activeRailId, invalidate, flushEdits, retargetPageDesign],
  );

  const flushBeforeClose = useCallback(async (): Promise<boolean> => {
    if (!(await flushEdits())) return false;
    setAddPopoverOpen(false);
    setPendingRemove(null);
    return true;
  }, [flushEdits]);

  const dismiss = useCallback(
    (opts?: { skipReturnToBookOptions?: boolean }) => setPageDesignTarget(null, opts),
    [setPageDesignTarget],
  );

  const draftChangesLayout =
    framingDraft !== null || (textDraftOverride !== null && textChanged(savedText, textDraftOverride));
  const spreadPage = spreadDestination(activeEntry, draftChangesLayout ? 0 : compiledPageCount);

  const manageOrnaments = useCallback(async () => {
    if (await flushBeforeClose()) setAssetsOpen(true, { returnToPageDesign: activeTarget });
  }, [flushBeforeClose, setAssetsOpen, activeTarget]);

  const showInSpread = useCallback(async () => {
    if (typeof spreadPage !== 'number' || !(await flushBeforeClose())) return;
    // A save can retire the compile or move the page. Resolve the same row again before leaving.
    const state = storeApi.getState();
    const page = spreadDestination(findEntry(state.volumeSettings), compiledPages(state));
    if (typeof page !== 'number') return;
    dismiss({ skipReturnToBookOptions: true });
    jumpToSpreadPage(page);
  }, [spreadPage, flushBeforeClose, storeApi, findEntry, dismiss, jumpToSpreadPage]);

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
          ? savedText.dividerTitle
          : activeAddedPage?.name ?? activeEntry?.title ?? '';

  const rail = useBookPagesRail({
    bookPages,
    addedPages,
    artworkDiagnostics: volumeSettings?.artwork_diagnostics ?? [],
    maxAddedPages: bounds?.page_design.max_added_pages ?? 0,
    activeTarget,
    activeTitle: activePageTitle,
    addPopoverOpen,
    onAddPopoverOpenChange: (open) => { invalidate(); setAddPopoverOpen(open); },
    onOpenPicker: invalidate,
    onSelectTarget: (next) => void selectTarget(next),
    onOpenBookOptions: async () => {
      const ok = await flushBeforeClose();
      if (!ok) return;
      dismiss();
      if (!activeTarget.returnToBookOptions) setBookOptionsOpen(true);
    },
    onAddPage: async (page) => {
      const current = await flushEdits();
      if (!current) return false;
      const latest = currentLayout();
      if (!latest) return false;
      const nextAdded = [...(latest.added_pages ?? []), page];
      const saved = await updateTypography({ added_pages: nextAdded });
      if (!current()) return false;
      if (saved) {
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
    invalidate();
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
    invalidate();
    cancelAssignment();
    setFrameBoundHit(null);
    void saveFraming(patch);
  };

  const minZoom = pageArtworkMinZoom(currentFraming.fit, bounds.page_artwork);
  const samplePlacement = artworkImage.refreshing ? null : artworkImage.place(layout, currentFraming, minZoom);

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
    invalidate();
    if (activeTarget.kind === 'title_page') {
      void updateTypography({ include_title_page: enabled });
    } else if (activeTarget.kind === 'end_page') {
      void updateTypography({ include_end_page: enabled });
    } else if (activeAddedPage) {
      void patchAddedPage({ enabled });
    }
  };

  const formValues: BookPagesFormValues = {
    ...layout,
    targetKind: activeTarget.kind,
    hasArtwork: Boolean(currentAssetId),
    artworkPrints: Boolean(printedAssetId),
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
    ornaments: localAssets?.ornaments ?? [],
    bounds,
    textDrafts,
    textError,
    onRegisterInput: (field, el) => { textInputs.current[field] = el; },
    currentAssetId,
    artworkPrints: Boolean(printedAssetId),
    currentFraming,
    artworkDiagnostic: currentArtworkDiagnostic,
    frameBoundHit,
    canPanX: samplePlacement?.canPanX,
    canPanY: samplePlacement?.canPanY,
    uploading,
    t,
    onTextChange: (field, value) => {
      editedField.current = field;
      invalidate();
      cancelAssignment();
      textEdits.current[field] = (textEdits.current[field] ?? 0) + 1;
      const nextOverride = { ...(textDraftOverrideRef.current ?? {}), [field]: value };
      textDraftOverrideRef.current = nextOverride;
      setTextDraftOverride(nextOverride);
      if (textError?.field === field) setTextError(null);
    },
    onCommitText: commitText,
    onAssignArtwork: (id) => { invalidate(); selectArtwork(id); },
    onTriggerUpload: () => { invalidate(); pickArtwork(); },
    onChangeFramingImmediate: commitFramingImmediate,
    onChangeFramingDebounced: scheduleFramingPatch,
    onResetFraming: () => commitFramingImmediate({ ...DEFAULT_PAGE_FRAMING }),
    onUpdateAddedPage: async (patch, bringSpreadForward) => {
      const current = begin();
      if (await patchAddedPage(patch) && bringSpreadForward && current()) {
        setDisplay((current) => current === display ? { ...current, view: 'spread' } : current);
      }
    },
    onMoveAddedPage: (dir) => {
      invalidate();
      const pages = currentLayout()?.added_pages;
      if (!activeAddedPage || !pages) return;
      const next = moveAddedPage(pages, bookPages, activeAddedPage.id, dir);
      if (next) void updateTypography({ added_pages: next });
    },
    onRequestRemoveAddedPage: () => {
      invalidate();
      if (activeAddedPage) {
        setPendingRemove({ id: activeAddedPage.id, name: activeAddedPage.name });
      }
    },
    onManageOrnaments: () => void manageOrnaments(),
    ornamentReset: activeTarget.kind === 'added_page'
      ? undefined
      : sectionReset(BOOK_PAGES_RESET_FIELDS[activeTarget.kind], { onBeforeReset: invalidate }),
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
    spreadPage,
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
        suspended={suspended}
        onOpenChange={(next) => {
          if (!next) void handleClose();
        }}
        title={dialogTitle}
        size="xl"
        testId="page-design-dialog"
        workspaceTestId="book-pages-workspace"
        values={formValues}
        bounds={bookPagesBounds(bounds)}
        onChange={(change) => {
          // Only the Ornament rows report a change; every other row saves through its own callback.
          const patch = ornamentPatch(formValues, change);
          if (!patch) return;
          invalidate();
          void updateTypography(patch);
        }}
        sectionId={activeTab}
        onSectionChange={(id) => {
          invalidate();
          setDisplay((current) => ({ ...current, tab: id as BookPagesTab }));
        }}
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
          onViewChange: (next, reason) => {
            if (reason === 'manual') invalidate();
            setDisplay((current) => ({ ...current, view: next }));
          },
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
                assetId={printedAssetId}
                artworkImage={artworkImage}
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
          reset: {
            label: (section) => t('common.resetSection', { section }),
            compactLabel: t('common.reset'),
            icon: <RotateCcw size={13} />,
            testId: 'book-pages-reset',
          },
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
          <div className={styles.overwriteText}>
            <p>
              {t(pendingOverwrite.inBook ? 'assets.overwriteInBook' : 'assets.overwriteSingle', {
                id: pendingOverwrite.assetId,
                file: pendingOverwrite.file.name,
              })}
            </p>
            {!isDefaultPageFraming(currentFraming) && <p>{t('pageDesign.overwriteReset')}</p>}
            {/* Another book's pages are not loaded here, so with several books the line always shows. */}
            {(multiBook || (layout && isArtworkOnAnotherPage(layout, activeTarget, pendingOverwrite.assetId))) && (
              <p>{t('pageDesign.overwriteOthers')}</p>
            )}
          </div>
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
