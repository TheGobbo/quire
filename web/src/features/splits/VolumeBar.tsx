import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { SplitSuggestion, VolumeEstimate } from '@/client/types';
import { useI18n } from '@/i18n';
import { type LeafNodeEntry, nodeDisplayTitle } from '@/state/structureTree';
import {
  DRAG_HIT_TARGET_PX,
  QPendingSpinner,
  useDragFrame,
  useMediaQuery,
} from '@/ui';
import { TriangleAlert } from '@/ui/icons';
import {
  bookRange,
  checkBoundaryLegality,
  computeLegalPositions,
  shownBookSubtitle,
  type LeafGroupInfo,
  type SplitDraft,
  splitInsideGroup,
  stepSplitBoundary,
  type SplitRefusalReason,
} from './splitsModel';
import styles from './Splits.module.css';

export interface VolumeBarProps {
  draft: SplitDraft;
  leaves: readonly LeafNodeEntry[];
  leafWeights: ReadonlyMap<number, number>;
  groupMap: ReadonlyMap<number, LeafGroupInfo>;
  volumes: readonly VolumeEstimate[];
  suggestion: SplitSuggestion | null;
  keepGroups: boolean;
  pending: boolean;
  disabled: boolean;
  linkedControl: 'suggest' | 'groups' | null;
  shownBook: number;
  linkedBookIdx: number | null;
  linkedLeafIdx: number | null;
  visibleLeafRange: { start: number; end: number } | null;
  onMoveHandle: (handleIdx: number, nextBoundary: number) => void;
  onRemoveHandle: (handleIdx: number) => void;
  onClickBook: (bookIdx: number) => void;
  onClickLeaf: (leafIdx: number) => void;
  /** The book, and the chapter when one can be pointed at, that a click on the bar would open. */
  onHover: (bookIdx: number | null, leafIdx: number | null) => void;
  onOverviewChange: (isOverview: boolean) => void;
  onNotToScaleChange: (notToScale: boolean) => void;
  onAnnounce: (text: string) => void;
  firstHandleRef?: React.Ref<HTMLButtonElement>;
}

interface HandleItemProps {
  handleIdx: number;
  boundary: number;
  draft: SplitDraft;
  leaves: readonly LeafNodeEntry[];
  groupMap: ReadonlyMap<number, LeafGroupInfo>;
  volumes: readonly VolumeEstimate[];
  keepGroups: boolean;
  disabled: boolean;
  leafCenterX: readonly number[];
  getBarLeft: () => number;
  onMoveHandle: (handleIdx: number, nextBoundary: number) => void;
  onRemoveHandle: (handleIdx: number) => void;
  onReadoutChange: (
    state: {
      handleIdx: number;
      boundary: number;
      refusal: SplitRefusalReason | null;
    } | null,
  ) => void;
  onAnnounce: (text: string) => void;
  onPointerEnter: () => void;
  buttonRef?: React.Ref<HTMLButtonElement>;
}

/** `.segment`'s inline border; the overview draws none. */
const SEGMENT_BORDER_PX = 1;
/** Fewer pixels than this per chapter and a chapter is too narrow to point at or mark. */
const POINTABLE_LEAF_PX = 5;
/** The narrowest stretch of chapters that starts a new span at a group edge on a dense bar. */
const DENSE_SPAN_MIN_PX = 3;

interface BarLayout {
  leafXStart: readonly number[];
  splitX: readonly number[];
}

/** Where the bar draws the boundary before leaf `idx`: on handle `handleIdx`'s line, else at the leaf's edge. */
function boundaryX(layout: BarLayout, idx: number, handleIdx: number): number {
  if (handleIdx >= 0) return layout.splitX[handleIdx] ?? 0;
  return (layout.leafXStart[idx] ?? 0) + 0.5;
}

/** A segment's contents: an excluded run (a notch), or printed chapters `startIdx..endIdx`. */
type SegmentRun =
  | { kind: 'excluded'; startIdx: number; endIdx: number }
  | {
      kind: 'printed';
      startIdx: number;
      endIdx: number;
      weight: number;
      mark: 'hairline' | 'tick' | 'group' | null;
    };

