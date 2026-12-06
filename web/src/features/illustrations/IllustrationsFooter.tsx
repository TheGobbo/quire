import { useCallback } from 'react';
import { useI18n } from '@/i18n';
import { QButton, QSeparator, usePhoneLayout } from '@/ui';
import { BookOpen, FileText, RotateCcw, TriangleAlert } from '@/ui/icons';
import type { IllustrationsBodyHandle, IllustrationsFooterState } from './IllustrationsBody';
import styles from './Illustrations.module.css';

export const INITIAL_ILLUSTRATIONS_FOOTER_STATE: IllustrationsFooterState = {
  lowDpiCount: 0,
  selectedAssetId: null,
  canShowInBook: false,
  isModified: false,
  busy: false,
};

/**
 * Reusable flush-then-close + busy guard for Illustrations (`DA-10`).
 * Shared by desktop `IllustrationsDialog` and phone sheets so close semantics stay identical.
 */
export function useIllustrationsCloseGuard(
  bodyRef: React.RefObject<IllustrationsBodyHandle | null>,
  busy: boolean,
  onDismiss: () => void,
) {
  return useCallback(async () => {
    if (busy) return;
    const ok = await bodyRef.current?.flushBeforeClose();
    if (ok === false) return;
    onDismiss();
  }, [bodyRef, busy, onDismiss]);
}

export interface IllustrationsFooterProps {
  bodyRef: React.RefObject<IllustrationsBodyHandle | null>;
  state: IllustrationsFooterState;
  busyLabel: string | null;
  onRequestClose: () => void | Promise<void>;
}

/**
 * Reusable Illustrations footer bar (`DA-10`) mounted by desktop `IllustrationsDialog` and phone sheets.
 */
export function IllustrationsFooter({
  bodyRef,
  state,
  busyLabel,
  onRequestClose,
}: IllustrationsFooterProps) {
  const { t, tp, formatNumber } = useI18n();
  const isPhone = usePhoneLayout();
  const lowDpiLabel = state.lowDpiCount > 0 ? tp('images.lowDpiCount', state.lowDpiCount) : '';

  return (
    <div className={styles.dialogFooterSpread}>
      <div className={styles.footerStartGroup}>
        {state.lowDpiCount > 0 && (
          <button
            type="button"
            className={styles.statusWarnLink}
            aria-label={lowDpiLabel}
            data-q-tip={t('images.nextLowTip')}
            data-testid="images-next-low-dpi"
            onClick={() => bodyRef.current?.selectNextLowDpi()}
          >
            {isPhone ? (
              <>
                <TriangleAlert size={13} aria-hidden="true" />
                <span>{formatNumber(state.lowDpiCount, 0)}</span>
              </>
            ) : (
              lowDpiLabel
            )}
          </button>
        )}
      </div>
      <div className={styles.footerEndGroup}>
        <QButton
          variant="ghost"
          size="sm"
          icon={<FileText size={14} />}
          ariaLabel={isPhone ? t('images.showInText') : undefined}
          disabled={!state.canShowInBook}
          title={state.canShowInBook ? t('images.showInTextTip') : t('images.unusedTip')}
          testId="image-show-in-text"
          onClick={() => bodyRef.current?.showInView('edit')}
        >
          {isPhone ? undefined : t('images.showInText')}
        </QButton>
        <QButton
          variant="ghost"
          size="sm"
          icon={<BookOpen size={14} />}
          ariaLabel={isPhone ? t('images.showInSpread') : undefined}
          disabled={!state.canShowInBook}
          title={state.canShowInBook ? t('images.showInSpreadTip') : t('images.unusedTip')}
          testId="image-show-in-spread"
          onClick={() => bodyRef.current?.showInView('spread')}
        >
          {isPhone ? undefined : t('images.showInSpread')}
        </QButton>
        <QSeparator />
        <QButton
          variant="ghost"
          size="sm"
          icon={<RotateCcw size={14} />}
          ariaLabel={isPhone ? t('images.resetImage') : undefined}
          disabled={!state.isModified}
          held={state.busy}
          title={state.busy && busyLabel ? busyLabel : t('images.resetImageTip')}
          testId="image-reset-defaults"
          onClick={() => void bodyRef.current?.resetSelected()}
        >
          {isPhone ? undefined : t('images.resetImage')}
        </QButton>
        <QButton
          variant="secondary"
          size="sm"
          held={state.busy}
          title={state.busy && busyLabel ? busyLabel : undefined}
          testId="images-close"
          onClick={() => void onRequestClose()}
        >
          {t('common.close')}
        </QButton>
      </div>
    </div>
  );
}
