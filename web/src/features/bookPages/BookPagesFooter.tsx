import { useCallback } from 'react';
import { useI18n } from '@/i18n';
import { QBadge, QButton, QSeparator, usePhoneLayout } from '@/ui';
import { BookOpen } from '@/ui/icons';
import type { BookPagesBodyHandle, BookPagesFooterState } from './BookPagesBody';
import styles from './BookPages.module.css';

function formatDelta(n: number): string {
  return n > 0 ? `+${n}` : String(n);
}

export const INITIAL_BOOK_PAGES_FOOTER_STATE: BookPagesFooterState = {
  exact: false,
  pages: 0,
  sheets: 0,
  blanks: 0,
  deltaPages: 0,
  deltaSheets: 0,
  deltaBlanks: 0,
  canShowInSpread: false,
  pendingRemove: null,
};

/**
 * Reusable remove-first Escape + flush-then-close guard for Book Pages (`DA-10`).
 * Shared by desktop `BookPagesDialog` and phone sheets so close semantics stay identical.
 */
export function useBookPagesCloseGuard(
  bodyRef: React.RefObject<BookPagesBodyHandle | null>,
  pendingRemove: BookPagesFooterState['pendingRemove'],
  onDismiss: (opts?: { skipReturnToBookOptions?: boolean }) => void,
) {
  return useCallback(
    async (opts?: { skipReturnToBookOptions?: boolean }) => {
      if (pendingRemove) {
        bodyRef.current?.cancelRemove();
        return;
      }
      const ok = await bodyRef.current?.flushBeforeClose();
      if (ok === false) return;
      onDismiss(opts);
    },
    [bodyRef, pendingRemove, onDismiss],
  );
}

export interface BookPagesFooterProps {
  bodyRef: React.RefObject<BookPagesBodyHandle | null>;
  state: BookPagesFooterState;
  onRequestClose: (opts?: { skipReturnToBookOptions?: boolean }) => void | Promise<void>;
}

/**
 * Reusable Book Pages footer bar (`DA-10`) mounted by desktop `BookPagesDialog` and phone sheets.
 */
export function BookPagesFooter({ bodyRef, state, onRequestClose }: BookPagesFooterProps) {
  const { t, tp, formatNumber } = useI18n();
  const isPhone = usePhoneLayout();

  if (state.pendingRemove) {
    return (
      <div className={styles.removeConfirmBar} data-testid="book-pages-remove-confirm">
        <span className={styles.removeConfirmText}>
          {t('pageDesign.removeConfirm', { title: state.pendingRemove.name })}
        </span>
        <div className={styles.footerEndGroup}>
          <QButton
            variant="secondary"
            size="sm"
            onClick={() => bodyRef.current?.cancelRemove()}
          >
            {t('dialog.keepEditing')}
          </QButton>
          <QButton
            variant="danger"
            size="sm"
            testId="book-pages-confirm-remove-btn"
            onClick={() => void bodyRef.current?.confirmRemove()}
          >
            {t('common.remove')}
          </QButton>
        </div>
      </div>
    );
  }

  return (
    <div className={styles.dialogFooterSpread}>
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

      <div className={styles.footerEndGroup}>
        <QButton
          variant="ghost"
          size="sm"
          icon={<BookOpen size={14} />}
          ariaLabel={isPhone ? t('images.showInSpread') : undefined}
          disabled={!state.canShowInSpread}
          title={
            state.canShowInSpread
              ? t('pageDesign.showInSpreadTip')
              : t('pageDesign.showInSpreadOffTip')
          }
          testId="book-pages-show-in-spread"
          onClick={() => bodyRef.current?.showInSpread()}
        >
          {isPhone ? undefined : t('images.showInSpread')}
        </QButton>
        <QSeparator />
        <QButton
          variant="secondary"
          size="sm"
          testId="book-pages-close"
          onClick={() => void onRequestClose()}
        >
          {t('common.close')}
        </QButton>
      </div>
    </div>
  );
}
