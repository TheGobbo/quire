import type {
  NudgeAction,
  NudgeBounds,
  NudgeReport,
  ShortTrailingPage,
} from '@/client/types';
import { formatStructuredWarning } from '@/client/humanizeError';
import { useI18n } from '@/i18n';
import { type InspectorPeekItem, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QNumberInput } from '@/ui';
import { FoldVertical, Pencil, SlidersHorizontal } from '@/ui/icons';
import { CappedSectionList, formatSignedDelta, InspectorRow } from './InspectorRow';
import styles from './Inspector.module.css';

export interface InspectorTrailingSectionProps {
  items: readonly ShortTrailingPage[];
  bounds: NudgeBounds;
  maxLeading: number;
  maxTracking: number;
  onLimitsChange: (nextLeading: number, nextTracking: number) => void;
  nudgePreview: NudgeReport | null;
  busyMode: 'preview' | 'apply' | null;
  held: boolean;
  holdTip: string;
  onRunNudge: (dryRun: boolean) => Promise<void>;
  onTuneChapter: (nodeId: number, seed?: { leadingDeltaPt: number; trackingEm: number }) => void;
  onPeek?: (items: InspectorPeekItem[], index: number) => void;
  activeSpreadPage: number | null;
  resetKey: string;
}

/**
 * Craft Inspector "Short Trailing Pages" section (`Inspector` spec 2.7):
 * - Bounds and defaults from core `ContractBounds` (`CI-1`).
 * - Fixed 52px result slot + fixed 88px outcome badge slot per row (zero layout shift).
 */
