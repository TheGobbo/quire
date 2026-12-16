import { useI18n } from '@/i18n';
import { QBadge, QButton, QSeparator, usePhoneLayout } from '@/ui';
import { BookOpen } from '@/ui/icons';
import styles from './BookPages.module.css';

function formatDelta(n: number): string {
  return n > 0 ? `+${n}` : String(n);
}

export interface BookPagesFooterState {
  exact: boolean;
  pages: number;
  sheets: number;
  blanks: number;
  deltaPages: number;
  deltaSheets: number;
  deltaBlanks: number;
  spreadPage: number | 'inactive' | 'estimated';
  pendingRemove: { id: string; name: string } | null;
}

export function BookPagesFooterStart({ state }: { state: BookPagesFooterState }) {
  const { t, tp, formatNumber } = useI18n();

  if (state.pendingRemove) {
    return (
      <span className={styles.removeConfirmText} data-testid="book-pages-remove-confirm">
        {t('pageDesign.removeConfirm', { title: state.pendingRemove.name })}
      </span>
    );
  }

  return (
    <div
      className={styles.metricsGroup}
      tabIndex={0}
      data-q-tip={t('pageDesign.metricsTip')}
      data-testid="book-pages-footer-metrics"
    >
      <span className={`${styles.metricCell} q-mono`}>
        {state.exact
          ? t('status.pages', { pages: formatNumber(state.pages, 0) })
          : t('status.pagesEst', { pages: formatNumber(state.pages, 0) })}
        <span
          className={styles.deltaSlot}
          style={{ visibility: state.deltaPages !== 0 ? 'visible' : 'hidden' }}
        >
          <QBadge tone="neutral">{formatDelta(state.deltaPages)}</QBadge>
        </span>
      </span>
      <span className={`${styles.metricCell} q-mono`}>
        {tp('status.sheets', state.sheets)}
        <span
          className={styles.deltaSlot}
          style={{ visibility: state.deltaSheets !== 0 ? 'visible' : 'hidden' }}
        >
          <QBadge tone="neutral">{formatDelta(state.deltaSheets)}</QBadge>
        </span>
      </span>
      <span className={`${styles.metricCell} q-mono`}>
        {state.exact
          ? tp('status.blanks', state.blanks)
          : tp('status.blanksEst', state.blanks)}
        <span
          className={styles.deltaSlot}
          style={{ visibility: state.deltaBlanks !== 0 ? 'visible' : 'hidden' }}
        >
          <QBadge tone="neutral">{formatDelta(state.deltaBlanks)}</QBadge>
        </span>
      </span>
    </div>
  );
}

export function BookPagesFooterEnd({
  state,
  onShowInSpread,
  onCancelRemove,
  onConfirmRemove,
  onRequestClose,
}: {
  state: BookPagesFooterState;
  onShowInSpread: () => void;
  onCancelRemove: () => void;
  onConfirmRemove: () => void;
  onRequestClose: () => void;
}) {
  const { t } = useI18n();
  const isPhone = usePhoneLayout();

  if (state.pendingRemove) {
    return (
      <>
        <QButton variant="secondary" size="sm" onClick={onCancelRemove}>
          {t('dialog.keepEditing')}
        </QButton>
        <QButton
          variant="danger"
          size="sm"
          testId="book-pages-confirm-remove-btn"
          onClick={onConfirmRemove}
        >
          {t('common.remove')}
        </QButton>
      </>
    );
  }

  return (
    <>
      <QButton
        variant="ghost"
        size="sm"
        icon={<BookOpen size={14} />}
        ariaLabel={isPhone ? t('images.showInSpread') : undefined}
        disabled={typeof state.spreadPage !== 'number'}
        title={
          state.spreadPage === 'inactive'
            ? t('pageDesign.showInSpreadOffTip')
            : state.spreadPage === 'estimated'
              ? t('bookOpt.previewEstimatedTip')
              : t('pageDesign.showInSpreadTip')
        }
        testId="book-pages-show-in-spread"
        onClick={onShowInSpread}
      >
        {isPhone ? undefined : t('images.showInSpread')}
      </QButton>
      <QSeparator />
      <QButton
        variant="secondary"
        size="sm"
        dialogDismiss
        testId="book-pages-close"
        onClick={onRequestClose}
      >
        {t('common.close')}
      </QButton>
    </>
  );
}