function SplitHandle({
  handleIdx,
  boundary,
  draft,
  leaves,
  groupMap,
  volumes,
  keepGroups,
  disabled,
  leafCenterX,
  getBarLeft,
  onMoveHandle,
  onRemoveHandle,
  onReadoutChange,
  onAnnounce,
  onPointerEnter,
  buttonRef,
}: HandleItemProps) {
  const { t, formatNumber } = useI18n();
  const originRef = useRef(boundary);
  const dragBarLeftRef = useRef(0);
  const currentBoundaryRef = useRef(boundary);
  useEffect(() => {
    currentBoundaryRef.current = boundary;
  });
  const [refused, setRefused] = useState(false);

  const legal = useMemo(
    () =>
      computeLegalPositions(
        handleIdx,
        draft.splitIndices,
        leaves,
        draft.excludedIds,
        keepGroups,
        groupMap,
      ),
    [handleIdx, draft.splitIndices, leaves, draft.excludedIds, keepGroups, groupMap],
  );

  const insideGroup = keepGroups ? splitInsideGroup(boundary, leaves, groupMap) : null;
  const bookA = handleIdx + 1;
  const bookB = handleIdx + 2;
  const leaf = leaves[boundary];
  const groupInfo = leaf ? groupMap.get(leaf.node.id) : undefined;
  const volA = volumes[handleIdx];
  const volB = volumes[handleIdx + 1];

  const valueText = useMemo(() => {
    const beforePart = leaf
      ? t('structure.splitBefore', { title: nodeDisplayTitle(leaf.node) })
      : '';
    const withGroup = groupInfo?.groupTitle ? `${beforePart}, ${groupInfo.groupTitle}` : beforePart;
    const pA = volA
      ? t('common.colonPair', {
          a: t('pane.volBadge', { id: bookA }),
          b: t('pane.estPages', { pages: formatNumber(volA.estimated_pages, 0) }),
        })
      : '';
    const pB = volB
      ? t('common.colonPair', {
          a: t('pane.volBadge', { id: bookB }),
          b: t('pane.estPages', { pages: formatNumber(volB.estimated_pages, 0) }),
        })
      : '';
    return [withGroup, pA, pB].filter(Boolean).join('. ');
  }, [leaf, groupInfo, volA, volB, bookA, bookB, t, formatNumber]);

  const tip = insideGroup
    ? `${t('structure.splitInsideGroup', { group: insideGroup.groupTitle })} ${t('structure.splitHandleTip')}`
    : t('structure.splitHandleTip');

  const clearTimerRef = useRef<number | null>(null);
  const showTimedReadout = (b: number, refusal: SplitRefusalReason | null) => {
    if (clearTimerRef.current !== null) window.clearTimeout(clearTimerRef.current);
    onReadoutChange({ handleIdx, boundary: b, refusal });
    setRefused(refusal !== null);
    clearTimerRef.current = window.setTimeout(() => {
      clearTimerRef.current = null;
      setRefused(false);
      onReadoutChange(null);
    }, 2000);
  };

  useEffect(() => {
    return () => {
      if (clearTimerRef.current !== null) window.clearTimeout(clearTimerRef.current);
    };
  }, []);

  const stepToBoundary = (nextBoundary: number, dir: -1 | 1) => {
    if (legal.length === 0) return;
    if (nextBoundary === boundary) {
      const candidate = boundary + dir;
      const reason = checkBoundaryLegality(
        candidate,
        handleIdx,
        draft.splitIndices,
        leaves,
        draft.excludedIds,
        keepGroups,
        groupMap,
      );
      const refusal: SplitRefusalReason = reason === 'groupsOnly' ? 'groupsOnly' : 'minOne';
      showTimedReadout(boundary, refusal);
      onAnnounce(
        refusal === 'groupsOnly' ? t('structure.splitGroupsOnly') : t('structure.splitMinOne'),
      );
      return;
    }
    onMoveHandle(handleIdx, nextBoundary);
    showTimedReadout(nextBoundary, null);
  };

  const { dragProps } = useDragFrame({
    axis: 'x',
    disabled,
    onDragStart: () => {
      dragBarLeftRef.current = getBarLeft();
      originRef.current = currentBoundaryRef.current;
      onReadoutChange({ handleIdx, boundary: currentBoundaryRef.current, refusal: null });
    },
    onDragMove: ({ clientX }) => {
      if (legal.length === 0) return;
      const relX = clientX - dragBarLeftRef.current;
      // Find nearest boundary across all leaves, then check legality.
      let nearestAll = boundary;
      let bestDistAll = Number.POSITIVE_INFINITY;
      for (let i = 1; i < leaves.length; i += 1) {
        const d = Math.abs((leafCenterX[i] ?? 0) - relX);
        if (d < bestDistAll) {
          bestDistAll = d;
          nearestAll = i;
        }
      }

      // Find nearest legal position.
      let nearestLegal = legal[0];
      let bestDistLegal = Number.POSITIVE_INFINITY;
      for (const pos of legal) {
        const d = Math.abs((leafCenterX[pos] ?? 0) - relX);
        if (d < bestDistLegal) {
          bestDistLegal = d;
          nearestLegal = pos;
        }
      }

      if (nearestLegal !== currentBoundaryRef.current) {
        onMoveHandle(handleIdx, nearestLegal);
      }

      const leg = checkBoundaryLegality(
        nearestAll,
        handleIdx,
        draft.splitIndices,
        leaves,
        draft.excludedIds,
        keepGroups,
        groupMap,
      );
      const distFromHandle = Math.abs(relX - (leafCenterX[nearestLegal] ?? 0));
      const refusal: SplitRefusalReason | null =
        (leg === 'minOne' || leg === 'groupsOnly') && distFromHandle > 12 ? leg : null;
      setRefused(refusal !== null);
      onReadoutChange({ handleIdx, boundary: nearestLegal, refusal });
    },
    onDragEnd: () => {
      setRefused(false);
      onReadoutChange(null);
    },
    onDragCancel: () => {
      setRefused(false);
      onReadoutChange(null);
      if (originRef.current !== currentBoundaryRef.current) {
        onMoveHandle(handleIdx, originRef.current);
      }
    },
    onStep: (dx, _dy, { coarse }) => {
      if (dx === 0) return;
      const delta = dx * (coarse ? 10 : 1);
      stepToBoundary(stepSplitBoundary(legal, boundary, delta), dx);
    },
    onJump: (edge) => {
      stepToBoundary(edge === 'start' ? legal[0] : legal[legal.length - 1], edge === 'start' ? -1 : 1);
    },
    onDelete: () => {
      onRemoveHandle(handleIdx);
    },
  });

  return (
    <div className={styles.handleGap} onPointerEnter={onPointerEnter}>
      <button
        ref={buttonRef}
        type="button"
        role="slider"
        disabled={disabled}
        tabIndex={0}
        aria-orientation="horizontal"
        aria-label={t('structure.splitHandleAria', { a: bookA, b: bookB })}
        aria-valuemin={Math.min(boundary, legal[0] ?? boundary)}
        aria-valuemax={Math.max(boundary, legal[legal.length - 1] ?? boundary)}
        aria-valuenow={boundary}
        aria-valuetext={valueText}
        data-testid={`split-handle-${bookB}`}
        data-q-tip={tip}
        className={`${styles.handle} ${
          insideGroup ? styles.handleWarn : ''
        } ${refused ? styles.handleRefused : ''}`}
        {...dragProps}
      >
        <span className={styles.handleLine} aria-hidden="true" />
        {insideGroup && <span className={styles.handleWarnDot} aria-hidden="true" />}
        <span className={styles.handlePill} aria-hidden="true" />
      </button>
    </div>
  );
}