export function InspectorTrailingSection({
  items,
  bounds,
  maxLeading,
  maxTracking,
  onLimitsChange,
  nudgePreview,
  busyMode,
  held,
  holdTip,
  onRunNudge,
  onTuneChapter,
  onPeek,
  activeSpreadPage,
  resetKey,
}: InspectorTrailingSectionProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const { setActiveSpreadPage, switchCanvasView, selectNode } = useStudioShallow((s) => ({
    setActiveSpreadPage: s.setActiveSpreadPage,
    switchCanvasView: s.switchCanvasView,
    selectNode: s.selectNode,
  }));

  if (items.length === 0 && !nudgePreview) {
    return <p className={styles.emptyHint}>{t('inspector.noTrailing')}</p>;
  }

  const isPreviewResult = Boolean(nudgePreview && nudgePreview.dry_run);
  const resolvedCount = isPreviewResult
    ? nudgePreview!.actions.filter((a) => a.resolved).length
    : 0;
  const noneResolved = isPreviewResult && resolvedCount === 0;
  // A run that resolved no chapter changed nothing, so it says why, after Preview and Apply alike.
  const resolvedNothing = nudgePreview !== null && !nudgePreview.actions.some((a) => a.resolved);

  const nudgeSummarySlot = (
    <div
      className={nudgePreview ? `${styles.nudgeResult} ${styles.nudgeResultShown}` : styles.nudgeResult}
      role="status"
      data-testid="nudge-preview-summary"
    >
      {nudgePreview && (
        <>
          <div>
            <span className={styles.nudgeResultLabel}>
              {nudgePreview.dry_run ? t('inspector.nudgeDryRun') : t('inspector.nudgeApplied')}
            </span>{' '}
            <span>
              {t('inspector.nudgeSummary', {
                beforePages: nudgePreview.before_pages,
                afterPages: nudgePreview.after_pages,
                beforeShort: nudgePreview.before_short_trailing,
                afterShort: nudgePreview.after_short_trailing,
                beforeSheets: nudgePreview.before_sheets,
                afterSheets: nudgePreview.after_sheets,
              })}
            </span>
          </div>
          {resolvedNothing && (
            <span className={styles.nudgeWarnNote}>{t('inspector.nudgeNoResolved')}</span>
          )}
          {(nudgePreview.structured_warnings ?? []).map((w, idx) => (
            <span key={idx} className={styles.nudgeWarnNote}>
              {formatStructuredWarning(w, i18n)}
            </span>
          ))}
        </>
      )}
    </div>
  );

  if (items.length === 0) {
    return (
      <>
        {nudgeSummarySlot}
        <p className={styles.emptyHint}>{t('inspector.noTrailing')}</p>
      </>
    );
  }

  const actionByNode = new Map<number, NudgeAction>();
  if (isPreviewResult && nudgePreview) {
    for (const act of nudgePreview.actions) {
      actionByNode.set(act.node_id, act);
    }
  }

  const activeIndex =
    activeSpreadPage !== null ? items.findIndex((s) => s.page === activeSpreadPage) : -1;

  const isPreviewBusy = busyMode === 'preview';
  const isApplyBusy = busyMode === 'apply';
  const inputsReadOnly = busyMode !== null || held;

  return (
    <>
      <div className={styles.nudgeBlock}>
        <div className={styles.fields2}>
          <QNumberInput
            label={t('inspector.maxLeading')}
            value={maxLeading}
            min={bounds.max_leading_delta_pt.min}
            max={bounds.max_leading_delta_pt.max}
            step={0.05}
            unit={t('unit.pt')}
            disabled={inputsReadOnly}
            testId="inspector-max-leading"
            onChange={(val) => onLimitsChange(val, maxTracking)}
          />
          <QNumberInput
            label={t('inspector.maxTracking')}
            value={maxTracking}
            min={bounds.max_tracking_em.min}
            max={bounds.max_tracking_em.max}
            step={0.005}
            unit={t('unit.em')}
            disabled={inputsReadOnly}
            testId="inspector-max-tracking"
            onChange={(val) => onLimitsChange(maxLeading, val)}
          />
        </div>

        <div className={styles.nudgeBtns}>
          <QButton
            variant="secondary"
            size="xs"
            icon={<FoldVertical size={13} />}
            busy={isPreviewBusy}
            held={!isPreviewBusy && (isApplyBusy || held)}
            title={isApplyBusy || held ? holdTip : t('inspector.nudgePreviewTip')}
            testId="inspector-nudge-preview"
            onClick={() => void onRunNudge(true)}
          >
            {t('inspector.nudgePreview')}
          </QButton>

          <QButton
            variant={noneResolved ? 'secondary' : 'primary'}
            size="xs"
            busy={isApplyBusy}
            held={!isApplyBusy && (isPreviewBusy || held)}
            disabled={noneResolved}
            title={
              noneResolved
                ? t('inspector.nudgeNoResolved')
                : isPreviewBusy || held
                  ? holdTip
                  : t('inspector.nudgeApplyTip')
            }
            testId={
              isPreviewResult && resolvedCount > 0
                ? 'inspector-nudge-apply-previewed'
                : 'inspector-nudge-apply'
            }
            onClick={() => void onRunNudge(false)}
          >
            {isPreviewResult && resolvedCount > 0
              ? tp('inspector.nudgeApplyPreviewed', resolvedCount)
              : t('inspector.nudgeApply')}
          </QButton>
        </div>

        {/* Fixed 52px result slot: arriving/changing/clearing never moves the list below */}
        {nudgeSummarySlot}
      </div>

      <CappedSectionList
        items={items}
        activeIndex={activeIndex}
        resetKey={resetKey}
        showMoreTestId="inspector-trailing-show-more"
        renderRow={(item, idx) => {
          const action = actionByNode.get(item.node_id);
          const leadingWorded = action
            ? t('inspector.overrideLeadingVal', {
                delta: formatSignedDelta(action.leading_delta_pt, 2, formatNumber),
              })
            : '';
          const trackingWorded = action
            ? t('inspector.overrideTrackingVal', {
                delta: formatSignedDelta(action.tracking_em, 3, formatNumber),
              })
            : '';
          const wordedDelta = action ? `${leadingWorded} · ${trackingWorded}` : '';
          const compactDelta = action
            ? `${formatSignedDelta(action.leading_delta_pt, 2, formatNumber)} ${t('unit.pt')} · ${formatSignedDelta(action.tracking_em, 3, formatNumber)} ${t('unit.em')}`
            : '';

          return (
            <InspectorRow
              key={`${item.node_id}-${item.page}`}
              title={item.title}
              current={activeSpreadPage !== null && item.page === activeSpreadPage}
              testId={`trailing-row-${item.node_id}`}
              outcomeSlot={
                action ? (
                  <QBadge
                    tone={action.resolved ? 'ok' : 'neutral'}
                    focusable
                    title={wordedDelta}
                    testId={`trailing-outcome-${item.node_id}`}
                  >
                    {action.resolved
                      ? t('inspector.nudgeActionResolved')
                      : t('inspector.nudgeActionUnresolved')}
                  </QBadge>
                ) : null
              }
              meta={
                <>
                  <button
                    type="button"
                    className={styles.rowLink}
                    data-testid={`trailing-page-${item.node_id}`}
                    data-q-tip={t('images.showInSpread')}
                    onClick={() => {
                      setActiveSpreadPage(item.page);
                      switchCanvasView('spread', { syncPosition: false });
                      onPeek?.(
                        items.map((s) => ({ kind: 'spread', page: s.page })),
                        idx,
                      );
                    }}
                  >
                    {tp('inspector.trailingLines', item.trailing_lines, {
                      lines: item.trailing_lines,
                      page: item.page,
                    })}
                  </button>
                  {action && (
                    <span className={styles.rowDelta} aria-label={wordedDelta}>
                      {compactDelta}
                    </span>
                  )}
                </>
              }
              actions={
                <>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<SlidersHorizontal size={13} />}
                    ariaLabel={t('inspector.overrideTune')}
                    title={t('inspector.overrideTune')}
                    testId={`trailing-tune-${item.node_id}`}
                    onClick={() =>
                      onTuneChapter(
                        item.node_id,
                        action
                          ? {
                              leadingDeltaPt: action.leading_delta_pt,
                              trackingEm: action.tracking_em,
                            }
                          : undefined,
                      )
                    }
                  />
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Pencil size={13} />}
                    ariaLabel={t('inspector.editText')}
                    title={t('inspector.editText')}
                    testId={`trailing-edit-${item.node_id}`}
                    onClick={() => {
                      void selectNode(item.node_id, true);
                      onPeek?.(
                        items.map((s) => ({ kind: 'text', nodeId: s.node_id, blockIndex: 0 })),
                        idx,
                      );
                    }}
                  />
                </>
              }
            />
          );
        }}
      />
    </>
  );
}
