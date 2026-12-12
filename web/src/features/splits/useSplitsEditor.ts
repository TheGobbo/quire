import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { SplitPreviewReport, StructureReport, VolumeEstimate } from '@/client/types';
import { useI18n } from '@/i18n';
import { collectLeafNodes } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { type QWindowedListHandle, useSingleFlightDryRun } from '@/ui';
import {
  applySuggestedSplits,
  bookRange,
  buildInitialSplitDraft,
  buildLeafGroupMap,
  draftToSpecs,
  mergeBookIntoPrev,
  type SplitDraft,
  splitDraftsEqual,
  splitInsideGroup,
} from './splitsModel';

const BOOK_FOLDERS_OPEN_LIMIT = 6;

/** One row of the windowed chapter list: a book header or a chapter of an expanded book. */
export type SplitsFlatRow =
  | { kind: 'book'; bookIdx: number; firstLeafIdx: number }
  | { kind: 'chapter'; bookIdx: number; leafIdx: number };

/** An open inline rename of one book's title, subtitle and author line. */
export interface SplitsEditingBook {
  bookIdx: number;
  title: string;
  subtitle: string;
  authorLine: string;
}

export interface UseSplitsEditorOptions {
  structure: StructureReport;
  initialTargetPages?: number;
  onApplied: () => void;
}

export type SplitsEditor = ReturnType<typeof useSplitsEditor>;

/**
 * Split into Books draft (`DA-10`): the partition, exclusions and names, the two single-flight
 * dry runs (the draft's estimates and the suggestion), and the list state the volume bar follows.
 * Nothing reaches the book until `apply`.
 */
export function useSplitsEditor({ structure, initialTargetPages, onApplied }: UseSplitsEditorOptions) {
  const { t, tp, formatNumber } = useI18n();
  const { client, projectGen, setPhysicalSplits } = useStudioShallow((s) => ({
    client: s.client,
    projectGen: s.projectGen,
    setPhysicalSplits: s.setPhysicalSplits,
  }));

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

  const [editing, setEditing] = useState<SplitsEditingBook | null>(null);
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const pendingLeafScrollRef = useRef<number | null>(null);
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
  const firstHandleRef = useRef<HTMLButtonElement | null>(null);

  // Single-flight stale-safe dry run for the current draft partition.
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

  // Single-flight stale-safe dry run for the Suggest marks and summary.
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

  // Preview the draft whenever partition, exclusions, names, or subtitle pattern change.
  const draftSpecs = useMemo(
    () => draftToSpecs(draft, leaves, structure.title),
    [draft, leaves, structure.title],
  );
  useEffect(() => {
    if (!client || draftSpecs.length === 0) return;
    draftDryRun.run({ specs: draftSpecs, subtitlePattern: draft.subtitlePattern });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, draftSpecs, draft.subtitlePattern]);

  // Preview the suggestion whenever target, keepGroups, or printed leaves change.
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

  /** Commits an open rename, then applies `change` to the result (`null` keeps it as is). */
  const edit = (change: (base: SplitDraft) => SplitDraft | null) => {
    const base = commitInlineEdit(draft);
    const next = change(base) ?? base;
    if (next !== draft) setDraft(next);
  };

  const startEditing = (bookIdx: number) => {
    edit(() => null);
    const book = draft.books[bookIdx];
    const vol = volumes[bookIdx];
    setEditing({
      bookIdx,
      title: vol?.title || book.title || t('structure.untitledVolume'),
      subtitle: book.customSubtitle ? book.subtitle : '',
      authorLine: book.authorLine,
    });
  };

  // Dirty includes uncommitted text changes in an open inline book rename.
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

  const apply = useCallback(async (): Promise<boolean> => {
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
        // Refresh the dry run so a retry carries the latest state_version.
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

  // Book headers plus the chapters of every expanded book.
  const flatRows = useMemo<SplitsFlatRow[]>(() => {
    const out: SplitsFlatRow[] = [];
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

  // Complete a deferred scroll and flash once an expanded book renders its chapter rows.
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
      // Expand the owning book if collapsed so the row is reachable after re-render.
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

  const toggleCollapsed = (bookIdx: number) =>
    setCollapsedBooks((prev) => {
      const next = new Set(prev);
      if (next.has(bookIdx)) next.delete(bookIdx);
      else next.add(bookIdx);
      return next;
    });

  const setLinked = (bookIdx: number | null, leafIdx: number | null) => {
    setLinkedBookIdx(bookIdx);
    setLinkedLeafIdx(leafIdx);
  };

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

  const insideGroupTitle = keepGroups
    ? (draft.splitIndices
        .map((b) => splitInsideGroup(b, leaves, groupMap))
        .find((g) => g !== null)?.groupTitle ?? null)
    : null;

  const sugLargestPages = useMemo(() => {
    if (!suggestion || suggestion.volumes.length === 0) return 0;
    return Math.max(...suggestion.volumes.map((v) => v.estimated_pages));
  }, [suggestion]);
  const sugHasOvershoot = Boolean(
    suggestion?.structured_warnings?.some((w) => w.detail?.kind === 'split_volume_overshoot'),
  );

  // Unassigned leaves that are not boilerplate candidates.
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

  const suggest = () => {
    if (!suggestion || barMatchesSuggestion) return;
    edit((base) =>
      applySuggestedSplits(
        base,
        suggestion.volumes.map((v) => v.first_node),
        leaves,
        structure.title,
        structure.authors[0] ?? '',
      ),
    );
    setLiveAnnouncement(summaryLine);
  };

  const includeUnassigned = () =>
    edit((base) => {
      const nextExcluded = new Set(base.excludedIds);
      for (const id of unassignedNonBoilerplate) nextExcluded.delete(id);
      return { ...base, excludedIds: nextExcluded };
    });

  const moveHandle = useCallback(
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

  const removeHandle = useCallback((handleIdx: number) => {
    setDraft((prev) => mergeBookIntoPrev(prev, handleIdx + 1));
  }, []);

  const setSubtitlePattern = (subtitlePattern: string) =>
    setDraft((prev) => ({ ...prev, subtitlePattern }));

  return {
    structure,
    leaves,
    boilerplateIds,
    draft,
    targetPages,
    keepGroups,
    volumes,
    groupMap,
    leafWeights,
    leafPages,
    suggestion,
    suggestPending: suggestDryRun.pending,
    barMatchesSuggestion,
    sugLargestPages,
    sugHasOvershoot,
    insideGroupTitle,
    draftPending: draftDryRun.pending,
    anyPending,
    hasDraftError,
    previewError,
    unassignedNonBoilerplate,
    summaryLine,
    isDirty,
    applying,
    overview,
    notToScale,
    liveAnnouncement,
    flatRows,
    collapsedBooks,
    editing,
    focusedRowIdx,
    flashRowKey,
    linkedBookIdx,
    linkedLeafIdx,
    activeOverviewBookIdx,
    visibleLeafRange,
    listRef,
    firstHandleRef,
    setTargetPages,
    setKeepGroups,
    setSubtitlePattern,
    suggest,
    apply,
    includeUnassigned,
    edit,
    startEditing,
    setEditing,
    cancelEditing: () => setEditing(null),
    moveHandle,
    removeHandle,
    scrollToBook,
    scrollToLeaf,
    toggleCollapsed,
    setLinked,
    setFocusedRowIdx,
    setActiveOverviewBookIdx,
    setVisibleRowRange,
    setOverview,
    setNotToScale,
    setLiveAnnouncement,
  };
}
