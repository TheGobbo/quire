import type {
  LeafSplitEstimate,
  PhysicalSplitSpec,
  StructureReport,
  StructuredWarning,
  VolumeEstimate,
} from '@/client/types';
import type { LeafNodeEntry } from '@/state/structureTree';

/** A change to the whole partition travels with the first volume in the core report. */
export function isSplitImpact(w: StructuredWarning): boolean {
  return w.detail?.kind === 'split_added_pages_changed' || w.detail?.kind === 'book_print_selection_reset';
}

export function splitImpact(volumes: readonly VolumeEstimate[]): StructuredWarning[] {
  return volumes[0]?.structured_warnings?.filter(isSplitImpact) ?? [];
}

export interface SplitBookMeta {
  title: string;
  /** Only a literal override is sent back. An omitted line follows the pattern. */
  subtitle?: string;
  authorLine: string;
}

export interface SplitDraft {
  /** Strictly ascending leaf indices (each in `1..leaves.length - 1`) where book `i + 1` begins. */
  splitIndices: number[];
  /** Leaf node IDs excluded from print (in no physical book). */
  excludedIds: ReadonlySet<number>;
  /** Metadata per physical book (`books.length === splitIndices.length + 1`). */
  books: SplitBookMeta[];
  /** An empty pattern leaves the generated line blank. */
  subtitlePattern: string;
}

/** A delayed preview may supply a generated line, never a previous literal override. */
export function shownBookSubtitle(book: SplitBookMeta, preview: VolumeEstimate | undefined) {
  return book.subtitle ?? (preview?.subtitle_pattern != null ? preview.subtitle : null);
}

export interface LeafGroupInfo {
  groupId: number | null;
  groupTitle: string | null;
}

export type SplitRefusalReason = 'minOne' | 'groupsOnly';

export function bookRange(
  bookIdx: number,
  splitIndices: readonly number[],
  leafCount: number,
): [number, number] {
  const start = bookIdx === 0 ? 0 : splitIndices[bookIdx - 1];
  const end = bookIdx < splitIndices.length ? splitIndices[bookIdx] : leafCount;
  return [start, end];
}

export function bookPrintedCount(
  start: number,
  end: number,
  leaves: readonly LeafNodeEntry[],
  excludedIds: ReadonlySet<number>,
): number {
  let count = 0;
  for (let i = start; i < end; i += 1) {
    if (!excludedIds.has(leaves[i].node.id)) count += 1;
  }
  return count;
}

/** Reuse the recorded pattern across locale changes, and leave older archives' text literal.
 * An explicit blank keeps a cleared title-page line out of a pattern used by the other books. */
export function currentBookSpecs(volumes: readonly VolumeEstimate[], firstSplitPattern = '') {
  const pattern = volumes.find((v) => v.subtitle_pattern != null)?.subtitle_pattern;
  const blank = pattern == null ? undefined : '';
  const specs = volumes.map((v): PhysicalSplitSpec => ({
    title: v.title,
    subtitle: v.subtitle_pattern == null ? v.subtitle ?? blank : undefined,
    author_line: v.author_line ?? undefined,
    node_ids: v.node_ids ?? [],
  }));
  return {
    specs,
    subtitlePattern: pattern ?? (volumes.length > 1 ? '' : firstSplitPattern),
  };
}

/** Merging back to a single book retires the old numbering unless a new pattern was entered. */
export function draftSubtitlePattern(
  draft: SplitDraft,
  initial: SplitDraft,
  previous: readonly VolumeEstimate[],
): string | undefined {
  if (
    draft.books.length === 1 &&
    draft.subtitlePattern === initial.subtitlePattern &&
    (previous.length !== 1 || previous[0].subtitle_pattern == null)
  ) {
    return undefined;
  }
  return draft.subtitlePattern.trim() || undefined;
}

/**
 * Builds the initial editor draft from `structure.volumes` and the complete reading-order leaves.
 * Preserves gapped exclusions and manual subtitles, and normalizes any hand-edited
 * interleaved archive into reading order (returning `normalizedInterleaved: true` so Apply is dirty).
 */
