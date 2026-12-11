import type { ImpositionPatch, ImpositionSpec, ImpositionSummary } from '@/client/types';
import { useI18n } from '@/i18n';
import { QSwitch } from '@/ui';
import styles from '@/ui/options/options.module.css';

export type MarkSwitch = 'fold' | 'trim' | 'collation';

export interface MarkSwitchesProps {
  /** `ribbon`: the three switches alone; `form`: each in its own cell, trim with its note. */
  variant: 'ribbon' | 'form';
  /** Undefined on the ribbon while no book is open. */
  imp: ImpositionSpec | undefined;
  /** The engine's summary for `imp`: it says when trim marks have no room to print. */
  summary: ImpositionSummary | null | undefined;
  disabled?: boolean;
  onPatch: (patch: ImpositionPatch) => void;
  /** Called before every patch (the dialog brings its preview forward). */
  onEdit?: (mark: MarkSwitch) => void;
  /** Extra attributes for a `form` cell (the dialog's figure links). */
  cellProps?: (mark: MarkSwitch) => Record<`data-${string}`, string | undefined>;
}

/**
 * Fold, trim and collation mark switches. The ribbon and Impose & Sewing Options show the same
 * switches; the dialog's copies carry a `-dialog` test id because the ribbon stays mounted behind
 * the modal.
 */
export function MarkSwitches({ variant, imp, summary, disabled = false, onPatch, onEdit, cellProps }: MarkSwitchesProps) {
  const { t, formatNumber } = useI18n();
  const form = variant === 'form';
  const id = (base: string) => (form ? `${base}-dialog` : base);
  const set = (mark: MarkSwitch, patch: ImpositionPatch) => {
    onEdit?.(mark);
    onPatch(patch);
  };

  // Engine-computed trim clearance rule, so the switch says why nothing prints.
  const trimSuppressed = Boolean(imp?.trim_marks && summary?.trim_suppressed);
  const trimWhy =
    trimSuppressed && summary
      ? t('impose.trimSuppressed', {
          gap: formatNumber(summary.trim_clearance_mm, 1, 1),
          min: formatNumber(summary.trim_min_margin_mm, 1, 1),
        })
      : null;

  const fold = (
    <QSwitch
      label={t('impose.foldMarks')}
      title={t('tip.foldMarks')}
      checked={imp?.fold_marks ?? false}
      disabled={disabled}
      testId={id('switch-fold-marks')}
      onChange={(fold_marks) => set('fold', { fold_marks })}
    />
  );
  const trim = (
    <QSwitch
      label={t('impose.trimMarks')}
      title={trimWhy ?? t('tip.trimMarks')}
      checked={imp?.trim_marks ?? false}
      disabled={disabled}
      warn={trimSuppressed}
      testId={id('switch-trim-marks')}
      onChange={(trim_marks) => set('trim', { trim_marks })}
    />
  );
  const collation = (
    <QSwitch
      label={t('impose.collationMarks')}
      title={t('tip.collationMarks')}
      checked={imp?.collation_marks ?? true}
      disabled={disabled}
      testId={id('switch-collation-marks')}
      onChange={(collation_marks) => set('collation', { collation_marks })}
    />
  );

  if (!form) {
    return (
      <>
        {fold}
        {trim}
        {collation}
      </>
    );
  }

  return (
    <>
      <div className={styles.markCell} {...cellProps?.('fold')}>
        {fold}
      </div>
      <div className={styles.markCell} {...cellProps?.('trim')}>
        {trim}
        {trimWhy && (
          <span className={styles.bookOptNote} role="note" data-testid="trim-marks-suppressed-note" data-q-tip={trimWhy}>
            {t('impose.trimSuppressedShort')}
          </span>
        )}
      </div>
      <div className={styles.markCell} {...cellProps?.('collation')}>
        {collation}
      </div>
    </>
  );
}
