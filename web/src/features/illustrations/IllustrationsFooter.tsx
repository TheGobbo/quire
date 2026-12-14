import { useI18n } from '@/i18n';
import { QButton, QSeparator, usePhoneLayout } from '@/ui';
import { BookOpen, FileText, RotateCcw, TriangleAlert } from '@/ui/icons';
import styles from './Illustrations.module.css';

export interface IllustrationsFooterStartProps {
  lowDpiCount: number;
  onNextLowDpi: () => void;
}

/** Low-resolution count; selects the next image below the recommended resolution. */
export function IllustrationsFooterStart({ lowDpiCount, onNextLowDpi }: IllustrationsFooterStartProps) {
  const { t, tp, formatNumber } = useI18n();
  const isPhone = usePhoneLayout();
  if (lowDpiCount === 0) return null;
  const label = tp('images.lowDpiCount', lowDpiCount);
  return (
    <button
      type="button"
      className={styles.statusWarnLink}
      aria-label={label}
      data-q-tip={t('images.nextLowTip')}
      data-testid="images-next-low-dpi"
      onClick={onNextLowDpi}
    >
      {isPhone ? (
        <>
          <TriangleAlert size={13} aria-hidden="true" />
          <span>{formatNumber(lowDpiCount, 0)}</span>
        </>
      ) : (
        label
      )}
    </button>
  );
}

export interface IllustrationsFooterEndProps {
  canShowInBook: boolean;
  isModified: boolean;
  /** A structural edit or Replace All batch is running: Reset and Close wait for it. */
  busy: boolean;
  busyLabel: string | null;
  onShowInView: (view: 'edit' | 'spread') => void;
  onReset: () => void;
  onClose: () => void;
}

/** Show in text, Show in spread, Reset image, and Close (icon-only labels on phone). */
export function IllustrationsFooterEnd({
  canShowInBook,
  isModified,
  busy,
  busyLabel,
  onShowInView,
  onReset,
  onClose,
}: IllustrationsFooterEndProps) {
  const { t } = useI18n();
  const isPhone = usePhoneLayout();
  return (
    <>
      <QButton
        variant="ghost"
        size="sm"
        icon={<FileText size={14} />}
        ariaLabel={isPhone ? t('images.showInText') : undefined}
        disabled={!canShowInBook}
        title={canShowInBook ? t('images.showInTextTip') : t('images.unusedTip')}
        testId="image-show-in-text"
        onClick={() => onShowInView('edit')}
      >
        {isPhone ? undefined : t('images.showInText')}
      </QButton>
      <QButton
        variant="ghost"
        size="sm"
        icon={<BookOpen size={14} />}
        ariaLabel={isPhone ? t('images.showInSpread') : undefined}
        disabled={!canShowInBook}
        title={canShowInBook ? t('images.showInSpreadTip') : t('images.unusedTip')}
        testId="image-show-in-spread"
        onClick={() => onShowInView('spread')}
      >
        {isPhone ? undefined : t('images.showInSpread')}
      </QButton>
      <QSeparator />
      <QButton
        variant="ghost"
        size="sm"
        icon={<RotateCcw size={14} />}
        ariaLabel={isPhone ? t('images.resetImage') : undefined}
        disabled={!isModified}
        held={busy}
        title={busy && busyLabel ? busyLabel : t('images.resetImageTip')}
        testId="image-reset-defaults"
        onClick={onReset}
      >
        {isPhone ? undefined : t('images.resetImage')}
      </QButton>
      <QButton
        variant="secondary"
        size="sm"
        held={busy}
        dialogDismiss
        title={busy && busyLabel ? busyLabel : undefined}
        testId="images-close"
        onClick={onClose}
      >
        {t('common.close')}
      </QButton>
    </>
  );
}