export function buildInitialSplitDraft(
  structure: StructureReport,
  leaves: readonly LeafNodeEntry[],
  defaultSubtitlePattern: string,
): { draft: SplitDraft; normalizedInterleaved: boolean } {
  const leafIndexById = new Map<number, number>();
  leaves.forEach((l, i) => leafIndexById.set(l.node.id, i));

  // Every listed node is out of the volume it sits in, title pages included: the rebuild below
  // drops them all, unlike the one-go action, which leaves title pages alone.
  const boilerplate = new Set(structure.boilerplate_candidates.map((b) => b.node_id));
  const assignedIds = new Set<number>();
  const rawBooks: Array<{
    firstIdx: number;
    lastIdx: number;
    meta: SplitBookMeta;
    excludedOpener: number | undefined;
  }> = [];

  let normalizedInterleaved = false;
  const seenOwner = new Set<number>();

  const { specs, subtitlePattern } = currentBookSpecs(structure.volumes, defaultSubtitlePattern);
  for (const [index, v] of structure.volumes.entries()) {
    let ids: number[];
    if (v.node_ids && v.node_ids.length > 0) {
      ids = [...v.node_ids];
    } else {
      const startIdx = v.first_node != null ? (leafIndexById.get(v.first_node) ?? 0) : 0;
      const endIdx =
        v.last_node != null ? (leafIndexById.get(v.last_node) ?? leaves.length - 1) : leaves.length - 1;
      ids =
        startIdx >= 0 && endIdx >= startIdx
          ? leaves.slice(startIdx, endIdx + 1).map((l) => l.node.id)
          : [];
      const withoutBp = ids.filter((id) => !boilerplate.has(id));
      if (v.node_count === withoutBp.length && withoutBp.length < ids.length) {
        ids = withoutBp;
      }
    }

    const validIndices: number[] = [];
    for (const id of ids) {
      const idx = leafIndexById.get(id);
      if (idx === undefined) continue;
      if (seenOwner.has(id)) {
        normalizedInterleaved = true;
        continue;
      }
      seenOwner.add(id);
      assignedIds.add(id);
      validIndices.push(idx);
    }
    if (validIndices.length === 0) continue;

    const sorted = [...validIndices].sort((a, b) => a - b);
    if (sorted.some((idx, i) => idx !== validIndices[i])) {
      normalizedInterleaved = true;
    }

    rawBooks.push({
      firstIdx: sorted[0],
      lastIdx: sorted[sorted.length - 1],
      excludedOpener: structure.excluded_openers?.[v.volume_id],
      meta: {
        title: v.title || structure.title,
        subtitle: specs[index].subtitle,
        authorLine: v.author_line ?? structure.authors[0] ?? '',
      },
    });
  }

  // Ensure books are strictly ordered by their first leaf.
  for (let i = 1; i < rawBooks.length; i += 1) {
    if (rawBooks[i].firstIdx <= rawBooks[i - 1].lastIdx) {
      normalizedInterleaved = true;
    }
  }
  rawBooks.sort((a, b) => a.firstIdx - b.firstIdx);

  const excludedIds = new Set<number>();
  for (const leaf of leaves) {
    if (!assignedIds.has(leaf.node.id)) {
      excludedIds.add(leaf.node.id);
    }
  }

  // Seed the boundary once. Explicit moves and suggestions own subsequent edits.
  const splitIndices: number[] = [];
  const books: SplitBookMeta[] = [];
  if (rawBooks.length === 0) {
    books.push({
      title: structure.title,
      authorLine: structure.authors[0] ?? '',
    });
  } else {
    books.push(rawBooks[0].meta);
    for (let i = 1; i < rawBooks.length; i += 1) {
      const { firstIdx, excludedOpener } = rawBooks[i];
      const candidate = !normalizedInterleaved && excludedOpener !== undefined
        ? (leafIndexById.get(excludedOpener) ?? firstIdx)
        : firstIdx;
      const prev = splitIndices[splitIndices.length - 1] ?? 0;
      if (candidate > prev && candidate < leaves.length) {
        splitIndices.push(candidate);
        books.push(rawBooks[i].meta);
      } else {
        normalizedInterleaved = true;
      }
    }
  }

  return {
    draft: {
      splitIndices,
      excludedIds,
      books,
      subtitlePattern,
    },
    normalizedInterleaved,
  };
}