/** Interactive to-scale volume bar (`Splits` spec 2.5 & 2.6), powered by `useDragFrame`. */
export function VolumeBar({
  draft,
  leaves,
  leafWeights,
  groupMap,
  volumes,
  suggestion,
  keepGroups,
  pending,
  disabled,
  linkedControl,
  shownBook,
  linkedBookIdx,
  linkedLeafIdx,
  visibleLeafRange,
  onMoveHandle,
  onRemoveHandle,
  onClickBook,
  onClickLeaf,
  onHover,
  onOverviewChange,
  onNotToScaleChange,
  onAnnounce,
  firstHandleRef,
}: VolumeBarProps) {
  const { t, tp, formatNumber } = useI18n();
  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const barRef = useRef<HTMLDivElement | null>(null);
  const [barWidth, setBarWidth] = useState(900);
  const [readout, setReadout] = useState<{
    handleIdx: number;
    boundary: number;
    refusal: SplitRefusalReason | null;
  } | null>(null);

  const getBarLeft = useCallback(() => barRef.current?.getBoundingClientRect().left ?? 0, []);

  // A handle deleted from the keyboard hands focus to the handle now in its place, else the one
  // before it, so focus never falls back to the page.
  const refocusRef = useRef<{ handleIdx: number; handles: number } | null>(null);
  const removeHandle = (handleIdx: number) => {
    refocusRef.current = { handleIdx, handles: draft.splitIndices.length };
    onRemoveHandle(handleIdx);
  };
  useLayoutEffect(() => {
    const refocus = refocusRef.current;
    refocusRef.current = null;
    if (!refocus || draft.splitIndices.length !== refocus.handles - 1) return;
    const handles = barRef.current?.querySelectorAll<HTMLElement>('[role="slider"]');
    if (handles?.length) handles[Math.min(refocus.handleIdx, handles.length - 1)].focus();
  }, [draft.splitIndices]);

  useLayoutEffect(() => {
    const el = barRef.current;
    if (!el) return;
    const measure = () => {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0) {
        setBarWidth(rect.width);
      }
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const minSegPx = coarsePointer ? DRAG_HIT_TARGET_PX.coarse : 28;
  const handleGapPx = 6;
  const fitLimit = Math.max(2, Math.floor((barWidth + handleGapPx) / (minSegPx + handleGapPx)));
  const bookCount = draft.books.length;
  const overview = bookCount > fitLimit;

  useEffect(() => {
    onOverviewChange(overview);
  }, [overview, onOverviewChange]);

  // Compute per-book widths and per-leaf X coordinates along the horizontal scale.
  const layout = useMemo(() => {
    // In overview the seam lies over the two books. Reserving a gap per seam would
    // leave dead hit areas and eventually consume the entire width of a narrow screen.
    const gap = overview ? 0 : handleGapPx;
    const border = overview ? 0 : SEGMENT_BORDER_PX;
    const totalGap = Math.max(0, bookCount - 1) * gap;
    const availW = Math.max(60, barWidth - totalGap);

    const bookWeight = draft.books.map((_, b) => {
      const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
      let w = 0;
      for (let i = start; i < end; i += 1) {
        if (!draft.excludedIds.has(leaves[i].node.id)) {
          w += Math.max(0.5, leafWeights.get(leaves[i].node.id) ?? 1);
        }
      }
      return Math.max(1, w);
    });
    const totalWeight = bookWeight.reduce((a, b) => a + b, 0) || 1;

    let widths = bookWeight.map((w) => (w / totalWeight) * availW);
    let notToScale = false;
    if (!overview) {
      // Enforce minimum segment width while preserving sum = availW.
      let deficit = 0;
      const fixed = new Set<number>();
      for (let i = 0; i < widths.length; i += 1) {
        if (widths[i] < minSegPx) {
          deficit += minSegPx - widths[i];
          widths[i] = minSegPx;
          fixed.add(i);
          notToScale = true;
        }
      }
      if (deficit > 0) {
        const flexSum = widths.reduce((acc, w, i) => (fixed.has(i) ? acc : acc + (w - minSegPx)), 0);
        if (flexSum > 0) {
          widths = widths.map((w, i) =>
            fixed.has(i) ? w : Math.max(minSegPx, w - (deficit * (w - minSegPx)) / flexSum),
          );
        }
      }
    }

    const leafXStart: number[] = new Array(leaves.length).fill(0);
    const leafXEnd: number[] = new Array(leaves.length).fill(0);
    // Centre of the gap before book `h + 1`, where handle `h` draws its line.
    const splitX: number[] = [];
    let cursor = 0;
    for (let b = 0; b < bookCount; b += 1) {
      if (b > 0) splitX.push(cursor - gap / 2);
      const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
      const segW = widths[b];
      const bw = bookWeight[b];
      // Count excluded runs (10px notch each when not overview).
      let notchCount = 0;
      let inRun = false;
      for (let i = start; i < end; i += 1) {
        const ex = draft.excludedIds.has(leaves[i].node.id);
        if (ex && !inRun) {
          notchCount += 1;
          inRun = true;
        } else if (!ex) {
          inRun = false;
        }
      }
      const notchW = overview ? 0 : Math.min(10, (segW * 0.4) / Math.max(1, notchCount));
      const printedW = segW - 2 * border - notchCount * notchW;

      let inner = cursor + border;
      let i = start;
      while (i < end) {
        const ex = draft.excludedIds.has(leaves[i].node.id);
        if (ex) {
          const runStart = i;
          while (i < end && draft.excludedIds.has(leaves[i].node.id)) i += 1;
          const runLen = i - runStart;
          const step = notchW / runLen;
          for (let k = runStart; k < i; k += 1) {
            leafXStart[k] = inner + (k - runStart) * step;
            leafXEnd[k] = inner + (k - runStart + 1) * step;
          }
          inner += notchW;
        } else {
          const w = (Math.max(0.5, leafWeights.get(leaves[i].node.id) ?? 1) / bw) * printedW;
          leafXStart[i] = inner;
          leafXEnd[i] = inner + w;
          inner += w;
          i += 1;
        }
      }
      cursor += segW + gap;
    }

    return { widths, leafXStart, leafXEnd, splitX, notToScale };
  }, [overview, bookCount, barWidth, draft, leaves, leafWeights, minSegPx]);

  useEffect(() => {
    onNotToScaleChange(layout.notToScale);
  }, [layout.notToScale, onNotToScaleChange]);

  const printedCount = Math.max(1, leaves.length - draft.excludedIds.size);
  const pxPerLeaf = barWidth / printedCount;
  const densityTier: 1 | 2 | 3 = pxPerLeaf >= 12 ? 1 : pxPerLeaf >= POINTABLE_LEAF_PX ? 2 : 3;

  // One cell per chapter while chapters can be pointed at; on a dense bar one span per stretch,
  // so the bar mounts nodes in proportion to its width, never to the chapter count.
  const segmentRuns = useMemo(() => {
    const isExcluded = (i: number) => draft.excludedIds.has(leaves[i].node.id);
    const groupOf = (i: number) => groupMap.get(leaves[i].node.id)?.groupId ?? null;
    const weightOf = (i: number) => Math.max(0.5, leafWeights.get(leaves[i].node.id) ?? 1);
    return draft.books.map((_, b) => {
      const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
      const runs: SegmentRun[] = [];
      let i = start;
      while (i < end) {
        if (isExcluded(i)) {
          const rs = i;
          while (i < end && isExcluded(i)) i += 1;
          runs.push({ kind: 'excluded', startIdx: rs, endIdx: i - 1 });
          continue;
        }
        const first = runs.length === 0;
        const groupEdge = i > start && groupOf(i - 1) !== groupOf(i) && (groupOf(i - 1) != null || groupOf(i) != null);
        if (densityTier !== 3) {
          const mark = first ? null : groupEdge ? 'group' : densityTier === 1 ? 'hairline' : 'tick';
          runs.push({ kind: 'printed', startIdx: i, endIdx: i, weight: weightOf(i), mark });
          i += 1;
          continue;
        }
        const last = runs[runs.length - 1];
        const extendable =
          last?.kind === 'printed' &&
          last.endIdx === i - 1 &&
          (!groupEdge || (layout.leafXStart[i] ?? 0) - (layout.leafXStart[last.startIdx] ?? 0) < DENSE_SPAN_MIN_PX);
        if (extendable) {
          last.endIdx = i;
          last.weight += weightOf(i);
        } else {
          runs.push({
            kind: 'printed',
            startIdx: i,
            endIdx: i,
            weight: weightOf(i),
            mark: !first && groupEdge ? 'tick' : null,
          });
        }
        i += 1;
      }
      return runs;
    });
  }, [draft, leaves, leafWeights, groupMap, densityTier, layout.leafXStart]);

  // Group brackets across top-level containers with at least one printed leaf.
  const groupBrackets = useMemo(() => {
    const out: Array<{ id: number; title: string; left: number; width: number }> = [];
    let i = 0;
    while (i < leaves.length) {
      const g = groupMap.get(leaves[i].node.id);
      if (g?.groupId == null) {
        i += 1;
        continue;
      }
      const start = i;
      let hasPrinted = false;
      while (i < leaves.length && groupMap.get(leaves[i].node.id)?.groupId === g.groupId) {
        if (!draft.excludedIds.has(leaves[i].node.id)) hasPrinted = true;
        i += 1;
      }
      if (hasPrinted) {
        const left = layout.leafXStart[start] ?? 0;
        const right = layout.leafXEnd[i - 1] ?? left;
        out.push({
          id: g.groupId,
          title: g.groupTitle ?? '',
          left,
          width: Math.max(2, right - left),
        });
      }
    }
    return out;
  }, [leaves, groupMap, draft.excludedIds, layout.leafXStart, layout.leafXEnd]);

  // Suggestion diamonds.
  const leafIndexById = useMemo(() => {
    const m = new Map<number, number>();
    leaves.forEach((l, i) => m.set(l.node.id, i));
    return m;
  }, [leaves]);

  const diamonds = useMemo(() => {
    if (!suggestion || suggestion.volumes.length <= 1) return [];
    const out: Array<{ boundary: number; x: number; filled: boolean; warn: boolean }> = [];
    for (let i = 1; i < suggestion.volumes.length; i += 1) {
      const idx = leafIndexById.get(suggestion.volumes[i].first_node);
      if (idx === undefined) continue;
      const handleIdx = draft.splitIndices.indexOf(idx);
      const x = boundaryX(layout, idx, handleIdx);
      const warn = keepGroups && splitInsideGroup(idx, leaves, groupMap) !== null;
      out.push({ boundary: idx, x, filled: handleIdx >= 0, warn });
    }
    return out;
  }, [suggestion, leafIndexById, layout, draft.splitIndices, keepGroups, leaves, groupMap]);

  // Half the tightest interval leaves room for the diagonal and the hover enlargement.
  const diamondSize = diamonds.reduce((size, point, i) => {
    const gap = point.x - (diamonds[i - 1]?.x ?? 0);
    return Math.min(size, Math.max(2, gap / 2));
  }, 8);

  // A dense map keeps the open book identified after a tap, even without hover.
  const highlightedBook = linkedBookIdx ?? (overview ? shownBook : -1);
  const linkedLeaf = linkedLeafIdx === null ? undefined : leaves[linkedLeafIdx];
  const bookLabels = useMemo(
    () => draft.books.map((_, b) => {
      const badge = t('pane.volBadge', { id: b + 1 });
      const volume = volumes.length === bookCount ? volumes[b] : undefined;
      if (!volume) return badge;
      return [
        badge,
        tp('pane.chaptersCount', volume.chapter_count),
        t('pane.estPages', { pages: formatNumber(volume.estimated_pages, 0) }),
      ].join(' · ');
    }),
    [draft.books, volumes, bookCount, t, tp, formatNumber],
  );

  const readoutLeaf = readout ? leaves[readout.boundary] : null;
  const readoutGroup = readoutLeaf ? groupMap.get(readoutLeaf.node.id)?.groupTitle : null;
  const readoutVolA = readout ? volumes[readout.handleIdx] : null;
  const readoutVolB = readout ? volumes[readout.handleIdx + 1] : null;

  const winLeft =
    visibleLeafRange && leaves.length > 0
      ? (layout.leafXStart[Math.max(0, Math.min(leaves.length - 1, visibleLeafRange.start))] ?? 0)
      : 0;
  const winRight =
    visibleLeafRange && leaves.length > 0
      ? (layout.leafXEnd[Math.max(0, Math.min(leaves.length - 1, visibleLeafRange.end))] ?? barWidth)
      : barWidth;

  return (
    <div
      ref={barRef}
      className={styles.barRegion}
      role="group"
      aria-label={t('structure.splitBarAria')}
      aria-busy={pending ? true : undefined}
      data-overview={overview ? '' : undefined}
      data-testid="split-volume-bar"
    >
      {/* Top-level group strip */}
      <div className={styles.groupStrip} aria-hidden="true">
        {groupBrackets.map((b) => (
          <span
            key={`${b.id}-${b.left}`}
            className={`${styles.groupBracket} ${
              keepGroups ? styles.groupBracketStrong : ''
            } ${linkedControl === 'groups' ? styles.groupBracketLinked : ''}`}
            style={{ left: b.left, width: b.width }}
          >
            {b.width >= 40 ? b.title : ''}
          </span>
        ))}
      </div>

      {/* Suggestion diamond rail */}
      <div className={styles.sugRail} aria-hidden="true">
        {diamonds.map((d) => (
          <span
            key={d.boundary}
            className={`${styles.sugDiamond} ${d.filled ? styles.sugDiamondFilled : ''} ${
              d.warn ? styles.sugDiamondWarn : ''
            } ${linkedControl === 'suggest' ? styles.sugDiamondLinked : ''}`}
            style={{ left: d.x, width: diamondSize }}
          />
        ))}
      </div>

      {/* Proportional paper segments & handles */}
      <div className={styles.barTrack} onPointerLeave={() => onHover(null, null)}>
        {draft.books.map((book, b) => {
          const segW = layout.widths[b] ?? 28;
          const vol = volumes[b];
          const hasWarn = (vol?.structured_warnings?.length ?? 0) > 0;
          const bookNum = b + 1;
          const badgeText = t('pane.volBadge', { id: bookNum });
          const subtitle = shownBookSubtitle(book, vol);
          const displaySub = subtitle && subtitle !== badgeText ? subtitle : book.title;
          const labelText =
            overview && segW < 6 + String(bookCount).length * 7
              ? ''
              : segW >= 180
                ? `${badgeText} · ${displaySub}`
                : segW >= 64
                  ? badgeText
                  : String(bookNum);
          const showPages = segW >= 48 && (!overview || segW >= 64);

          const runs = segmentRuns[b] ?? [];
          const leadingNotch = !overview && runs[0]?.kind === 'excluded';

          return (
            <div key={b} style={{ display: 'contents' }}>
              {b > 0 && overview && <span className={styles.overviewSeam} aria-hidden="true" />}
              {b > 0 && !overview && (
                <SplitHandle
                  handleIdx={b - 1}
                  boundary={draft.splitIndices[b - 1]}
                  draft={draft}
                  leaves={leaves}
                  groupMap={groupMap}
                  volumes={volumes}
                  keepGroups={keepGroups}
                  disabled={disabled}
                  leafCenterX={layout.leafXStart}
                  getBarLeft={getBarLeft}
                  onMoveHandle={onMoveHandle}
                  onRemoveHandle={removeHandle}
                  onReadoutChange={setReadout}
                  onAnnounce={onAnnounce}
                  onPointerEnter={() => onHover(null, null)}
                  buttonRef={b === 1 ? firstHandleRef : undefined}
                />
              )}

              <button
                type="button"
                className={`${styles.segment} ${highlightedBook === b ? styles.segmentLinked : ''}`}
                style={{ width: segW }}
                data-testid={`split-segment-${bookNum}`}
                disabled={disabled}
                aria-label={bookLabels[b]}
                aria-current={shownBook === b ? 'true' : undefined}
                tabIndex={b === Math.max(0, shownBook) ? 0 : -1}
                onClick={() => onClickBook(b)}
                onPointerEnter={() => onHover(b, null)}
                onFocus={() => onHover(b, null)}
                onBlur={() => onHover(null, null)}
                onKeyDown={(event) => {
                  const next = event.key === 'ArrowLeft' ? b - 1
                    : event.key === 'ArrowRight' ? b + 1
                    : event.key === 'Home' ? 0
                    : event.key === 'End' ? bookCount - 1
                    : null;
                  if (next === null) return;
                  event.preventDefault();
                  barRef.current?.querySelectorAll<HTMLButtonElement>(`.${styles.segment}`)[next]?.focus();
                }}
              >
                {runs.map((run) => {
                  if (run.kind === 'excluded') {
                    if (overview) return null;
                    return (
                      <span
                        key={`ex-${run.startIdx}`}
                        className={`${styles.excludedNotch} ${
                          linkedLeafIdx !== null && linkedLeafIdx >= run.startIdx && linkedLeafIdx <= run.endIdx
                            ? styles.excludedNotchLinked
                            : ''
                        }`}
                        data-testid={`split-bar-notch-${leaves[run.startIdx].node.id}`}
                        onPointerEnter={() => onHover(b, run.startIdx)}
                        onClick={(e) => {
                          e.stopPropagation();
                          onClickLeaf(run.startIdx);
                        }}
                      />
                    );
                  }
                  const pointable = run.startIdx === run.endIdx && densityTier !== 3;
                  const markCls =
                    run.mark === 'hairline'
                      ? styles.leafCellHairline
                      : run.mark === 'group'
                        ? styles.leafCellGroupBoundary
                        : run.mark === 'tick'
                          ? styles.leafCellTick
                          : '';
                  return (
                    <span
                      key={leaves[run.startIdx].node.id}
                      className={`${styles.leafCell} ${markCls} ${
                        pointable && linkedLeafIdx === run.startIdx ? styles.leafCellLinked : ''
                      }`}
                      style={{ flexGrow: run.weight, flexBasis: 0 }}
                      // Every part of a segment names its target, so leaving a notch for a
                      // dense span drops the notch's chapter.
                      onPointerEnter={() => onHover(b, pointable ? run.startIdx : null)}
                      onClick={
                        pointable
                          ? (e) => {
                              e.stopPropagation();
                              onClickLeaf(run.startIdx);
                            }
                          : undefined
                      }
                    />
                  );
                })}

                {labelText && (
                  <span
                    className={styles.segmentLabel}
                    style={leadingNotch ? { insetInlineStart: 14 } : undefined}
                  >
                    <span className={styles.segmentTitle}>{labelText}</span>
                    {showPages && vol && (
                      <span
                        className={`${styles.segmentPages} ${
                          hasWarn ? styles.segmentPagesWarn : ''
                        } ${styles.pendingText}`}
                        data-pending={pending ? '' : undefined}
                      >
                        {hasWarn && <TriangleAlert size={11} aria-hidden="true" />}
                        {t('pane.estPages', { pages: formatNumber(vol.estimated_pages, 0) })}
                      </span>
                    )}
                  </span>
                )}
              </button>
            </div>
          );
        })}
        {densityTier === 3 &&
          linkedLeafIdx !== null &&
          leaves[linkedLeafIdx] &&
          !draft.excludedIds.has(leaves[linkedLeafIdx].node.id) && (
            <span
              className={`${styles.leafMark} ${styles.leafCellLinked}`}
              style={{
                left: layout.leafXStart[linkedLeafIdx],
                width: Math.max(2, (layout.leafXEnd[linkedLeafIdx] ?? 0) - (layout.leafXStart[linkedLeafIdx] ?? 0)),
              }}
              aria-hidden="true"
              data-testid="split-bar-linked-leaf"
            />
          )}
      </div>

      {/* List-window marker */}
      <div className={styles.listWindowTrack} aria-hidden="true">
        <div
          className={styles.listWindowBar}
          style={{ left: Math.min(winLeft, barWidth - 12), width: Math.max(12, winRight - winLeft) }}
        />
      </div>

      {/* Fixed readout line + delayed corner spinner */}
      <div className={styles.readoutLine} aria-hidden="true" data-testid="split-bar-readout">
        {readout && readoutLeaf && (
          <>
            <span className={styles.readoutChapter}>
              {t('structure.splitBefore', { title: nodeDisplayTitle(readoutLeaf.node) })}
            </span>
            {readoutGroup && <span>· {readoutGroup}</span>}
            {readout.refusal ? (
              <span className={styles.readoutRefusal}>
                <TriangleAlert size={11} />
                {readout.refusal === 'groupsOnly'
                  ? t('structure.splitGroupsOnly')
                  : t('structure.splitMinOne')}
              </span>
            ) : (
              readoutVolA &&
              readoutVolB && (
                <span className={styles.pendingText} data-pending={pending ? '' : undefined}>
                  {t('pane.volBadge', { id: readout.handleIdx + 1 })}{' '}
                  {t('pane.estPages', { pages: formatNumber(readoutVolA.estimated_pages, 0) })} ·{' '}
                  {t('pane.volBadge', { id: readout.handleIdx + 2 })}{' '}
                  {t('pane.estPages', { pages: formatNumber(readoutVolB.estimated_pages, 0) })}
                </span>
              )
            )}
          </>
        )}
        {!readout && bookLabels[highlightedBook] && (
          <>
            <span className={styles.readoutChapter}>{bookLabels[highlightedBook]}</span>
            {linkedLeaf && <span className={styles.readoutTitle}>{nodeDisplayTitle(linkedLeaf.node)}</span>}
          </>
        )}
        <QPendingSpinner
          pending={pending}
          variant="compact"
          className={styles.barSpinnerCorner}
          testId="split-bar-spinner"
        />
      </div>
    </div>
  );
}
