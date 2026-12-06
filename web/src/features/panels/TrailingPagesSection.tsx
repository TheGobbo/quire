import { Eraser, FoldVertical, Play, SlidersHorizontal } from '@/ui/icons';
import { useRef } from 'react';
import { formatStructuredWarning } from '@/client/humanizeError';
import type { NudgeReport, ShortTrailingPage } from '@/client/types';
import { toStructuredList } from './inspectorWarnings';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { flushFocusedNumberInput, QBadge, QButton, QNumberInput } from '@/ui';

/** Which nudge request is in flight; it puts the busy state on the button that started it. */
export type NudgeBusyMode = 'preview' | 'apply' | 'apply-previewed' | null;

/** The leading and tracking a nudge proposed for a chapter, to seed its override editor. */
export interface OverrideSeed {
  leading_delta_pt: number;
  tracking_em: number;
}

/**
 * Craft Inspector "Trailing" tab: the nudge limits and actions, the last nudge report, and the
 * chapters whose final page runs short.
 */
export function TrailingPagesSection({
  shortTrailing,
  isCompiled,
  isCompiling,
  overrideCount,
  maxLeadingDelta,
  maxTrackingEm,
  nudgeBusyMode,
  nudgePreview,
  canNudge,
  onMaxLeadingDeltaChange,
  onMaxTrackingEmChange,
  onNudge,
  onClearOverrides,
  onTuneChapter,
}: {
  shortTrailing: ShortTrailingPage[];
  isCompiled: boolean;
  isCompiling: boolean;
  overrideCount: number;
  maxLeadingDelta: number;
  maxTrackingEm: number;
  nudgeBusyMode: NudgeBusyMode;
  /** The last nudge report while it still describes the book on screen. */
  nudgePreview: NudgeReport | null;
  canNudge: boolean;
  onMaxLeadingDeltaChange: (value: number) => void;
  onMaxTrackingEmChange: (value: number) => void;
  /** Runs a nudge with the limits as committed when it is called. */
  onNudge: (dryRun: boolean, mode?: Exclude<NudgeBusyMode, null>) => void;
  onClearOverrides: () => void;
  /** Opens the chapter in the Overrides tab, seeded with a proposed nudge when given. */
  onTuneChapter: (nodeId: number, seed?: OverrideSeed) => void;
}) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const { compileActiveVolume, selectNode, setActiveSpreadPage, switchCanvasView } =
    useStudioShallow((s) => ({
      compileActiveVolume: s.compileActiveVolume,
      selectNode: s.selectNode,
      setActiveSpreadPage: s.setActiveSpreadPage,
      switchCanvasView: s.switchCanvasView,
    }));

  const limitsRef = useRef<HTMLDivElement>(null);
  /** Commits a limit still being typed, then runs the nudge on the limits now in the fields. */
  const nudgeWithTypedLimits = (dryRun: boolean) => {
    flushFocusedNumberInput(limitsRef.current);
    onNudge(dryRun);
  };

  const nudgeBusy = nudgeBusyMode !== null;
  const nudgeResolvedCount = nudgePreview
    ? nudgePreview.actions.filter((a) => a.resolved).length
    : 0;
  const nudgeWarnings = toStructuredList(
    nudgePreview?.structured_warnings,
    nudgePreview?.warnings,
  );
  const showDirectPreviewApply = Boolean(nudgePreview?.dry_run && nudgeResolvedCount > 0);
  const dryRunZeroResolved = Boolean(nudgePreview?.dry_run && nudgeResolvedCount === 0);

  return (
    <>
      <div ref={limitsRef} className={styles.formRow}>
        <QNumberInput
          label={t('inspector.maxLeading')}
          value={maxLeadingDelta}
          min={0.05}
          max={1.2}
          step={0.05}
          onChange={onMaxLeadingDeltaChange}
        />
        <QNumberInput
          label={t('inspector.maxTracking')}
          value={maxTrackingEm}
          min={0}
          max={0.025}
          step={0.005}
          onChange={onMaxTrackingEmChange}
        />
        <QButton
          variant="secondary"
          size="xs"
          busy={nudgeBusyMode === 'preview'}
          disabled={!canNudge}
          title={t('inspector.nudgePreviewTip')}
          icon={<FoldVertical size={13} />}
          testId="inspector-nudge-preview"
          onClick={() => nudgeWithTypedLimits(true)}
        >
          {t('inspector.nudgePreview')}
        </QButton>
        {!showDirectPreviewApply && (
          <QButton
            variant={dryRunZeroResolved ? 'secondary' : 'primary'}
            size="xs"
            busy={nudgeBusyMode === 'apply'}
            disabled={!canNudge || dryRunZeroResolved}
            title={t('inspector.nudgeApplyTip')}
            testId="inspector-nudge-apply"
            onClick={() => nudgeWithTypedLimits(false)}
          >
            {t('inspector.nudgeApply')}
          </QButton>
        )}
        {overrideCount > 0 && (
          <QButton
            variant="ghost"
            size="xs"
            disabled={isCompiling || nudgeBusy}
            icon={<Eraser size={13} />}
            testId="inspector-clear-overrides"
            onClick={onClearOverrides}
          >
            {t('inspector.clearOverrides')} ({overrideCount})
          </QButton>
        )}
      </div>

      {nudgePreview && (
        <div className={styles.nudgeCard} data-testid="nudge-preview-summary">
          <div className={styles.nudgeCardHeader}>
            <span>
              <strong>
                {nudgePreview.dry_run
                  ? t('inspector.nudgeDryRun')
                  : t('inspector.nudgeApplied')}
              </strong>{' '}
              {t('inspector.nudgeSummary', {
                beforePages: nudgePreview.before_pages,
                afterPages: nudgePreview.after_pages,
                beforeShort: nudgePreview.before_short_trailing,
                afterShort: nudgePreview.after_short_trailing,
                beforeSheets: nudgePreview.before_sheets,
                afterSheets: nudgePreview.after_sheets,
              })}
            </span>
            <div className={styles.nudgeCardActions}>
              <QBadge tone={nudgeResolvedCount > 0 ? 'ok' : 'neutral'}>
                {t('inspector.nudgeResolved', { count: nudgeResolvedCount })}
              </QBadge>
              {nudgePreview.dry_run && nudgeResolvedCount > 0 && (
                <QButton
                  variant="primary"
                  size="xs"
                  busy={nudgeBusyMode === 'apply-previewed'}
                  disabled={!canNudge}
                  testId="inspector-nudge-apply-previewed"
                  onClick={() => onNudge(false, 'apply-previewed')}
                >
                  {t('inspector.nudgeApplyPreviewed', { count: nudgeResolvedCount })}
                </QButton>
              )}
            </div>
          </div>

          {nudgePreview.dry_run && nudgeResolvedCount === 0 && nudgeWarnings.length === 0 && (
            <div className={styles.nudgeNote} data-testid="nudge-no-resolved-hint">
              {t('inspector.nudgeNoResolved')}
            </div>
          )}

          {nudgeWarnings.length > 0 && (
            <div className={styles.nudgeWarnings} data-testid="nudge-preview-warnings">
              {nudgeWarnings.map((warn, idx) => (
                <div key={idx}>{formatStructuredWarning(warn, i18n)}</div>
              ))}
            </div>
          )}

          {nudgePreview.actions.length > 0 && (
            <div className={styles.nudgeActionList} data-testid="nudge-action-list">
              {nudgePreview.actions.map((act) => {
                const deltas: string[] = [];
                if (Math.abs(act.leading_delta_pt) > 1e-6) {
                  const sign = act.leading_delta_pt > 0 ? '+' : '';
                  deltas.push(
                    t('inspector.overrideLeadingVal', {
                      delta: `${sign}${formatNumber(act.leading_delta_pt, 2, 2)}`,
                    }),
                  );
                }
                if (Math.abs(act.tracking_em) > 1e-6) {
                  const sign = act.tracking_em > 0 ? '+' : '';
                  deltas.push(
                    t('inspector.overrideTrackingVal', {
                      delta: `${sign}${formatNumber(act.tracking_em, 3, 3)}`,
                    }),
                  );
                }
                return (
                  <div
                    key={act.node_id}
                    className={styles.nudgeActionRow}
                    data-testid={`nudge-action-${act.node_id}`}
                  >
                    <span className={styles.nudgeActionMain}>
                      <QBadge tone={act.resolved ? 'ok' : 'neutral'}>
                        {act.resolved
                          ? t('inspector.nudgeActionResolved')
                          : t('inspector.nudgeActionUnresolved')}
                      </QBadge>
                      <strong>{act.title}</strong>
                      {deltas.length > 0 && (
                        <span className={styles.nudgeActionDeltas}>
                          · {deltas.join(' · ')}
                        </span>
                      )}
                    </span>
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<SlidersHorizontal size={12} />}
                      testId={`nudge-action-tune-${act.node_id}`}
                      onClick={() =>
                        onTuneChapter(act.node_id, {
                          leading_delta_pt: act.leading_delta_pt,
                          tracking_em: act.tracking_em,
                        })
                      }
                    >
                      {t('inspector.overrideTune')}
                    </QButton>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}

      {!isCompiled ? (
        <div className={styles.diagRow}>
          <span style={{ color: 'var(--q-ink-muted)' }}>{t('inspector.notCompiled')}</span>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Play size={12} />}
            onClick={() => void compileActiveVolume()}
          >
            {t('typeset.compileBook')}
          </QButton>
        </div>
      ) : shortTrailing.length === 0 ? (
        <div style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
          {t('inspector.noTrailing')}
        </div>
      ) : (
        shortTrailing.map((item) => (
          <div key={`${item.node_id}-${item.page}`} className={styles.diagRow}>
            <span>
              <strong>{item.title}</strong>:{' '}
              {tp('inspector.trailingLines', item.trailing_lines, {
                lines: item.trailing_lines,
                page: item.page,
              })}{' '}
              {t('inspector.trailingFill', { pct: formatNumber(item.trailing_fill_ratio * 100, 0) })}
            </span>
            <div className={styles.ribbonRow}>
              <QButton
                variant="ghost"
                size="xs"
                icon={<SlidersHorizontal size={12} />}
                testId={`trailing-tune-${item.node_id}`}
                onClick={() => onTuneChapter(item.node_id)}
              >
                {t('inspector.overrideTune')}
              </QButton>
              <QButton
                variant="ghost"
                size="xs"
                onClick={() => {
                  setActiveSpreadPage(item.page);
                  switchCanvasView('spread');
                }}
              >
                {t('canvas.pageNum', { page: item.page })}
              </QButton>
              <QButton
                variant="secondary"
                size="xs"
                onClick={() => void selectNode(item.node_id, true)}
              >
                {t('inspector.editText')}
              </QButton>
            </div>
          </div>
        ))
      )}
    </>
  );
}