/** Converts a `SplitDraft` into core `PhysicalSplitSpec[]` for dry-run preview or Apply. */
export function draftToSpecs(
  draft: SplitDraft,
  leaves: readonly LeafNodeEntry[],
  fallbackTitle: string,
): PhysicalSplitSpec[] {
  const specs: PhysicalSplitSpec[] = [];
  for (let b = 0; b < draft.books.length; b += 1) {
    const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
    const node_ids: number[] = [];
    for (let i = start; i < end; i += 1) {
      const id = leaves[i].node.id;
      if (!draft.excludedIds.has(id)) node_ids.push(id);
    }
    if (node_ids.length === 0) continue;
    const meta = draft.books[b];
    const spec: PhysicalSplitSpec = {
      title: meta.title.trim() || fallbackTitle,
      node_ids,
    };
    if (meta.subtitle !== undefined) spec.subtitle = meta.subtitle;
    if (meta.authorLine.trim()) {
      spec.author_line = meta.authorLine.trim();
    }
    specs.push(spec);
  }
  return specs;
}

/** Builds a lookup map of `nodeId -> { groupId, groupTitle }` from the core preview leaves. */
export function buildLeafGroupMap(
  previewLeaves: readonly LeafSplitEstimate[] | undefined,
): Map<number, LeafGroupInfo> {
  const map = new Map<number, LeafGroupInfo>();
  if (!previewLeaves) return map;
  for (const leaf of previewLeaves) {
    map.set(leaf.node_id, {
      groupId: leaf.group_id ?? null,
      groupTitle: leaf.group_title ?? null,
    });
  }
  return map;
}

/** Checks if a split boundary sits between two leaves sharing the same non-null top-level group. */
export function splitInsideGroup(
  boundary: number,
  leaves: readonly LeafNodeEntry[],
  groupMap: ReadonlyMap<number, LeafGroupInfo>,
): { groupId: number; groupTitle: string } | null {
  if (boundary <= 0 || boundary >= leaves.length) return null;
  const left = groupMap.get(leaves[boundary - 1].node.id);
  const right = groupMap.get(leaves[boundary].node.id);
  if (left?.groupId != null && right?.groupId != null && left.groupId === right.groupId) {
    return {
      groupId: left.groupId,
      groupTitle: left.groupTitle ?? right.groupTitle ?? '',
    };
  }
  return null;
}

/**
 * Returns whether `boundary` is a legal split position for handle `handleIdx`, or why it is
 * refused (`minOne`, `groupsOnly`, or `'excludedRun'` inside consecutive excluded leaves).
 */
export function checkBoundaryLegality(
  boundary: number,
  handleIdx: number,
  splitIndices: readonly number[],
  leaves: readonly LeafNodeEntry[],
  excludedIds: ReadonlySet<number>,
  keepGroups: boolean,
  groupMap: ReadonlyMap<number, LeafGroupInfo>,
): 'ok' | 'excludedRun' | SplitRefusalReason {
  const prevStart = handleIdx === 0 ? 0 : splitIndices[handleIdx - 1];
  const nextEnd =
    handleIdx + 1 < splitIndices.length ? splitIndices[handleIdx + 1] : leaves.length;

  if (boundary <= prevStart || boundary >= nextEnd) return 'minOne';

  // Interior of an excluded run: both neighbours are excluded.
  if (
    excludedIds.has(leaves[boundary - 1].node.id) &&
    excludedIds.has(leaves[boundary].node.id)
  ) {
    return 'excludedRun';
  }

  // Must leave at least one printed leaf on both sides.
  if (
    bookPrintedCount(prevStart, boundary, leaves, excludedIds) === 0 ||
    bookPrintedCount(boundary, nextEnd, leaves, excludedIds) === 0
  ) {
    return 'minOne';
  }

  // Keep groups intact: cannot separate two leaves in the same non-null top-level group.
  if (keepGroups && splitInsideGroup(boundary, leaves, groupMap) !== null) {
    return 'groupsOnly';
  }

  return 'ok';
}

/**
 * Lists every legal leaf boundary index for handle `handleIdx` in ascending order: the boundaries
 * `checkBoundaryLegality` calls `'ok'`, found in one pass over the two books the handle divides.
 */
