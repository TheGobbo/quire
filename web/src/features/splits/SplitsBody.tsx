import {
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from 'react';
import type {
  SplitPreviewReport,
  StructureReport,
  StructuredWarning,
  VolumeEstimate,
} from '@/client/types';
import { formatStructuredWarning, humanizeError } from '@/client/humanizeError';
import { useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { collectLeafNodes, nodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QInput,
  QNumberInput,
  QScrollCue,
  QSwitch,
  QWindowedList,
  type QWindowedListHandle,
  useMediaQuery,
  useSingleFlightDryRun,
  useVerticalScrollEdges,
} from '@/ui';
import {
  BookMarked,
  Check,
  ChevronDown,
  ChevronRight,
  Eye,
  EyeOff,
  Merge,
  Pencil,
  Split,
  TriangleAlert,
} from '@/ui/icons';
import {
  applySuggestedSplits,
  bookRange,
  buildInitialSplitDraft,
  buildLeafGroupMap,
  canSplitHereAtLeaf,
  draftToSpecs,
  excludeBookFromDraft,
  mergeBookIntoPrev,
  splitAtLeaf,
  type SplitDraft,
  splitDraftsEqual,
  splitInsideGroup,
  toggleLeafPrint,
} from './splitsModel';
import { VolumeBar } from './VolumeBar';
import styles from './Splits.module.css';

const BOOK_FOLDERS_OPEN_LIMIT = 6;
const FINE_ROW_HEIGHT = 32;
const COARSE_ROW_HEIGHT = 42;

type FlatRow =
  | { kind: 'book'; bookIdx: number; firstLeafIdx: number }
  | { kind: 'chapter'; bookIdx: number; leafIdx: number };

interface EditingBookState {
  bookIdx: number;
  title: string;
  subtitle: string;
  authorLine: string;
}

export interface SplitsBodyHandle {
  apply: () => Promise<boolean>;
  cancelInnerEdit: () => void;
}

export interface SplitsBodyProps {
  structure: StructureReport;
  initialTargetPages?: number;
  bodyRef?: React.Ref<SplitsBodyHandle>;
  onDirtyChange: (dirty: boolean) => void;
  onApplyingChange: (applying: boolean) => void;
  onApplied: () => void;
}

/**
 * Pure reusable Split into Books editor body (`DA-10`):
 * Mounts inside desktop `SplitBooksDialog` and is decoupled from desktop dialog chrome for future
 * phone sheet reuse.
 */
export function SplitsBody({
  structure,
  initialTargetPages,
  bodyRef,
  onDirtyChange,
  onApplyingChange,
  onApplied,
}: SplitsBodyProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const { client, projectGen, setPhysicalSplits } = useStudioShallow((s) => ({
    client: s.client,
    projectGen: s.projectGen,
    setPhysicalSplits: s.setPhysicalSplits,
  }));

  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const rowHeight = coarsePointer ? COARSE_ROW_HEIGHT : FINE_ROW_HEIGHT;
  const leaves = useMemo(() => collectLeafNodes(structure.tree), [structure.tree]);
  const boilerplateIds = useMemo(
    () => new Set(structure.boilerplate_candidates.map((b) => b.node_id)),
    [structure.boilerplate_candidates],
  );
  const targetBounds = structure.bounds.split_target_pages;
  const defaultPattern = t('structure.subtitlePatternDefault');

  const { draft: initialDraft, normalizedInterleaved } = useMemo(
    () => buildInitialSplitDraft(structure, leaves, defaultPattern),
    [structure, leaves, defaultPattern],
  );

  const [draft, setDraft] = useState<SplitDraft>(initialDraft);
  const [targetPages, setTargetPages] = useState<number>(() => {
    const raw = initialTargetPages ?? targetBounds.default;
    return Math.max(targetBounds.min, Math.min(targetBounds.max, raw));
  });
  const [keepGroups, setKeepGroups] = useState(false);
  const [collapsedBooks, setCollapsedBooks] = useState<ReadonlySet<number>>(() => {
    if (initialDraft.books.length <= BOOK_FOLDERS_OPEN_LIMIT) return new Set();
    return new Set(initialDraft.books.map((_, i) => i).filter((i) => i > 0));
  });

  const [editing, setEditing] = useState<EditingBookState | null>(null);
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const pendingLeafScrollRef = useRef<number | null>(null);
  const [linkedControl, setLinkedControl] = useState<'suggest' | 'groups' | null>(null);
  const [linkedBookIdx, setLinkedBookIdx] = useState<number | null>(null);
  const [linkedLeafIdx, setLinkedLeafIdx] = useState<number | null>(null);
  const [focusedRowIdx, setFocusedRowIdx] = useState(0);
  const [activeOverviewBookIdx, setActiveOverviewBookIdx] = useState(1);
  const [flashRowKey, setFlashRowKey] = useState<string | null>(null);
  const [overview, setOverview] = useState(false);
  const [notToScale, setNotToScale] = useState(false);
  const [liveAnnouncement, setLiveAnnouncement] = useState('');
  const [visibleRowRange, setVisibleRowRange] = useState<{ first: number; last: number }>({
    first: 0,
    last: 12,
  });

  const listRef = useRef<QWindowedListHandle | null>(null);
  const [listScrollerEl, setListScrollerEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom } = useVerticalScrollEdges(listScrollerEl);
  const firstHandleRef = useRef<HTMLButtonElement | null>(null);
  const targetInputWrapRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    setListScrollerEl(listRef.current?.element ?? null);
  }, []);

  // Single-flight stale-safe dry run for the current draft partition (SP-1 / SP-2 / SP-4 / SP-8 / SP-10).
  const draftDryRun = useSingleFlightDryRun<
    { specs: ReturnType<typeof draftToSpecs>; subtitlePattern: string },
    SplitPreviewReport
  >({
    generation: projectGen,
    execute: async ({ specs, subtitlePattern }) => {
      if (!client) throw new Error('Engine not ready');
      return client.previewPhysicalSplits(specs, {
        subtitlePattern: subtitlePattern.trim() || undefined,
      });
    },
  });

  // Single-flight stale-safe dry run for Suggest marks & summary (SP-3 / SP-7).
  const suggestDryRun = useSingleFlightDryRun<
    {
      nodeIds: number[];
      targetPages: number;
      subtitlePattern: string;
      respectContainers: boolean;
    },
    SplitPreviewReport
  >({
    generation: projectGen,
    execute: async (opts) => {
      if (!client) throw new Error('Engine not ready');
      return client.previewAutoSplits(opts);
    },
  });

  const printedNodeIds = useMemo(
    () => leaves.map((l) => l.node.id).filter((id) => !draft.excludedIds.has(id)),
    [leaves, draft.excludedIds],
  );

  // Trigger draft preview whenever partition, exclusions, names, or subtitle pattern change.
  const draftSpecs = useMemo(
    () => draftToSpecs(draft, leaves, structure.title),
    [draft, leaves, structure.title],
  );
  useEffect(() => {
    if (!client || draftSpecs.length === 0) return;
    draftDryRun.run({ specs: draftSpecs, subtitlePattern: draft.subtitlePattern });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, draftSpecs, draft.subtitlePattern]);

  // Trigger suggestion preview whenever target, keepGroups, or printed leaves change.
  useEffect(() => {
    if (!client || printedNodeIds.length === 0) return;
    suggestDryRun.run({
      nodeIds: printedNodeIds,
      targetPages,
      subtitlePattern: draft.subtitlePattern.trim(),
      respectContainers: keepGroups,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, printedNodeIds, targetPages, keepGroups, draft.subtitlePattern]);

  const previewReport = draftDryRun.data;
  const suggestion = suggestDryRun.data?.suggestion ?? null;
  const anyPending = draftDryRun.pending || suggestDryRun.pending;
  const hasDraftError = draftDryRun.error !== null;
  const previewError = draftDryRun.error ?? suggestDryRun.error;

  const volumes = useMemo<readonly VolumeEstimate[]>(
    () => (hasDraftError ? [] : (previewReport?.volumes ?? structure.volumes)),
    [hasDraftError, previewReport?.volumes, structure.volumes],
  );
  const groupMap = useMemo(() => buildLeafGroupMap(previewReport?.leaves), [previewReport?.leaves]);
  const leafWeights = useMemo(() => {
    const map = new Map<number, number>();
    for (const l of previewReport?.leaves ?? []) {
      map.set(l.node_id, l.weight_pages);
    }
    return map;
  }, [previewReport?.leaves]);
  const leafPages = useMemo(() => {
    const map = new Map<number, number>();
    for (const l of previewReport?.leaves ?? []) {
      map.set(l.node_id, l.pages);
    }
    return map;
  }, [previewReport?.leaves]);

  // Commit any open inline book rename into `draft` and return the updated draft synchronously.
  const commitInlineEdit = useCallback(
    (baseDraft: SplitDraft): SplitDraft => {
      if (!editing) return baseDraft;
      const idx = editing.bookIdx;
      const cur = baseDraft.books[idx];
      if (!cur) return baseDraft;
      const nextSub = editing.subtitle.trim();
      const nextBooks = baseDraft.books.map((b, i) =>
        i === idx
          ? {
              title: editing.title.trim() || structure.title,
              subtitle: nextSub,
              customSubtitle: nextSub.length > 0,
              authorLine: editing.authorLine.trim(),
            }
          : b,
      );
      setEditing(null);
      return { ...baseDraft, books: nextBooks };
    },
    [editing, structure.title],
  );

  // Dirty includes uncommitted text changes in an open inline book rename!
  const editingDirty = useMemo(() => {
    if (!editing) return false;
    const book = draft.books[editing.bookIdx];
    if (!book) return false;
    return (
      editing.title.trim() !== book.title.trim() ||
      editing.subtitle.trim() !== book.subtitle.trim() ||
      editing.authorLine.trim() !== book.authorLine.trim()
    );
  }, [editing, draft.books]);

  const isDirty = normalizedInterleaved || editingDirty || !splitDraftsEqual(draft, initialDraft);

  useReportDirty(isDirty, onDirtyChange);

  useEffect(() => {
    onApplyingChange(applying);
  }, [applying, onApplyingChange]);

  const handleApply = useCallback(async (): Promise<boolean> => {
    if (applyingRef.current) return false;
    const finalized = commitInlineEdit(draft);
    if (finalized !== draft) setDraft(finalized);
    const specs = draftToSpecs(finalized, leaves, structure.title);
    if (specs.length === 0) return false;
    applyingRef.current = true;
    setApplying(true);
    try {
      const ok = await setPhysicalSplits(specs, {
        subtitlePattern: finalized.subtitlePattern.trim() || undefined,
        expectedStateVersion: draftDryRun.stateVersion ?? structure.state_version,
      });
      if (ok) {
        onApplied();
      } else {
        // Refresh dry-run preview so a retry carries the latest state_version.
        draftDryRun.run({ specs, subtitlePattern: finalized.subtitlePattern });
      }
      return ok;
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  }, [
    commitInlineEdit,
    draft,
    leaves,
    structure.title,
    structure.state_version,
    setPhysicalSplits,
    draftDryRun,
    onApplied,
  ]);

  useImperativeHandle(
    bodyRef,
    () => ({
      apply: handleApply,
      cancelInnerEdit: () => setEditing(null),
    }),
    [handleApply],
  );

  // Focus on open: first handle if split and not overview, else Target pages input.
  useEffect(() => {
    window.requestAnimationFrame(() => {
      if (draft.splitIndices.length > 0 && !overview && firstHandleRef.current) {
        firstHandleRef.current.focus();
      } else {
        targetInputWrapRef.current?.querySelector<HTMLInputElement>('input')?.focus();
      }
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Flat rows for QWindowedList (book headers + expanded chapters).
  const flatRows = useMemo<FlatRow[]>(() => {
    const out: FlatRow[] = [];
    for (let b = 0; b < draft.books.length; b += 1) {
      const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
      out.push({ kind: 'book', bookIdx: b, firstLeafIdx: start });
      if (!collapsedBooks.has(b)) {
        for (let i = start; i < end; i += 1) {
          out.push({ kind: 'chapter', bookIdx: b, leafIdx: i });
        }
      }
    }
    return out;
  }, [draft.books.length, draft.splitIndices, leaves.length, collapsedBooks]);

  const visibleLeafRange = useMemo(() => {
    if (flatRows.length === 0) return null;
    const firstRow = flatRows[Math.max(0, Math.min(flatRows.length - 1, visibleRowRange.first))];
    const lastRow = flatRows[Math.max(0, Math.min(flatRows.length - 1, visibleRowRange.last - 1))];
    const start = firstRow.kind === 'chapter' ? firstRow.leafIdx : firstRow.firstLeafIdx;
    const end = lastRow.kind === 'chapter' ? lastRow.leafIdx : lastRow.firstLeafIdx;
    return { start, end: Math.max(start, end) };
  }, [flatRows, visibleRowRange]);

  const flashRow = (key: string) => {
    setFlashRowKey(key);
    window.setTimeout(() => setFlashRowKey((cur) => (cur === key ? null : cur)), 260);
  };

  const scrollToBook = useCallback(
    (bookIdx: number) => {
      const idx = flatRows.findIndex((r) => r.kind === 'book' && r.bookIdx === bookIdx);
      if (idx >= 0) {
        listRef.current?.scrollToIndex(idx, 'nearest');
        flashRow(`book-${bookIdx}`);
      }
    },
    [flatRows],
  );

  // Complete deferred scroll/flash after expanding a collapsed book renders its chapter rows.
  useEffect(() => {
    const leafIdx = pendingLeafScrollRef.current;
    if (leafIdx === null) return;
    const idx = flatRows.findIndex((r) => r.kind === 'chapter' && r.leafIdx === leafIdx);
    if (idx < 0) return;
    pendingLeafScrollRef.current = null;
    listRef.current?.scrollToIndex(idx, 'center');
    const key = `leaf-${leaves[leafIdx]?.node.id}`;
    window.requestAnimationFrame(() => flashRow(key));
  }, [flatRows, leaves]);

  const scrollToLeaf = useCallback(
    (leafIdx: number) => {
      // Expand owning book if collapsed so the row is reachable after re-render.
      let ownerBook = 0;
      while (ownerBook < draft.splitIndices.length && draft.splitIndices[ownerBook] <= leafIdx) {
        ownerBook += 1;
      }
      if (collapsedBooks.has(ownerBook)) {
        pendingLeafScrollRef.current = leafIdx;
        setCollapsedBooks((prev) => {
          const next = new Set(prev);
          next.delete(ownerBook);
          return next;
        });
        return;
      }
      const idx = flatRows.findIndex((r) => r.kind === 'chapter' && r.leafIdx === leafIdx);
      if (idx >= 0) {
        listRef.current?.scrollToIndex(idx, 'center');
        flashRow(`leaf-${leaves[leafIdx]?.node.id}`);
      }
    },
    [draft.splitIndices, collapsedBooks, flatRows, leaves],
  );

  // Check if current bar already matches the suggested split boundaries.
  const leafIndexById = useMemo(() => {
    const m = new Map<number, number>();
    leaves.forEach((l, i) => m.set(l.node.id, i));
    return m;
  }, [leaves]);

  const suggestedSplitIndices = useMemo(() => {
    if (!suggestion) return [];
    const out: number[] = [];
    for (let i = 1; i < suggestion.volumes.length; i += 1) {
      const idx = leafIndexById.get(suggestion.volumes[i].first_node);
      if (idx !== undefined) out.push(idx);
    }
    return out;
  }, [suggestion, leafIndexById]);

  const barMatchesSuggestion =
    suggestion !== null &&
    suggestedSplitIndices.length === draft.splitIndices.length &&
    suggestedSplitIndices.every((v, i) => v === draft.splitIndices[i]);

  const anySplitInsideGroup =
    keepGroups &&
    draft.splitIndices.some((b) => splitInsideGroup(b, leaves, groupMap) !== null);

  // Suggestion summary numbers + overshoot warning.
  const sugLargestPages = useMemo(() => {
    if (!suggestion || suggestion.volumes.length === 0) return 0;
    return Math.max(...suggestion.volumes.map((v) => v.estimated_pages));
  }, [suggestion]);
  const sugHasOvershoot = Boolean(
    suggestion?.structured_warnings?.some((w) => w.detail?.kind === 'split_volume_overshoot'),
  );

  // Unassigned non-boilerplate leaves (R3 warning priority 1).
  const unassignedNonBoilerplate = useMemo(() => {
    const unassigned = previewReport?.unassigned_node_ids ?? [...draft.excludedIds];
    return unassigned.filter((id) => !boilerplateIds.has(id));
  }, [previewReport?.unassigned_node_ids, draft.excludedIds, boilerplateIds]);

  const totalChapters = useMemo(
    () => volumes.reduce((acc, v) => acc + v.chapter_count, 0),
    [volumes],
  );
  const totalPages = useMemo(
    () => volumes.reduce((acc, v) => acc + v.estimated_pages, 0),
    [volumes],
  );
  const summaryLine = useMemo(() => {
    const base = [
      tp('structure.booksCount', draft.books.length),
      tp('pane.chaptersCount', totalChapters),
      t('pane.estPages', { pages: formatNumber(totalPages, 0) }),
    ].join(' · ');
    return overview ? `${base} · ${t('structure.splitOverview')}` : base;
  }, [draft.books.length, totalChapters, totalPages, overview, t, tp, formatNumber]);

  const handleSuggestClick = () => {
    if (!suggestion || barMatchesSuggestion) return;
    const base = commitInlineEdit(draft);
    const next = applySuggestedSplits(
      base,
      suggestion.volumes.map((v) => v.first_node),
      leaves,
      structure.title,
      structure.authors[0] ?? '',
    );
    setDraft(next);
    setLiveAnnouncement(summaryLine);
  };

  const handleMoveHandle = useCallback(
    (handleIdx: number, nextBoundary: number) => {
      setDraft((prev) => {
        if (prev.splitIndices[handleIdx] === nextBoundary) return prev;
        const nextSplits = [...prev.splitIndices];
        nextSplits[handleIdx] = nextBoundary;
        return { ...prev, splitIndices: nextSplits };
      });
      scrollToBook(handleIdx + 1);
    },
    [scrollToBook],
  );

  const handleRemoveHandle = useCallback((handleIdx: number) => {
    setDraft((prev) => mergeBookIntoPrev(prev, handleIdx + 1));
  }, []);

  const formatBookWarningsTip = (warnings: readonly StructuredWarning[]) => {
    const ordered = [...warnings].sort((a, b) => {
      const aLim = a.detail?.kind === 'split_compile_limit_exceeded' ? 0 : 1;
      const bLim = b.detail?.kind === 'split_compile_limit_exceeded' ? 0 : 1;
      return aLim - bLim;
    });
    return ordered
      .map((w) => {
        if (w.detail?.kind === 'split_compile_limit_exceeded') {
          return t('warn.bookOverLimit', { max: formatNumber(w.detail.max_pages, 0) });
        }
        return formatStructuredWarning(w, i18n);
      })
      .join(' ');
  };

  // Roving tabindex keyboard handler for the chapter grid.
  const handleGridKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (editing !== null) return;
    if (flatRows.length === 0) return;

    const moveFocusToRow = (nextIdx: number) => {
      const clamped = Math.max(0, Math.min(flatRows.length - 1, nextIdx));
      setFocusedRowIdx(clamped);
      listRef.current?.scrollToIndex(clamped, 'nearest');
      window.requestAnimationFrame(() => {
        const el = listRef.current?.element?.querySelector<HTMLElement>(
          `[data-row-index="${clamped}"]`,
        );
        el?.focus();
      });
    };

    if (e.key === 'ArrowDown') {
      e.preventDefault();
      moveFocusToRow(focusedRowIdx + 1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      moveFocusToRow(focusedRowIdx - 1);
    } else if (e.key === 'Home') {
      e.preventDefault();
      moveFocusToRow(0);
    } else if (e.key === 'End') {
      e.preventDefault();
      moveFocusToRow(flatRows.length - 1);
    } else if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') {
      const rowEl = (e.target as HTMLElement)?.closest<HTMLElement>('[role="row"]');
      if (!rowEl) return;
      const controls = [...rowEl.querySelectorAll<HTMLElement>('button, [role="note"][tabindex]')];
      if (controls.length === 0) return;
      const curIdx = controls.indexOf(document.activeElement as HTMLElement);
      if (e.key === 'ArrowRight') {
        e.preventDefault();
        controls[Math.min(controls.length - 1, curIdx + 1)]?.focus();
      } else {
        e.preventDefault();
        if (curIdx <= 0) rowEl.focus();
        else controls[curIdx - 1]?.focus();
      }
    }
  };

  return (
    <div className={styles.root}>
      {/* R1 Controls row */}
      <div className={styles.controlsRow}>
        <div
          ref={targetInputWrapRef}
          className={styles.targetWrap}
          onPointerEnter={() => setLinkedControl('suggest')}
          onPointerLeave={() => setLinkedControl(null)}
          onFocus={() => setLinkedControl('suggest')}
          onBlur={() => setLinkedControl(null)}
        >
          <QNumberInput
            label={t('structure.targetPages')}
            value={targetPages}
            min={targetBounds.min}
            max={targetBounds.max}
            step={16}
            integer
            disabled={applying}
            unit={t('unit.pages')}
            testId="split-target-pages"
            onChange={setTargetPages}
          />
        </div>

        <div
          className={styles.sugSummary}
          data-testid="split-suggestion-summary"
          onPointerEnter={() => setLinkedControl('suggest')}
          onPointerLeave={() => setLinkedControl(null)}
        >
          {suggestion && (
            <>
              <span>{tp('structure.booksCount', suggestion.volumes.length)}</span>
              <span
                className={`${sugHasOvershoot ? styles.sugSummaryWarn : ''} ${styles.pendingText}`}
                data-pending={suggestDryRun.pending ? '' : undefined}
              >
                {sugHasOvershoot && <TriangleAlert size={11} aria-hidden="true" />}
                {t('structure.splitLargest', {
                  pages: t('pane.estPages', { pages: formatNumber(sugLargestPages, 0) }),
                })}
              </span>
            </>
          )}
        </div>

        <div
          onPointerEnter={() => setLinkedControl('suggest')}
          onPointerLeave={() => setLinkedControl(null)}
          onFocus={() => setLinkedControl('suggest')}
          onBlur={() => setLinkedControl(null)}
        >
          <QButton
            variant="secondary"
            size="sm"
            icon={<Split size={15} />}
            disabled={!suggestion || barMatchesSuggestion}
            held={applying}
            title={
              barMatchesSuggestion ? t('structure.splitSameAsSuggestion') : t('tip.autoSplit')
            }
            testId="split-suggest"
            onClick={handleSuggestClick}
          >
            {t('structure.autoSplit')}
          </QButton>
        </div>

        <div
          onPointerEnter={() => setLinkedControl('groups')}
          onPointerLeave={() => setLinkedControl(null)}
          onFocus={() => setLinkedControl('groups')}
          onBlur={() => setLinkedControl(null)}
        >
          <QSwitch
            label={t('structure.respectContainers')}
            title={t('structure.respectContainersHint')}
            checked={keepGroups}
            disabled={applying}
            warn={anySplitInsideGroup}
            testId="split-keep-groups"
            onChange={setKeepGroups}
          />
        </div>

        <div className={styles.patternWrap}>
          <QInput
            label={t('structure.subtitlePattern')}
            title={t('structure.subtitlePatternTip')}
            value={draft.subtitlePattern}
            disabled={applying}
            testId="split-subtitle-pattern"
            onChange={(val) => setDraft((prev) => ({ ...prev, subtitlePattern: val }))}
          />
        </div>
      </div>

      {/* R2 Interactive to-scale volume bar */}
      <VolumeBar
        draft={draft}
        leaves={leaves}
        leafWeights={leafWeights}
        groupMap={groupMap}
        volumes={volumes}
        suggestion={suggestion}
        keepGroups={keepGroups}
        pending={anyPending}
        disabled={applying}
        linkedControl={linkedControl}
        linkedBookIdx={linkedBookIdx}
        linkedLeafIdx={linkedLeafIdx}
        activeOverviewBookIdx={activeOverviewBookIdx}
        visibleLeafRange={visibleLeafRange}
        onMoveHandle={handleMoveHandle}
        onRemoveHandle={handleRemoveHandle}
        onClickBook={scrollToBook}
        onClickLeaf={scrollToLeaf}
        onOverviewChange={setOverview}
        onNotToScaleChange={setNotToScale}
        onAnnounce={setLiveAnnouncement}
        firstHandleRef={firstHandleRef}
      />

      {/* R3 Reserved status line */}
      <div className={styles.statusRow}>
        <div className={styles.statusLeft}>
          {previewError ? (
            <span className={styles.statusError} role="alert" data-testid="splits-preview-error">
              <TriangleAlert size={13} aria-hidden="true" />
              <span>{humanizeError(previewError, t).message}</span>
            </span>
          ) : unassignedNonBoilerplate.length > 0 ? (
            <span className={styles.statusWarn} data-testid="splits-unassigned-note">
              <TriangleAlert size={13} aria-hidden="true" />
              <span>{t('pane.excludedSection', { count: unassignedNonBoilerplate.length })}</span>
              <QButton
                variant="ghost"
                size="xs"
                held={applying}
                testId="split-include-all"
                onClick={() => {
                  const base = commitInlineEdit(draft);
                  const nextExcluded = new Set(base.excludedIds);
                  for (const id of unassignedNonBoilerplate) nextExcluded.delete(id);
                  setDraft({ ...base, excludedIds: nextExcluded });
                }}
              >
                {t('structure.splitTakeUnassigned')}
              </QButton>
            </span>
          ) : (
            <span data-testid="splits-summary">{summaryLine}</span>
          )}
        </div>

        <div className={styles.statusRight}>
          <span className={styles.legend} aria-hidden="true">
            <span className={styles.legendItem}>
              <span className={styles.legendDiamond} />
              {t('structure.splitSuggested')}
            </span>
            <span className={styles.legendItem}>
              <span className={styles.legendHatch} />
              {t('pane.excludedTag')}
            </span>
          </span>
          <span className={styles.notToScaleSlot}>
            {notToScale && !overview && (
              <span className={styles.notToScaleChip} data-testid="splits-not-to-scale">
                {t('impose.preview.notToScale')}
              </span>
            )}
          </span>
        </div>
      </div>

      {/* R4 Grouped windowed chapter list */}
      <div className={styles.listWrap}>
        <QWindowedList
          items={flatRows}
          rowHeight={rowHeight}
          initialHeight={316}
          listRef={listRef}
          role="grid"
          ariaLabel={t('pane.literary')}
          className={styles.listScroller}
          testId="split-chapters-list"
          onVisibleRangeChange={setVisibleRowRange}
          onKeyDown={handleGridKeyDown}
          onPointerLeave={() => {
            setLinkedBookIdx(null);
            setLinkedLeafIdx(null);
          }}
          itemKey={(row) =>
            row.kind === 'book'
              ? `book-${row.bookIdx}`
              : `leaf-${leaves[row.leafIdx].node.id}`
          }
          renderItem={(row, rowIndex) => {
            const isTabStop = rowIndex === Math.min(focusedRowIdx, flatRows.length - 1);

            if (row.kind === 'book') {
              const b = row.bookIdx;
              const book = draft.books[b];
              const vol = volumes[b];
              const bookNum = b + 1;
              const collapsed = collapsedBooks.has(b);
              const badgeText = t('pane.volBadge', { id: bookNum });
              const shownTitle = vol?.title || book.title || t('structure.untitledVolume');
              const shownSub = vol?.subtitle ?? (book.customSubtitle ? book.subtitle : '');
              const showSub = Boolean(shownSub && shownSub !== badgeText);
              const isEditingThis = editing?.bookIdx === b;
              const bookWarns = vol?.structured_warnings ?? [];

              return (
                <div
                  role="row"
                  tabIndex={isEditingThis ? -1 : isTabStop ? 0 : -1}
                  data-row-index={rowIndex}
                  data-testid={`split-book-${bookNum}`}
                  className={`${styles.bookRow} ${
                    flashRowKey === `book-${b}` ? styles.rowFlash : ''
                  }`}
                  onPointerEnter={() => {
                    setLinkedBookIdx(b);
                    setLinkedLeafIdx(null);
                  }}
                  onFocus={() => {
                    setFocusedRowIdx(rowIndex);
                    setLinkedBookIdx(b);
                    setLinkedLeafIdx(null);
                    if (b > 0) setActiveOverviewBookIdx(b);
                  }}
                  onKeyDown={(e) => {
                    if (!isEditingThis && (e.key === 'Enter' || e.key === 'F2')) {
                      e.preventDefault();
                      setEditing({
                        bookIdx: b,
                        title: shownTitle,
                        subtitle: book.customSubtitle ? book.subtitle : '',
                        authorLine: book.authorLine,
                      });
                    }
                  }}
                >
                  <button
                    type="button"
                    tabIndex={-1}
                    className={styles.bookChevron}
                    aria-expanded={!collapsed}
                    aria-label={badgeText}
                    onClick={() =>
                      setCollapsedBooks((prev) => {
                        const next = new Set(prev);
                        if (next.has(b)) next.delete(b);
                        else next.add(b);
                        return next;
                      })
                    }
                  >
                    {collapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
                  </button>

                  <QBadge tone="accent">{badgeText}</QBadge>

                  {isEditingThis ? (
                    <div
                      className={styles.editInlineRow}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') {
                          e.preventDefault();
                          e.stopPropagation();
                          const next = commitInlineEdit(draft);
                          if (next !== draft) setDraft(next);
                        } else if (e.key === 'Escape') {
                          e.preventDefault();
                          e.stopPropagation();
                          setEditing(null);
                        }
                      }}
                    >
                      <input
                        type="text"
                        className={styles.editInlineInput}
                        aria-label={t('structure.volumeTitle')}
                        placeholder={t('structure.volumeTitle')}
                        value={editing.title}
                        autoFocus
                        onChange={(e) => setEditing({ ...editing, title: e.target.value })}
                      />
                      <input
                        type="text"
                        className={styles.editInlineInput}
                        aria-label={t('structure.volumeSubtitle')}
                        placeholder={t('structure.volumeSubtitle')}
                        value={editing.subtitle}
                        onChange={(e) => setEditing({ ...editing, subtitle: e.target.value })}
                      />
                      <input
                        type="text"
                        className={styles.editInlineInput}
                        aria-label={t('structure.volumeAuthor')}
                        placeholder={t('structure.volumeAuthor')}
                        value={editing.authorLine}
                        onChange={(e) => setEditing({ ...editing, authorLine: e.target.value })}
                      />
                      <QButton
                        variant="primary"
                        size="xs"
                        icon={<Check size={12} />}
                        ariaLabel={t('common.apply')}
                        title={t('common.apply')}
                        onClick={() => {
                          const next = commitInlineEdit(draft);
                          if (next !== draft) setDraft(next);
                        }}
                      />
                    </div>
                  ) : (
                    <>
                      <span
                        className={styles.bookName}
                        onDoubleClick={() =>
                          setEditing({
                            bookIdx: b,
                            title: shownTitle,
                            subtitle: book.customSubtitle ? book.subtitle : '',
                            authorLine: book.authorLine,
                          })
                        }
                      >
                        <span className={styles.bookTitleText}>{shownTitle}</span>
                        {showSub && (
                          <span className={styles.bookSubtitleText}>{` · ${shownSub}`}</span>
                        )}
                      </span>

                      {bookWarns.length > 0 && (
                        <QBadge
                          tone="warn"
                          focusable
                          ariaLabel={tp('status.warnings', bookWarns.length)}
                          title={formatBookWarningsTip(bookWarns)}
                          testId={`split-book-warn-${bookNum}`}
                        >
                          <TriangleAlert size={12} aria-hidden="true" />
                        </QBadge>
                      )}

                      {vol && (
                        <span className={styles.bookStats}>
                          <span>{tp('pane.chaptersCount', vol.chapter_count)}</span>
                          <span aria-hidden="true">·</span>
                          <button
                            type="button"
                            tabIndex={-1}
                            className={`${styles.estPagesBtn} ${styles.pendingText}`}
                            data-pending={draftDryRun.pending ? '' : undefined}
                            data-q-tip={t('status.estimatedTip')}
                          >
                            {t('pane.estPages', { pages: formatNumber(vol.estimated_pages, 0) })}
                          </button>
                          <span aria-hidden="true">·</span>
                          <span>
                            {tp('status.sigs', vol.estimated_signature_plan.sheets_per_sig.length)}
                          </span>
                          <span aria-hidden="true">·</span>
                          <span>
                            {tp('status.blanksEst', vol.estimated_signature_plan.blank_pages)}
                          </span>
                          <span aria-hidden="true">·</span>
                          <span>
                            {t('status.spine', {
                              mm: formatNumber(vol.estimated_spine_mm, 1),
                            })}
                          </span>
                        </span>
                      )}

                      <span className={styles.rowBtns}>
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={<Pencil size={12} />}
                          ariaLabel={t('structure.renameNode')}
                          title={t('structure.renameNode')}
                          held={applying}
                          testId={`split-rename-${bookNum}`}
                          onClick={() => {
                            const base = commitInlineEdit(draft);
                            if (base !== draft) setDraft(base);
                            setEditing({
                              bookIdx: b,
                              title: shownTitle,
                              subtitle: book.customSubtitle ? book.subtitle : '',
                              authorLine: book.authorLine,
                            });
                          }}
                        />
                        {draft.books.length > 1 && (
                          <QButton
                            variant="ghost"
                            size="xs"
                            icon={<EyeOff size={12} />}
                            ariaLabel={t('pane.excludeChapterAria', { title: badgeText })}
                            title={t('pane.excludeChapterTip')}
                            held={applying}
                            testId={`split-exclude-book-${bookNum}`}
                            onClick={() => {
                              const base = commitInlineEdit(draft);
                              setDraft(excludeBookFromDraft(base, b, leaves));
                            }}
                          />
                        )}
                        {b > 0 && (
                          <QButton
                            variant="ghost"
                            size="xs"
                            icon={<Merge size={12} />}
                            ariaLabel={t('structure.splitMerge', { prev: b })}
                            title={t('structure.splitMerge', { prev: b })}
                            held={applying}
                            testId={`split-merge-${bookNum}`}
                            onClick={() => {
                              const base = commitInlineEdit(draft);
                              setDraft(mergeBookIntoPrev(base, b));
                            }}
                          />
                        )}
                      </span>
                    </>
                  )}
                </div>
              );
            }

            // Chapter row
            const leaf = leaves[row.leafIdx];
            const leafId = leaf.node.id;
            const excluded = draft.excludedIds.has(leafId);
            const isBp = boilerplateIds.has(leafId);
            const groupTitle = groupMap.get(leafId)?.groupTitle ?? null;
            const estPages = leafPages.get(leafId) ?? 0;
            const canSplitHere = canSplitHereAtLeaf(row.leafIdx, draft, leaves, keepGroups, groupMap);
            const isSolePrinted = !excluded && leaves.length - draft.excludedIds.size <= 1;

            return (
              <div
                role="row"
                tabIndex={isTabStop ? 0 : -1}
                data-row-index={rowIndex}
                data-testid={`split-node-${leafId}`}
                className={`${styles.chapterRow} ${
                  excluded ? styles.chapterRowExcluded : ''
                } ${flashRowKey === `leaf-${leafId}` ? styles.rowFlash : ''}`}
                onPointerEnter={() => {
                  setLinkedBookIdx(row.bookIdx);
                  setLinkedLeafIdx(row.leafIdx);
                }}
                onFocus={() => {
                  setFocusedRowIdx(rowIndex);
                  setLinkedBookIdx(row.bookIdx);
                  setLinkedLeafIdx(row.leafIdx);
                }}
              >
                <span className={styles.chapterTitle}>{nodeDisplayTitle(leaf.node)}</span>
                {groupTitle && <span className={styles.chapterGroup}>{groupTitle}</span>}
                {isBp && <QBadge tone="warn">{t('pane.boilerplateTag')}</QBadge>}
                {excluded && <QBadge tone="neutral">{t('pane.excludedTag')}</QBadge>}
                <span
                  className={`${styles.chapterPages} ${styles.pendingText}`}
                  data-pending={draftDryRun.pending ? '' : undefined}
                >
                  {!excluded && !hasDraftError && estPages > 0
                    ? t('pane.estPages', { pages: formatNumber(estPages, 0) })
                    : ''}
                </span>
                <span className={styles.splitSlot}>
                  {canSplitHere && (
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<BookMarked size={12} />}
                      ariaLabel={t('structure.splitAtCurrent')}
                      title={t('structure.splitAtCurrent')}
                      held={applying}
                      testId={`split-here-${leafId}`}
                      onClick={() => {
                        const base = commitInlineEdit(draft);
                        setDraft(splitAtLeaf(base, row.leafIdx, structure.title));
                      }}
                    />
                  )}
                </span>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={excluded ? <EyeOff size={12} /> : <Eye size={12} />}
                  ariaLabel={
                    excluded
                      ? t('pane.includeChapterAria', { title: nodeDisplayTitle(leaf.node) })
                      : t('pane.excludeChapterAria', { title: nodeDisplayTitle(leaf.node) })
                  }
                  title={
                    isSolePrinted
                      ? t('structure.splitMinOne')
                      : excluded
                        ? t('pane.includeChapterTip')
                        : t('pane.excludeChapterTip')
                  }
                  disabled={isSolePrinted}
                  held={!isSolePrinted && applying}
                  testId={`split-toggle-${leafId}`}
                  onClick={() => {
                    const base = commitInlineEdit(draft);
                    const next = toggleLeafPrint(base, row.leafIdx, leaves);
                    if (next) setDraft(next);
                  }}
                />
              </div>
            );
          }}
        />
        <QScrollCue visible={canScrollBottom} />
      </div>

      {/* Polite screen-reader live region for handle steps and suggestions */}
      <div className="q-sr-only" aria-live="polite" role="status">
        {liveAnnouncement}
      </div>
    </div>
  );
}
