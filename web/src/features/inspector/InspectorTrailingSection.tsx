import type {
  NudgeAction,
  NudgeBounds,
  NudgeReport,
  ShortTrailingPage,
} from '@/client/types';
import { formatStructuredWarning } from '@/client/humanizeError';
import { shortPagesFixed } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { type InspectorPeekItem, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QNumberInput } from '@/ui';
import { FoldVertical, Pencil, SlidersHorizontal, TriangleAlert } from '@/ui/icons';
import { CappedSectionList, formatSignedDelta, InspectorBrief, InspectorRow } from './InspectorRow';
import styles from './Inspector.module.css';

export interface InspectorTrailingSectionProps {
  items: readonly ShortTrailingPage[];
  totalPages: number;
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
 * - Bounds and defaults from core `ContractBounds`.
 * - Reserve the longest summary and space for each chapter's outcome badge, so Check moves no row.
 */
export function InspectorTrailingSection({
  items,
  totalPages,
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
  const { jumpToSpreadPage, selectNode } = useStudioShallow((s) => ({
    jumpToSpreadPage: s.jumpToSpreadPage,
    selectNode: s.selectNode,
  }));

  if (items.length === 0 && !nudgePreview) {
    return <p className={styles.emptyHint}>{t('inspector.noTrailing')}</p>;
  }

  const isPreviewResult = nudgePreview?.dry_run === true;
  const resolvedCount = nudgePreview?.actions.filter((a) => a.resolved).length ?? 0;
  const noneResolved = isPreviewResult && resolvedCount === 0;

  // Only the book totals the run changed. The first fits on the line, and its tip adds the other.
  const totals = ([
    ['inspector.nudgePages', nudgePreview?.before_pages ?? 0, nudgePreview?.after_pages ?? 0],
    ['inspector.nudgeSheets', nudgePreview?.before_sheets ?? 0, nudgePreview?.after_sheets ?? 0],
  ] as const)
    .filter(([, before, after]) => before !== after)
    .map(([key, before, after]) => t(key, { before: formatNumber(before, 0), after: formatNumber(after, 0) }));

  const pages = formatNumber(totalPages, 0);
  const nudgeSummarySlot = (
    <div
      className={nudgePreview ? `${styles.nudgeResult} ${styles.nudgeResultShown}` : styles.nudgeResult}
      role="status"
      data-testid="nudge-preview-summary"
    >
      {items.length > 0 && (
        <div aria-hidden="true" className={styles.nudgeResultLine}>
          <span>
            <span className={styles.nudgeResultLabel} data-caption={t('inspector.nudgeDryRun')} />{' '}
            <span
              data-caption={shortPagesFixed(
                { before_short_trailing: items.length, after_short_trailing: items.length > 1 ? 1 : 0 }, i18n,
              )}
            />
          </span>
          <span data-caption={t('inspector.nudgePages', { before: pages, after: pages })} />
        </div>
      )}
      {nudgePreview && (
        <div className={styles.nudgeResultText}>
          <div className={styles.nudgeResultLine}>
            <span>
              <span className={styles.nudgeResultLabel}>
                {nudgePreview.dry_run ? t('inspector.nudgeDryRun') : t('inspector.nudgeApplied')}
              </span>{' '}
              {resolvedCount === 0 ? (
                <span className={styles.nudgeWarnNote}>{t('inspector.nudgeNoResolved')}</span>
              ) : (
                shortPagesFixed(nudgePreview, i18n)
              )}
            </span>
            {totals.length > 0 && (
              <span className={styles.nudgeTotals}>
                {totals.length > 1 ? <InspectorBrief text={totals[0]} tip={totals[1]} /> : totals[0]}
              </span>
            )}
          </div>
          {(nudgePreview.structured_warnings ?? []).map((w, idx) => (
            <span key={idx} className={styles.nudgeWarnNote}>
              {formatStructuredWarning(w, i18n)}
            </span>
          ))}
        </div>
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
  if (isPreviewResult) {
    for (const act of nudgePreview.actions) {
      actionByNode.set(act.node_id, act);
    }
  }

  const activeIndex =
    activeSpreadPage !== null ? items.findIndex((s) => s.page === activeSpreadPage) : -1;

  const isPreviewBusy = busyMode === 'preview';
  const isApplyBusy = busyMode === 'apply';
  const inputsReadOnly = busyMode !== null || held;
  const applyLabel = t('inspector.nudgeApply');
  const previewed = isPreviewResult && resolvedCount > 0;

  return (
    <>
      <div className={styles.nudgeBlock}>
        <div className={styles.fields2}>
          <QNumberInput
            label={t('inspector.maxLeading')}
            title={t('inspector.maxLeadingTip', {
              min: formatNumber(bounds.max_leading_delta_pt.min, 2),
              max: formatNumber(bounds.max_leading_delta_pt.max, 2),
              unit: t('unit.pt'),
            })}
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
            title={t('inspector.maxTrackingTip', {
              min: formatNumber(bounds.max_tracking_em.min, 3),
              max: formatNumber(bounds.max_tracking_em.max, 3),
              unit: t('unit.em'),
            })}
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
            tutorialTarget="inspector-nudge-preview"
            testId="inspector-nudge-preview"
            onClick={() => void onRunNudge(true)}
          >
            {t('inspector.nudgePreview')}
          </QButton>

          <QButton
            variant={noneResolved ? 'secondary' : 'primary'}
            size="xs"
            busy={isApplyBusy}
            reserveBusyWidth
            held={!isApplyBusy && (isPreviewBusy || held)}
            disabled={noneResolved}
            title={
              noneResolved
                ? t('inspector.nudgeNoResolved')
                : isPreviewBusy || held
                  ? holdTip
                  : t('inspector.nudgeApplyTip')
            }
            tutorialTarget={previewed ? 'inspector-nudge-apply-previewed' : undefined}
            testId={previewed ? 'inspector-nudge-apply-previewed' : 'inspector-nudge-apply'}
            onClick={() => void onRunNudge(false)}
          >
            <span className={styles.nudgeCaption}>
              <span>{previewed ? tp('inspector.nudgeApplyPreviewed', resolvedCount) : applyLabel}</span>
              <span aria-hidden="true" data-caption={applyLabel} />
              <span aria-hidden="true" data-caption={tp('inspector.nudgeApplyPreviewed', items.length)} />
            </span>
          </QButton>
        </div>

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
                isPreviewResult ? (
                  <QBadge
                    tone={action?.resolved ? 'ok' : 'warn'}
                    focusable={Boolean(action)}
                    title={wordedDelta}
                    testId={`trailing-outcome-${item.node_id}`}
                  >
                    {action?.resolved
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
                    data-tutorial-target={`trailing-page-${item.node_id}`}
                    data-testid={`trailing-page-${item.node_id}`}
                    data-q-tip={t('images.showInSpread')}
                    onClick={() => {
                      jumpToSpreadPage(item.page, item.node_id);
                      onPeek?.(
                        items.map((s) => ({ kind: 'spread', page: s.page, nodeId: s.node_id })),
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
                  {!isPreviewResult && (
                    <QBadge tone="warn" variant="plain">
                      <TriangleAlert size={14} />
                    </QBadge>
                  )}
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
                        items.map((s) => ({ kind: 'text', nodeId: s.node_id, page: s.page })),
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