export function computeLegalPositions(
  handleIdx: number,
  splitIndices: readonly number[],
  leaves: readonly LeafNodeEntry[],
  excludedIds: ReadonlySet<number>,
  keepGroups: boolean,
  groupMap: ReadonlyMap<number, LeafGroupInfo>,
): number[] {
  const prevStart = handleIdx === 0 ? 0 : splitIndices[handleIdx - 1];
  const nextEnd =
    handleIdx + 1 < splitIndices.length ? splitIndices[handleIdx + 1] : leaves.length;
  const printedTotal = bookPrintedCount(prevStart, nextEnd, leaves, excludedIds);
  const out: number[] = [];
  let printedBefore = 0;
  for (let b = prevStart + 1; b < nextEnd; b += 1) {
    const leftExcluded = excludedIds.has(leaves[b - 1].node.id);
    if (!leftExcluded) printedBefore += 1;
    if (printedBefore === 0 || printedBefore === printedTotal) continue;
    if (leftExcluded && excludedIds.has(leaves[b].node.id)) continue;
    if (keepGroups && splitInsideGroup(b, leaves, groupMap) !== null) continue;
    out.push(b);
  }
  return out;
}

/** An existing boundary can sit inside an excluded run or a group. Step from
 * its place in reading order even when it is no longer a legal destination. */
export function stepSplitBoundary(legal: readonly number[], boundary: number, delta: number): number {
  const found = legal.findIndex((position) => position >= boundary);
  const at = found < 0 ? legal.length : found;
  if (delta < 0) return at === 0 ? boundary : legal[Math.max(0, at + delta)];
  const next = legal[at] === boundary ? at + 1 : at;
  if (delta === 0 || next === legal.length) return boundary;
  return legal[Math.min(legal.length - 1, next + delta - 1)];
}

/** True when a chapter row at `leafIdx` can legally start a new book via "Split Here". */
export function canSplitHereAtLeaf(
  leafIdx: number,
  draft: SplitDraft,
  leaves: readonly LeafNodeEntry[],
  keepGroups: boolean,
  groupMap: ReadonlyMap<number, LeafGroupInfo>,
): boolean {
  if (leafIdx <= 0 || leafIdx >= leaves.length) return false;
  if (draft.excludedIds.has(leaves[leafIdx].node.id)) return false;

  // Find owning book.
  let bookIdx = 0;
  while (bookIdx < draft.splitIndices.length && draft.splitIndices[bookIdx] <= leafIdx) {
    bookIdx += 1;
  }
  const [start, end] = bookRange(bookIdx, draft.splitIndices, leaves.length);
  // Must have at least one printed chapter before `leafIdx` in this book.
  if (bookPrintedCount(start, leafIdx, leaves, draft.excludedIds) === 0) return false;
  if (bookPrintedCount(leafIdx, end, leaves, draft.excludedIds) === 0) return false;
  if (keepGroups && splitInsideGroup(leafIdx, leaves, groupMap) !== null) return false;
  return true;
}

/** The book holding leaf `leafIdx`. */
export function bookOfLeaf(leafIdx: number, splitIndices: readonly number[]): number {
  let bookIdx = 0;
  while (bookIdx < splitIndices.length && splitIndices[bookIdx] <= leafIdx) bookIdx += 1;
  return bookIdx;
}

/**
 * The book a list keeps open, found from a chapter in it rather than its position, so the open
 * book keeps its chapters through any edit that adds or removes a book. -1 while none is open.
 */
export function bookHoldingChapter(
  chapterId: number | null,
  leafIndexById: ReadonlyMap<number, number>,
  splitIndices: readonly number[],
): number {
  const leafIdx = chapterId === null ? undefined : leafIndexById.get(chapterId);
  return leafIdx === undefined ? -1 : bookOfLeaf(leafIdx, splitIndices);
}

/**
 * What the Suggested split row shows of the suggestion dry run. A reply for other settings than
 * the ones shown stays on screen, marked stale, only while a newer request is in flight or
 * queued; once that request has failed, the row has no current suggestion to show or apply.
 */
