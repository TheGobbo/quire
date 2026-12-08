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
  type LeafGroupInfo,
  type SplitDraft,
  splitInsideGroup,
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
  linkedBookIdx: number | null;
  linkedLeafIdx: number | null;
  activeOverviewBookIdx: number;
  visibleLeafRange: { start: number; end: number } | null;
  onMoveHandle: (handleIdx: number, nextBoundary: number) => void;
  onRemoveHandle: (handleIdx: number) => void;
  onClickBook: (bookIdx: number) => void;
  onClickLeaf: (leafIdx: number) => void;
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
  overview: boolean;
  isOverviewFocusable: boolean;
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
  buttonRef?: React.Ref<HTMLButtonElement>;
}

function SplitHandle({
  handleIdx,
  boundary,
  draft,
  leaves,
  groupMap,
  volumes,
  keepGroups,
  disabled,
  overview,
  isOverviewFocusable,
  leafCenterX,
  getBarLeft,
  onMoveHandle,
  onRemoveHandle,
  onReadoutChange,
  onAnnounce,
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

  const stepToIndex = (targetIdxInLegal: number, dir: -1 | 1) => {
    if (legal.length === 0) return;
    const curPos = legal.indexOf(boundary);
    const clamped = Math.max(0, Math.min(legal.length - 1, targetIdxInLegal));
    const nextBoundary = legal[clamped];
    if (nextBoundary === boundary || curPos === clamped) {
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
    disabled: disabled || (overview && !isOverviewFocusable),
    onDragStart: () => {
      dragBarLeftRef.current = getBarLeft();
      originRef.current = currentBoundaryRef.current;
      onReadoutChange({ handleIdx, boundary: currentBoundaryRef.current, refusal: null });
    },
    onDragMove: ({ clientX }) => {
      if (overview || legal.length === 0) return;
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
      const curIdx = legal.indexOf(boundary);
      const base = curIdx >= 0 ? curIdx : 0;
      const delta = dx * (coarse ? 10 : 1);
      stepToIndex(base + delta, dx > 0 ? 1 : -1);
    },
    onJump: (edge) => {
      stepToIndex(edge === 'start' ? 0 : legal.length - 1, edge === 'start' ? -1 : 1);
    },
    onDelete: () => {
      onRemoveHandle(handleIdx);
    },
  });

  if (overview && !isOverviewFocusable) {
    return (
      <div className={styles.handleGap} aria-hidden="true">
        <span className={styles.handleLine} />
      </div>
    );
  }

  return (
    <div className={styles.handleGap}>
      <button
        ref={buttonRef}
        type="button"
        role="slider"
        tabIndex={0}
        aria-orientation="horizontal"
        aria-label={t('structure.splitHandleAria', { a: bookA, b: bookB })}
        aria-valuemin={legal[0] ?? boundary}
        aria-valuemax={legal[legal.length - 1] ?? boundary}
        aria-valuenow={boundary}
        aria-valuetext={valueText}
        data-testid={`split-handle-${bookB}`}
        data-q-tip={tip}
        className={`${styles.handle} ${overview ? styles.handleOverview : ''} ${
          insideGroup ? styles.handleWarn : ''
        } ${refused ? styles.handleRefused : ''}`}
        {...dragProps}
      >
        <span className={styles.handleLine} aria-hidden="true" />
        {!overview && (
          <>
            {insideGroup && <span className={styles.handleWarnDot} aria-hidden="true" />}
            <span className={styles.handlePill} aria-hidden="true" />
          </>
        )}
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
  linkedBookIdx,
  linkedLeafIdx,
  activeOverviewBookIdx,
  visibleLeafRange,
  onMoveHandle,
  onRemoveHandle,
  onClickBook,
  onClickLeaf,
  onOverviewChange,
  onNotToScaleChange,
  onAnnounce,
  firstHandleRef,
}: VolumeBarProps) {
  const { t, formatNumber } = useI18n();
  const coarsePointer = useMediaQuery('(pointer: coarse)');
  const barRef = useRef<HTMLDivElement | null>(null);
  const [barWidth, setBarWidth] = useState(900);
  const [readout, setReadout] = useState<{
    handleIdx: number;
    boundary: number;
    refusal: SplitRefusalReason | null;
  } | null>(null);

  const getBarLeft = useCallback(() => barRef.current?.getBoundingClientRect().left ?? 0, []);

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
    const gap = overview ? 2 : handleGapPx;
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
    let cursor = 0;
    for (let b = 0; b < bookCount; b += 1) {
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
      const printedW = Math.max(2, segW - notchCount * notchW);

      let inner = cursor;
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

    return { widths, leafXStart, leafXEnd, notToScale };
  }, [overview, bookCount, barWidth, draft, leaves, leafWeights, minSegPx]);

  useEffect(() => {
    onNotToScaleChange(layout.notToScale);
  }, [layout.notToScale, onNotToScaleChange]);

  const printedCount = Math.max(1, leaves.length - draft.excludedIds.size);
  const pxPerLeaf = barWidth / printedCount;
  const densityTier: 1 | 2 | 3 = pxPerLeaf >= 12 ? 1 : pxPerLeaf >= 5 ? 2 : 3;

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

  const splitSet = useMemo(() => new Set(draft.splitIndices), [draft.splitIndices]);
  const diamonds = useMemo(() => {
    if (!suggestion || suggestion.volumes.length <= 1) return [];
    const out: Array<{ boundary: number; x: number; filled: boolean; warn: boolean }> = [];
    for (let i = 1; i < suggestion.volumes.length; i += 1) {
      const idx = leafIndexById.get(suggestion.volumes[i].first_node);
      if (idx === undefined) continue;
      const x = layout.leafXStart[idx] ?? 0;
      const warn = keepGroups && splitInsideGroup(idx, leaves, groupMap) !== null;
      out.push({ boundary: idx, x, filled: splitSet.has(idx), warn });
    }
    return out;
  }, [suggestion, leafIndexById, layout.leafXStart, keepGroups, leaves, groupMap, splitSet]);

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
      data-agent-watch=""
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
            style={{ left: d.x }}
          />
        ))}
      </div>

      {/* Proportional paper segments & handles */}
      <div className={styles.barTrack}>
        {draft.books.map((book, b) => {
          const [start, end] = bookRange(b, draft.splitIndices, leaves.length);
          const segW = layout.widths[b] ?? 28;
          const vol = volumes[b];
          const hasWarn = (vol?.structured_warnings?.length ?? 0) > 0;
          const bookNum = b + 1;
          const badgeText = t('pane.volBadge', { id: bookNum });
          const displaySub =
            vol?.subtitle && vol.subtitle !== badgeText ? vol.subtitle : book.title;
          const labelText =
            overview && segW < 28
              ? ''
              : segW >= 180
                ? `${badgeText} · ${displaySub}`
                : segW >= 64
                  ? badgeText
                  : String(bookNum);
          const showPages = segW >= 48 && (!overview || segW >= 64);

          // Group leaves inside this segment into printed cells and excluded runs.
          const runs: Array<
            | { kind: 'excluded'; startIdx: number; endIdx: number }
            | { kind: 'leaf'; idx: number; weight: number }
          > = [];
          let i = start;
          while (i < end) {
            if (draft.excludedIds.has(leaves[i].node.id)) {
              const rs = i;
              while (i < end && draft.excludedIds.has(leaves[i].node.id)) i += 1;
              runs.push({ kind: 'excluded', startIdx: rs, endIdx: i - 1 });
            } else {
              runs.push({
                kind: 'leaf',
                idx: i,
                weight: Math.max(0.5, leafWeights.get(leaves[i].node.id) ?? 1),
              });
              i += 1;
            }
          }
          const leadingNotch = !overview && runs[0]?.kind === 'excluded';

          return (
            <div key={b} style={{ display: 'contents' }}>
              {b > 0 && (
                <SplitHandle
                  handleIdx={b - 1}
                  boundary={draft.splitIndices[b - 1]}
                  draft={draft}
                  leaves={leaves}
                  groupMap={groupMap}
                  volumes={volumes}
                  keepGroups={keepGroups}
                  disabled={disabled}
                  overview={overview}
                  isOverviewFocusable={b === Math.max(1, activeOverviewBookIdx)}
                  leafCenterX={layout.leafXStart}
                  getBarLeft={getBarLeft}
                  onMoveHandle={onMoveHandle}
                  onRemoveHandle={onRemoveHandle}
                  onReadoutChange={setReadout}
                  onAnnounce={onAnnounce}
                  buttonRef={b === 1 ? firstHandleRef : undefined}
                />
              )}

              <div
                className={`${styles.segment} ${
                  linkedBookIdx === b ? styles.segmentLinked : ''
                }`}
                style={{ width: segW }}
                data-testid={`split-segment-${bookNum}`}
                onClick={() => onClickBook(b)}
              >
                {runs.map((run, rIdx) => {
                  if (run.kind === 'excluded') {
                    if (overview) return null;
                    return (
                      <span
                        key={`ex-${run.startIdx}`}
                        className={styles.excludedNotch}
                        onClick={(e) => {
                          e.stopPropagation();
                          onClickLeaf(run.startIdx);
                        }}
                      />
                    );
                  }
                  const prevGroup =
                    run.idx > start ? groupMap.get(leaves[run.idx - 1].node.id)?.groupId : null;
                  const curGroup = groupMap.get(leaves[run.idx].node.id)?.groupId ?? null;
                  const isGroupBoundary = rIdx > 0 && prevGroup !== curGroup && (prevGroup != null || curGroup != null);
                  const markCls =
                    rIdx === 0
                      ? ''
                      : densityTier === 1
                        ? isGroupBoundary
                          ? styles.leafCellGroupBoundary
                          : styles.leafCellHairline
                        : densityTier === 2
                          ? isGroupBoundary
                            ? styles.leafCellGroupBoundary
                            : styles.leafCellTick
                          : isGroupBoundary
                            ? styles.leafCellTick
                            : '';

                  return (
                    <span
                      key={leaves[run.idx].node.id}
                      className={`${styles.leafCell} ${markCls} ${
                        linkedLeafIdx === run.idx ? styles.leafCellLinked : ''
                      }`}
                      style={{ flexGrow: run.weight, flexBasis: 0 }}
                      onClick={(e) => {
                        if (densityTier === 3) return;
                        e.stopPropagation();
                        onClickLeaf(run.idx);
                      }}
                    />
                  );
                })}

                {labelText && (
                  <div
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
                  </div>
                )}
              </div>
            </div>
          );
        })}
      </div>

      {/* List-window marker */}
      <div className={styles.listWindowTrack} aria-hidden="true">
        <div
          className={styles.listWindowBar}
          style={{ left: winLeft, width: Math.max(12, winRight - winLeft) }}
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
