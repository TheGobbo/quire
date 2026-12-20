import { type ComponentType, type ReactNode, type Ref, useEffect, useMemo, useState } from 'react';
import { useI18n, type MessageKey } from '@/i18n';
import { ruleAwaitsText } from '@/state/store/helpers';
import { type StudioStore, useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QButton, QPendingSpinner, QWindowedList, type QWindowedListHandle } from '@/ui';
import { ChevronRight, type IconProps, Quote, RefreshCw, Replace, Scissors, X } from '@/ui/icons';
import { EditScope } from './EditScope';
import { proofingTool, type ProofingTool } from './proofingTools';
import styles from './EditReview.module.css';

interface ProofingChrome {
  icon: ComponentType<IconProps>;
  /** Test id of the panel root (desktop column) or sheet (phone). */
  dialogTestId: string;
  rescanTestId: string;
  /** Ribbon button that opens the tool; focus returns there on close. */
  ribbonTestId: string;
  /** Phone sheet title while the Rules sub-view is open; the tool title when absent. */
  rulesTitleKey?: MessageKey;
  /** Rescan stays disabled until the tool has something to scan. */
  canRescan?: (s: StudioStore) => boolean;
  /** Escape hands the query back to Quick Find, which takes focus itself. */
  escapeReturnsToQuickFind?: boolean;
}

/** Per-tool header and focus details, loaded with the Review panel rather than the Studio. */
export const PROOFING_CHROME: Record<ProofingTool, ProofingChrome> = {
  smart: {
    icon: Quote,
    dialogTestId: 'smart-typography-dialog',
    rescanTestId: 'btn-smart-dry-run',
    ribbonTestId: 'ribbon-smart-typography',
    rulesTitleKey: 'edit.rulesHeading',
  },
  find: {
    icon: Replace,
    dialogTestId: 'find-replace-dialog',
    rescanTestId: 'btn-replace-dry-run',
    ribbonTestId: 'ribbon-find-replace',
    canRescan: (s) => Boolean(s.editTool.findQuery),
    escapeReturnsToQuickFind: true,
  },
  chapters: {
    icon: Scissors,
    dialogTestId: 'split-chapters-panel',
    rescanTestId: 'btn-split-chapters-rescan',
    ribbonTestId: 'ribbon-split-chapters',
    rulesTitleKey: 'edit.rulesHeading',
    canRescan: (s) => !ruleAwaitsText(s.splitTool.rule),
  },
};

const ALWAYS = () => true;

/** Header Rescan button shared by the desktop column header and the phone sheet header. */
export function ProofingRescanButton({
  tool,
  pending,
  iconSize,
  onRescan,
}: {
  tool: ProofingTool;
  pending: boolean;
  iconSize: number;
  onRescan: () => void;
}) {
  const { t } = useI18n();
  const canRescan = useStudioSelector(PROOFING_CHROME[tool].canRescan ?? ALWAYS);
  return (
    <QButton
      variant="ghost"
      size="xs"
      disabled={!canRescan}
      icon={
        <QPendingSpinner
          pending={pending}
          variant="compact"
          label={t('common.loading')}
          fallback={<RefreshCw size={iconSize} />}
        />
      }
      ariaLabel={t('edit.dryRun')}
      title={t('edit.dryRun')}
      testId={PROOFING_CHROME[tool].rescanTestId}
      onClick={onRescan}
    />
  );
}

interface ProofingReviewFrameProps {
  tool: ProofingTool;
  onClose: () => void;
  phoneMode: boolean;
  rulesView: boolean;
  onOpenRules?: () => void;
  onScanPendingChange?: (pending: boolean) => void;
  /** A rescan of results already on screen: the header Rescan button spins. */
  refreshing: boolean;
  onRescan: () => void;
  /** First-use line under the header. */
  intro?: ReactNode;
  /** Status beside the scope control. */
  scopeNote?: ReactNode;
  /** The tool's rules pane, shown in place of the list in the phone Rules sub-view. */
  rules: ReactNode;
  /** Phone Rule Line text that drills into the Rules sub-view. */
  rulesSummary: string;
  /** Footer action beside Close. */
  primaryAction: ReactNode;
  /** Totals and list, hidden while the phone Rules sub-view is open. */
  children: ReactNode;
}

/**
 * Shared proofing review frame (`DA-10`): desktop header with Rescan and Close, scope control,
 * phone Rule Line drill-in, and the pinned Close footer. Tool bodies fill the list area and the
 * primary action. The phone sheet header and peek plumbing live in `EditReviewPanel`.
 */