export function shownSuggestion<T>(
  suggestion: T | null,
  current: boolean,
  inFlight: boolean,
): { suggestion: T | null; stale: boolean } {
  if (current) return { suggestion, stale: false };
  return inFlight ? { suggestion, stale: suggestion !== null } : { suggestion: null, stale: false };
}

/** A book edge a chapter row moves: handle `handleIdx` goes to leaf boundary `boundary`. */
export interface SplitEdgeMove {
  handleIdx: number;
  boundary: number;
}

/**
 * The edge move a chapter row's arrow offers. `up` moves the chapter and every chapter above it in
 * its book to the book before; `down` moves it and every chapter below it to the book after. Null
 * where there is no such book (up in the first book, down in the last) or the move is refused: a
 * book left without a printed chapter, an excluded run cut in two, a group cut while Keep groups
 * is on.
 */
export function edgeMoveAtLeaf(
  leafIdx: number,
  dir: 'up' | 'down',
  draft: SplitDraft,
  leaves: readonly LeafNodeEntry[],
  keepGroups: boolean,
  groupMap: ReadonlyMap<number, LeafGroupInfo>,
): SplitEdgeMove | null {
  const bookIdx = bookOfLeaf(leafIdx, draft.splitIndices);
  const move =
    dir === 'up'
      ? bookIdx > 0
        ? { handleIdx: bookIdx - 1, boundary: leafIdx + 1 }
        : null
      : bookIdx < draft.splitIndices.length
        ? { handleIdx: bookIdx, boundary: leafIdx }
        : null;
  if (!move) return null;
  const legality = checkBoundaryLegality(
    move.boundary,
    move.handleIdx,
    draft.splitIndices,
    leaves,
    draft.excludedIds,
    keepGroups,
    groupMap,
  );
  return legality === 'ok' ? move : null;
}

/** Inserts a new split point at `leafIdx`, adding a numbered book whose names come from the core. */
export function splitAtLeaf(
  draft: SplitDraft,
  leafIdx: number,
  fallbackTitle: string,
): SplitDraft {
  let insertPos = 0;
  while (insertPos < draft.splitIndices.length && draft.splitIndices[insertPos] < leafIdx) {
    insertPos += 1;
  }
  if (draft.splitIndices[insertPos] === leafIdx) return draft;

  const prevBook = draft.books[insertPos];
  const nextSplits = [
    ...draft.splitIndices.slice(0, insertPos),
    leafIdx,
    ...draft.splitIndices.slice(insertPos),
  ];
  const nextBooks = [
    ...draft.books.slice(0, insertPos + 1),
    {
      title: fallbackTitle,
      authorLine: prevBook?.authorLine ?? '',
    },
    ...draft.books.slice(insertPos + 1),
  ];
  return { ...draft, splitIndices: nextSplits, books: nextBooks };
}

/** Merges book `bookIdx` (`>= 1`) into `bookIdx - 1`, keeping the earlier book's names. */
export function mergeBookIntoPrev(draft: SplitDraft, bookIdx: number): SplitDraft {
  if (bookIdx <= 0 || bookIdx >= draft.books.length) return draft;
  const nextSplits = draft.splitIndices.filter((_, i) => i !== bookIdx - 1);
  const nextBooks = draft.books.filter((_, i) => i !== bookIdx);
  return { ...draft, splitIndices: nextSplits, books: nextBooks };
}

/** Marks every leaf in `bookIdx` excluded and removes the book (when >= 2 books exist). */
export function excludeBookFromDraft(
  draft: SplitDraft,
  bookIdx: number,
  leaves: readonly LeafNodeEntry[],
): SplitDraft {
  if (draft.books.length <= 1 || bookIdx < 0 || bookIdx >= draft.books.length) return draft;
  const [start, end] = bookRange(bookIdx, draft.splitIndices, leaves.length);
  const nextExcluded = new Set(draft.excludedIds);
  for (let i = start; i < end; i += 1) {
    nextExcluded.add(leaves[i].node.id);
  }
  // Remove split boundary that opened this book (or Book 2's boundary if removing Book 1).
  const splitToRemove = bookIdx === 0 ? 0 : bookIdx - 1;
  const nextSplits = draft.splitIndices.filter((_, i) => i !== splitToRemove);
  const nextBooks = draft.books.filter((_, i) => i !== bookIdx);
  return {
    ...draft,
    splitIndices: nextSplits,
    excludedIds: nextExcluded,
    books: nextBooks,
  };
}

