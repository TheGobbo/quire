import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { SplitPreviewReport, StructureReport, VolumeEstimate } from '@/client/types';
import { useI18n } from '@/i18n';
import { bulkBoilerplateIds, collectLeafNodes } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { type QWindowedListHandle, scrollElementIntoContainer, useSingleFlightDryRun } from '@/ui';
import {
  applySuggestedSplits,
  bookHoldingChapter,
  bookOfLeaf,
  bookRange,
  buildInitialSplitDraft,
  buildLeafGroupMap,
  draftSubtitlePattern,
  draftToSpecs,
  edgeMoveAtLeaf,
  isSplitImpact,
  mergeBookIntoPrev,
  shownSuggestion,
  type SplitDraft,
  splitDraftsEqual,
  splitImpact,
  splitInsideGroup,
} from './splitsModel';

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

/** The settings a suggestion is worked out for. */
interface SuggestArgs {
  nodeIds: number[];
  targetPages: number;
  subtitlePattern: string;
  respectContainers: boolean;
}

/**
 * Split into Books draft (`DA-10`): the partition, exclusions and names, the two single-flight
 * dry runs (the draft's estimates and the suggestion), and the list state the volume bar follows.
 * Nothing reaches the book until `apply`.
 */
export function useSplitsEditor({ structure, initialTargetPages, onApplied }: UseSplitsEditorOptions) {
  const { t, tp, formatNumber } = useI18n();
  const { client, projectGen, checkSplitSource, setPhysicalSplits } = useStudioShallow((s) => ({
    client: s.client,
    projectGen: s.projectGen,
    checkSplitSource: s.checkSplitSource,
    setPhysicalSplits: s.setPhysicalSplits,
  }));

  const leaves = useMemo(() => collectLeafNodes(structure.tree), [structure.tree]);
  const leafIndexById = useMemo(() => {
    const m = new Map<number, number>();
    leaves.forEach((l, i) => m.set(l.node.id, i));
    return m;
  }, [leaves]);
  const boilerplateIds = useMemo(
    () => bulkBoilerplateIds(structure.boilerplate_candidates),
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
  // One book open at a time: the list is the book being worked on, every other book one header
  // row. The open book is the one holding this chapter, so it keeps its chapters through merges,
  // splits and suggestions, and a merge of the open book leaves the merged book open. `null`
  // while every book is folded.
  const [openChapterId, setOpenChapterId] = useState<number | null>(() => leaves[0]?.node.id ?? null);
  const shownBook = bookHoldingChapter(openChapterId, leafIndexById, draft.splitIndices);
  const firstChapterId = (bookIdx: number, splitIndices: readonly number[] = draft.splitIndices) =>
    leaves[bookRange(bookIdx, splitIndices, leaves.length)[0]]?.node.id ?? null;
  const collapsedBooks = useMemo<ReadonlySet<number>>(
    () => new Set(draft.books.map((_, i) => i).filter((i) => i !== shownBook)),
    [draft.books, shownBook],
  );

  const [editing, setEditing] = useState<SplitsEditingBook | null>(null);
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  /**
   * A row to bring into view once the rows have caught up with an edit: a book's header, a
   * chapter's row (with focus after an edit made from it), or the header of the book now holding a
   * chapter (with focus after an edit made from a book's header).
   */
  const pendingRowRef = useRef<
    | { kind: 'book'; bookIdx: number }
    | { kind: 'leaf'; leafIdx: number; focus: boolean }
    | { kind: 'header'; leafIdx: number }
    | null
  >(null);
  const [revealTick, setRevealTick] = useState(0);
  const requestReveal = (pending: NonNullable<typeof pendingRowRef.current>) => {
    pendingRowRef.current = pending;
    setRevealTick((n) => n + 1);
  };
  const [linkedBookIdx, setLinkedBookIdx] = useState<number | null>(null);
  const [linkedLeafIdx, setLinkedLeafIdx] = useState<number | null>(null);
  const [focusedRowIdx, setFocusedRowIdx] = useState(0);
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
    { specs: ReturnType<typeof draftToSpecs>; subtitlePattern?: string },
    { specs: ReturnType<typeof draftToSpecs>; report: SplitPreviewReport }
  >({
    generation: projectGen,
    execute: async ({ specs, subtitlePattern }) => {
      if (!client) throw new Error('Engine not ready');
      const report = await client.previewPhysicalSplits(specs, { subtitlePattern });
      return { specs, report };
    },
  });

  // Single-flight stale-safe dry run for the Suggest marks and summary.
  // Each reply carries the settings it was worked out for, so Suggest can tell a reply for the
  // target on screen from one for a target the field held a moment ago.
  const suggestDryRun = useSingleFlightDryRun<
    SuggestArgs,
    { args: SuggestArgs; report: SplitPreviewReport }
  >({
    generation: projectGen,
    execute: async (args) => {
      if (!client) throw new Error('Engine not ready');
      return { args, report: await client.previewAutoSplits(args) };
    },
  });

  const printedNodeIds = useMemo(
    () => leaves.map((l) => l.node.id).filter((id) => !draft.excludedIds.has(id)),
    [leaves, draft.excludedIds],
  );

  // Preview the draft whenever partition, exclusions, names, or subtitle pattern change.
  const subtitlePattern = draftSubtitlePattern(draft, initialDraft, structure.volumes);
  const draftSpecs = useMemo(
    () => draftToSpecs(draft, leaves, structure.title),
    [draft, leaves, structure.title],
  );
  useEffect(() => {
    if (!client || draftSpecs.length === 0) return;
    draftDryRun.run({ specs: draftSpecs, subtitlePattern });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, draftSpecs, subtitlePattern]);

  // Preview the suggestion whenever target, keepGroups, or printed leaves change.
  const suggestArgs = useMemo<SuggestArgs>(
    () => ({
      nodeIds: printedNodeIds,
      targetPages,
      subtitlePattern: draft.subtitlePattern.trim(),
      respectContainers: keepGroups,
    }),
    [printedNodeIds, targetPages, keepGroups, draft.subtitlePattern],
  );
  useEffect(() => {
    if (!client || suggestArgs.nodeIds.length === 0) return;
    suggestDryRun.run(suggestArgs);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [client, suggestArgs]);

  const previewReport = draftDryRun.data?.report;
  // A preview for the previous partition can still be visible while this one runs.
  const draftCurrent = draftDryRun.data?.specs === draftSpecs && !draftDryRun.pending && !draftDryRun.error;
  /** True once the suggestion held was worked out for the settings shown. */
  const suggestionCurrent = suggestDryRun.data?.args === suggestArgs;
  // A stale suggestion stays on screen (marked stale) only while a newer request runs.
  const { suggestion, stale: suggestionStale } = shownSuggestion(
    suggestDryRun.data?.report.suggestion ?? null,
    suggestionCurrent,
    suggestDryRun.pending,
  );
  const anyPending = draftDryRun.pending || suggestDryRun.pending;
  const hasDraftError = draftDryRun.error !== null;
  const previewError = draftDryRun.error ?? suggestDryRun.error;

  // A chapter removed by another writer can invalidate the draft before a preview is available.
  useEffect(() => {
    if (previewError) void checkSplitSource(structure.state_version);
  }, [previewError, checkSplitSource, structure.state_version]);

  const { volumes, impact } = useMemo(() => {
    const books: VolumeEstimate[] = hasDraftError ? [] : previewReport?.volumes ?? structure.volumes;
    const impact = splitImpact(books);
    if (impact.length === 0) return { volumes: books, impact };
    const [first, ...rest] = books;
    return {
      volumes: [{ ...first, structured_warnings: (first.structured_warnings ?? []).filter((w) => !isSplitImpact(w)) }, ...rest],
      impact,
    };
  }, [hasDraftError, previewReport?.volumes, structure.volumes]);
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
              subtitle: nextSub === (cur.subtitle ?? '').trim() ? cur.subtitle : nextSub || undefined,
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
    if (applyingRef.current) return draft;
    const base = commitInlineEdit(draft);
    const next = change(base) ?? base;
    if (next !== draft) setDraft(next);
    return next;
  };

  const startEditing = (bookIdx: number) => {
    if (applyingRef.current) return;
    // A preview may still describe a previous name or a different partition.
    const book = edit(() => null).books[bookIdx];
    setEditing({
      bookIdx,
      title: book.title,
      subtitle: book.subtitle ?? '',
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
      editing.subtitle.trim() !== (book.subtitle ?? '').trim() ||
      editing.authorLine.trim() !== book.authorLine.trim()
    );
  }, [editing, draft.books]);

  const isDirty = normalizedInterleaved || editingDirty || !splitDraftsEqual(draft, initialDraft);

  const apply = useCallback(async (): Promise<boolean> => {
    if (applyingRef.current || draftDryRun.pending) return false;
    const finalized = commitInlineEdit(draft);
    if (finalized !== draft) setDraft(finalized);
    if (!draftCurrent || !previewReport) {
      // A corrected inline title starts a new preview through the changed draft.
      if (finalized === draft) draftDryRun.run({ specs: draftSpecs, subtitlePattern });
      return false;
    }
    const specs = draftToSpecs(finalized, leaves, structure.title);
    if (specs.length === 0) return false;
    applyingRef.current = true;
    setApplying(true);
    try {
      const ok = await setPhysicalSplits(specs, {
        subtitlePattern,
        expectedStateVersion: previewReport.state_version,
      }, structure.state_version);
      if (ok) {
        onApplied();
      } else if (finalized === draft) {
        // A finalized inline edit already triggers its own new preview.
        draftDryRun.run({ specs: draftSpecs, subtitlePattern });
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
    previewReport,
    draftCurrent,
    draftSpecs,
    subtitlePattern,
    setPhysicalSplits,
    draftDryRun,
    onApplied,
  ]);

  // All book headers, plus the chapters of the open book.
  const flatRows = useMemo<SplitsFlatRow[]>(() => {
    const out: SplitsFlatRow[] = [];
    for (let b = 0; b < draft.books.length; b += 1) {
      const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
      out.push({ kind: 'book', bookIdx: b, firstLeafIdx: start });
      if (b === shownBook) {
        for (let i = start; i < end; i += 1) {
          out.push({ kind: 'chapter', bookIdx: b, leafIdx: i });
        }
      }
    }
    return out;
  }, [draft.books.length, draft.splitIndices, leaves.length, shownBook]);

  const visibleLeafRange = useMemo(() => {
    if (flatRows.length === 0) return null;
    const firstRow = flatRows[Math.max(0, Math.min(flatRows.length - 1, visibleRowRange.first))];
    const lastRow = flatRows[Math.max(0, Math.min(flatRows.length - 1, visibleRowRange.last - 1))];
    const start = firstRow.kind === 'chapter' ? firstRow.leafIdx : firstRow.firstLeafIdx;
    // A folded header stands for the whole book, an expanded one for its start.
    const end =
      lastRow.kind === 'chapter'
        ? lastRow.leafIdx
        : lastRow.bookIdx === shownBook
          ? lastRow.firstLeafIdx
          : (draft.splitIndices[lastRow.bookIdx] ?? leaves.length) - 1;
    return { start, end: Math.max(start, end) };
  }, [flatRows, visibleRowRange, shownBook, draft.splitIndices, leaves.length]);

  const flashRow = (key: string) => {
    setFlashRowKey(key);
    window.setTimeout(() => setFlashRowKey((cur) => (cur === key ? null : cur)), 260);
  };

  /**
   * Scrolls row `idx` into view and flashes it, or puts keyboard focus on it. Focus that is still
   * inside the row (an edit that left the row's button in place) stays where it is.
   */
  const revealRow = (idx: number, key: string, focus: boolean) => {
    listRef.current?.scrollToIndex(idx, focus ? 'nearest' : 'center');
    if (!focus) {
      window.requestAnimationFrame(() => flashRow(key));
      return;
    }
    setFocusedRowIdx(idx);
    // The windowed list mounts the row once it has scrolled there, so try for a few frames.
    let frames = 0;
    const focusRow = () => {
      const el = listRef.current?.element?.querySelector<HTMLElement>(`[data-row-index="${idx}"]`);
      if (el) {
        if (!el.contains(document.activeElement)) el.focus();
      } else if ((frames += 1) < 6) window.requestAnimationFrame(focusRow);
    };
    window.requestAnimationFrame(focusRow);
  };

  const scrollToBook = (bookIdx: number) => {
    if (bookIdx !== shownBook) setOpenChapterId(firstChapterId(bookIdx));
    requestReveal({ kind: 'book', bookIdx });
  };

  // Finish a scroll (and a focus move) once the rows have caught up with the open book and the draft.
  useLayoutEffect(() => {
    const pending = pendingRowRef.current;
    if (pending === null) return;
    let idx: number;
    if (pending.kind === 'leaf') {
      idx = flatRows.findIndex((r) => r.kind === 'chapter' && r.leafIdx === pending.leafIdx);
    } else {
      const bookIdx =
        pending.kind === 'book' ? pending.bookIdx : bookOfLeaf(pending.leafIdx, draft.splitIndices);
      idx = flatRows.findIndex((r) => r.kind === 'book' && r.bookIdx === bookIdx);
    }
    if (idx < 0) return;
    pendingRowRef.current = null;
    // On a phone the list itself can be below the settings in the outer scroll area.
    const list = listRef.current?.element;
    if (list) scrollElementIntoContainer(list);
    if (pending.kind === 'book') {
      // The header alone at the bottom of the list gives no view of the selected chapters.
      listRef.current?.scrollToIndex(idx, 'start');
      setFocusedRowIdx(idx);
      flashRow(`book-${pending.bookIdx}`);
    } else if (pending.kind === 'header') {
      revealRow(idx, '', true);
    } else {
      revealRow(idx, `leaf-${leaves[pending.leafIdx]?.node.id}`, pending.focus);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [flatRows, leaves, revealTick]);

  const scrollToLeaf = (leafIdx: number) => {
    if (bookOfLeaf(leafIdx, draft.splitIndices) !== shownBook) {
      setOpenChapterId(leaves[leafIdx]?.node.id ?? null);
    }
    requestReveal({ kind: 'leaf', leafIdx, focus: false });
  };

  /** Opens `bookIdx` and folds the book that was open; on the open book, folds it. */
  const toggleCollapsed = (bookIdx: number) => {
    if (shownBook === bookIdx) setOpenChapterId(null);
    else scrollToBook(bookIdx);
  };

  /**
   * An edit made from a chapter row: the book holding the chapter afterwards is the open one, and
   * focus lands back on the chapter's row (Split here moves the row into a new book; an arrow
   * moves it into the next or previous one).
   */
  const editFromChapter = (leafIdx: number, change: (base: SplitDraft) => SplitDraft | null) => {
    edit(change);
    setOpenChapterId(leaves[leafIdx]?.node.id ?? null);
    requestReveal({ kind: 'leaf', leafIdx, focus: true });
  };

  /**
   * An edit made from book `bookIdx`'s header (merge, exclude): the open book keeps its chapters,
   * and focus lands on the header of the book that now holds this book's first chapter.
   */
  const editFromHeader = (bookIdx: number, change: (base: SplitDraft) => SplitDraft | null) => {
    const leafIdx = bookRange(bookIdx, draft.splitIndices, leaves.length)[0];
    edit(change);
    requestReveal({ kind: 'header', leafIdx });
  };

  /** Moves a book edge from a chapter row's arrow (`edgeMoveAtLeaf`). */
  const moveEdge = (leafIdx: number, dir: 'up' | 'down') => {
    const move = edgeMoveAtLeaf(leafIdx, dir, draft, leaves, keepGroups, groupMap);
    if (!move) return;
    editFromChapter(leafIdx, (base) => {
      const splitIndices = [...base.splitIndices];
      splitIndices[move.handleIdx] = move.boundary;
      return { ...base, splitIndices };
    });
  };

  const setLinked = (bookIdx: number | null, leafIdx: number | null) => {
    setLinkedBookIdx(bookIdx);
    setLinkedLeafIdx(leafIdx);
  };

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

  // Include all acts on the current draft, even while the previous preview is visible.
  const unassignedNonBoilerplate = useMemo(
    () => [...draft.excludedIds].filter((id) => !boilerplateIds.has(id)),
    [draft.excludedIds, boilerplateIds],
  );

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
    if (!suggestion || !suggestionCurrent || barMatchesSuggestion) return;
    edit((base) =>
      applySuggestedSplits(
        base,
        suggestion.volumes.map((v) => v.first_node),
        leaves,
        structure.title,
        structure.authors[0] ?? '',
      ),
    );
    setLiveAnnouncement(tp('structure.booksCount', suggestion.volumes.length));
  };

  const includeUnassigned = () =>
    edit((base) => {
      const nextExcluded = new Set(base.excludedIds);
      for (const id of unassignedNonBoilerplate) nextExcluded.delete(id);
      return { ...base, excludedIds: nextExcluded };
    });

  const moveHandle = (handleIdx: number, nextBoundary: number) => {
    edit((base) => {
      if (base.splitIndices[handleIdx] === nextBoundary) return null;
      const splitIndices = [...base.splitIndices];
      splitIndices[handleIdx] = nextBoundary;
      return { ...base, splitIndices };
    });
    // The book after the handle opens, followed by its first chapter once the edge has moved.
    setOpenChapterId(leaves[nextBoundary]?.node.id ?? null);
    requestReveal({ kind: 'book', bookIdx: handleIdx + 1 });
  };

  const mergeBook = (bookIdx: number) =>
    editFromHeader(bookIdx, (base) => mergeBookIntoPrev(base, bookIdx));

  /**
   * Deletes split handle `handleIdx` from the bar. While another handle remains, focus stays in the
   * bar (`VolumeBar` moves it to a neighbour) and the list only scrolls to the merged book; the
   * last handle hands focus to that book's header, as a merge from the list does.
   */
  const removeHandle = (handleIdx: number) => {
    if (draft.splitIndices.length <= 1) {
      mergeBook(handleIdx + 1);
      return;
    }
    edit((base) => mergeBookIntoPrev(base, handleIdx + 1));
    requestReveal({ kind: 'book', bookIdx: handleIdx });
  };

  const setSubtitlePattern = (subtitlePattern: string) =>
    edit((base) => ({ ...base, subtitlePattern }));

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
    suggestionStale,
    barMatchesSuggestion,
    sugLargestPages,
    sugHasOvershoot,
    insideGroupTitle,
    draftPending: draftDryRun.pending,
    draftCurrent,
    impact,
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
    shownBook,
    editing,
    focusedRowIdx,
    flashRowKey,
    linkedBookIdx,
    linkedLeafIdx,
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
    moveEdge,
    editFromChapter,
    editFromHeader,
    mergeBook,
    removeHandle,
    scrollToBook,
    scrollToLeaf,
    toggleCollapsed,
    setLinked,
    setFocusedRowIdx,
    setVisibleRowRange,
    setOverview,
    setNotToScale,
    setLiveAnnouncement,
  };
}