export function ProofingReviewFrame({
  tool,
  onClose,
  phoneMode,
  rulesView,
  onOpenRules,
  onScanPendingChange,
  refreshing,
  onRescan,
  intro,
  scopeNote,
  rules,
  rulesSummary,
  primaryAction,
  children,
}: ProofingReviewFrameProps) {
  const { t } = useI18n();
  const chrome = PROOFING_CHROME[tool];
  const Icon = chrome.icon;
  const title = t(proofingTool(tool).titleKey);

  useEffect(() => {
    onScanPendingChange?.(refreshing);
  }, [refreshing, onScanPendingChange]);

  return (
    <div
      className={`${styles.reviewBody} ${phoneMode ? styles.reviewBodyPhone : ''}`}
      data-testid={phoneMode ? undefined : chrome.dialogTestId}
    >
      {!phoneMode && (
        <div className={styles.reviewHeader} data-q-slot="pane-header">
          <div className={styles.reviewHeaderTitle}>
            <Icon size={16} aria-hidden="true" />
            <h2 className={styles.reviewTitle}>{title}</h2>
          </div>
          <div className={styles.reviewHeaderActions}>
            <ProofingRescanButton tool={tool} pending={refreshing} iconSize={12} onRescan={onRescan} />
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={14} />}
              ariaLabel={t('common.colonPair', { a: t('common.close'), b: title })}
              title={t('common.close')}
              testId="btn-edit-review-close"
              onClick={onClose}
            />
          </div>
        </div>
      )}

      {intro}
      <div className={styles.scopeRow}>
        <EditScope />
        {scopeNote}
      </div>
      {phoneMode && rulesView ? (
        <div className={styles.reviewRulesHost}>{rules}</div>
      ) : (
        <>
          {phoneMode && (
            <button
              type="button"
              className={styles.reviewRuleLineBtn}
              data-testid="btn-edit-open-rules"
              onClick={onOpenRules}
            >
              <span className={styles.reviewRuleSummary} title={rulesSummary}>
                {rulesSummary}
              </span>
              <ChevronRight size={15} aria-hidden="true" />
            </button>
          )}
          {children}
        </>
      )}

      <div
        className={`${styles.reviewFooter} ${phoneMode ? styles.reviewFooterPhone : ''}`}
        data-q-dialog-footer={phoneMode ? '' : undefined}
        data-q-toast-float={phoneMode ? undefined : ''}
      >
        <QButton variant="secondary" size="sm" dialogDismiss onClick={onClose}>
          {t('common.close')}
        </QButton>
        {primaryAction}
      </div>
    </div>
  );
}

/** Totals-row button that jumps to the first unsaved text draft (phone: then peeks). */
export function ProofingDraftsNote({ peek }: { peek: (jump: () => void) => void }) {
  const { tp } = useI18n();
  const { textDraftCount, jumpToTextDraft } = useStudioShallow((s) => ({
    textDraftCount: Object.keys(s.textDrafts).length,
    jumpToTextDraft: s.jumpToTextDraft,
  }));
  if (textDraftCount === 0) return null;
  return (
    <QButton
      variant="ghost"
      size="xs"
      className={styles.reviewDraftsBtn}
      testId="edit-panel-drafts-note"
      onClick={() => peek(jumpToTextDraft)}
    >
      {tp('edit.unsavedDraftsShort', textDraftCount)}
    </QButton>
  );
}

interface ProofingReviewListProps<T> {
  listRef: Ref<QWindowedListHandle>;
  rows: readonly T[];
  rowHeight: number;
  getRowHeight?: (row: T) => number;
  itemKey: (row: T) => string;
  renderRow: (row: T) => ReactNode;
  role: 'tree' | 'list';
  ariaLabel: string;
  testId: string;
  /** Shown in place of the list while it has no rows. */
  empty: ReactNode;
  /** Group rows stick to the top while the reader scrolls through their children. */
  isGroupRow?: (row: T) => boolean;
  renderStickyGroup?: (row: T) => ReactNode;
}

/** Windowed review list with an empty state and an optional sticky group header. */
export function ProofingReviewList<T>({
  listRef,
  rows,
  rowHeight,
  getRowHeight,
  itemKey,
  renderRow,
  role,
  ariaLabel,
  testId,
  empty,
  isGroupRow,
  renderStickyGroup,
}: ProofingReviewListProps<T>) {
  const [visibleFirst, setVisibleFirst] = useState(0);

  // Sticky group header when scrolled inside an expanded group.
  const stickyGroup = useMemo(() => {
    if (!isGroupRow || visibleFirst <= 0 || rows.length === 0) return null;
    const firstRow = rows[Math.min(visibleFirst, rows.length - 1)];
    if (!firstRow || isGroupRow(firstRow)) return null;
    for (let i = Math.min(visibleFirst, rows.length - 1); i >= 0; i--) {
      if (isGroupRow(rows[i])) return rows[i];
    }
    return null;
  }, [rows, visibleFirst, isGroupRow]);

  return (
    <div className={styles.reviewListHost}>
      {stickyGroup && renderStickyGroup && (
        <div className={styles.reviewStickyHead}>{renderStickyGroup(stickyGroup)}</div>
      )}

      {rows.length === 0 ? (
        <div className={styles.reviewEmpty}>{empty}</div>
      ) : (
        <QWindowedList
          listRef={listRef}
          items={rows}
          rowHeight={rowHeight}
          getRowHeight={getRowHeight}
          overscan={4}
          role={role}
          ariaLabel={ariaLabel}
          className={styles.reviewTree}
          testId={testId}
          itemKey={itemKey}
          onVisibleRangeChange={({ first }) => setVisibleFirst(first)}
          renderItem={renderRow}
        />
      )}
    </div>
  );
}