/**
 * Toggles print inclusion for the leaf at `leafIdx`.
 * - Decision 35: toggling off the last printed chapter of a book removes that book cleanly.
 * - Refuses (returns `null`) if it is the last printed chapter in the entire work.
 */
export function toggleLeafPrint(
  draft: SplitDraft,
  leafIdx: number,
  leaves: readonly LeafNodeEntry[],
): SplitDraft | null {
  const leafId = leaves[leafIdx]?.node.id;
  if (leafId === undefined) return draft;

  const isExcluded = draft.excludedIds.has(leafId);
  if (isExcluded) {
    const nextExcluded = new Set(draft.excludedIds);
    nextExcluded.delete(leafId);
    return { ...draft, excludedIds: nextExcluded };
  }

  // Check total printed leaves across whole work.
  const totalPrinted = leaves.length - draft.excludedIds.size;
  if (totalPrinted <= 1) return null;

  // Find owning book.
  let bookIdx = 0;
  while (bookIdx < draft.splitIndices.length && draft.splitIndices[bookIdx] <= leafIdx) {
    bookIdx += 1;
  }
  const [start, end] = bookRange(bookIdx, draft.splitIndices, leaves.length);
  const printedInBook = bookPrintedCount(start, end, leaves, draft.excludedIds);

  const nextExcluded = new Set(draft.excludedIds);
  nextExcluded.add(leafId);

  if (printedInBook <= 1 && draft.books.length > 1) {
    const splitToRemove = bookIdx === 0 ? 0 : bookIdx - 1;
    return {
      ...draft,
      splitIndices: draft.splitIndices.filter((_, i) => i !== splitToRemove),
      excludedIds: nextExcluded,
      books: draft.books.filter((_, i) => i !== bookIdx),
    };
  }

  return { ...draft, excludedIds: nextExcluded };
}

/** Replaces split points with suggested first-node boundaries, keeping book names by position. */
export function applySuggestedSplits(
  draft: SplitDraft,
  suggestedFirstNodeIds: readonly number[],
  leaves: readonly LeafNodeEntry[],
  fallbackTitle: string,
  fallbackAuthor: string,
): SplitDraft {
  const idxById = new Map<number, number>();
  leaves.forEach((l, i) => idxById.set(l.node.id, i));

  const nextSplits: number[] = [];
  for (let i = 1; i < suggestedFirstNodeIds.length; i += 1) {
    const idx = idxById.get(suggestedFirstNodeIds[i]);
    if (idx !== undefined && idx > (nextSplits[nextSplits.length - 1] ?? 0) && idx < leaves.length) {
      nextSplits.push(idx);
    }
  }

  const nextCount = nextSplits.length + 1;
  const nextBooks: SplitBookMeta[] = Array.from({ length: nextCount }, (_, i) => {
    const existing = draft.books[i];
    if (existing) return existing;
    return {
      title: fallbackTitle,
      authorLine: draft.books[0]?.authorLine ?? fallbackAuthor,
    };
  });

  return {
    ...draft,
    splitIndices: nextSplits,
    books: nextBooks,
  };
}

/** True when two drafts represent the exact same partition, exclusions, names, and pattern. */
export function splitDraftsEqual(a: SplitDraft, b: SplitDraft): boolean {
  if (a.subtitlePattern !== b.subtitlePattern) return false;
  if (a.splitIndices.length !== b.splitIndices.length) return false;
  if (a.excludedIds.size !== b.excludedIds.size) return false;
  if (a.books.length !== b.books.length) return false;
  for (let i = 0; i < a.splitIndices.length; i += 1) {
    if (a.splitIndices[i] !== b.splitIndices[i]) return false;
  }
  for (const id of a.excludedIds) {
    if (!b.excludedIds.has(id)) return false;
  }
  for (let i = 0; i < a.books.length; i += 1) {
    const ba = a.books[i];
    const bb = b.books[i];
    if (
      ba.title !== bb.title ||
      ba.subtitle !== bb.subtitle ||
      ba.authorLine !== bb.authorLine
    ) {
      return false;
    }
  }
  return true;
}
