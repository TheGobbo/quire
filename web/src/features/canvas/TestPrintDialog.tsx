import { Printer } from '@/ui/icons';
import { useMemo, useState } from 'react';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { selectTextDraftCount } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, QSectionHeading, QSegmentedControl } from '@/ui';
import styles from './SpreadView.module.css';

/**
 * Test Print: downloads one page, alone or on its imposed sheet, to check paper and printer
 * before the whole book. `visiblePages` are the pages on screen; the first is the default pick.
 */
export function TestPrintDialog({
  open,
  onOpenChange,
  visiblePages,
  blankPages,
  nodeId,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  visiblePages: number[];
  blankPages?: number[];
  nodeId?: number;
}) {
  const { t, tp } = useI18n();
  const { downloadTestPrint, volumeSettings, textDraftCount } = useStudioShallow((s) => ({
    downloadTestPrint: s.downloadTestPrint,
    volumeSettings: s.volumeSettings,
    textDraftCount: selectTextDraftCount(s),
  }));
  const choices = visiblePages.length > 0 ? visiblePages : [1];
  const blankSet = useMemo(() => new Set(blankPages ?? []), [blankPages]);
  const [selectedPage, setSelectedPage] = useState<number | null>(null);
  const activePage =
    selectedPage !== null && choices.includes(selectedPage) ? selectedPage : choices[0];
  const isBlankActive = blankSet.has(activePage);

  const imp = volumeSettings?.imposition;
  const sheetDesc = imp
    ? t('pane.pdfSize', { w: Math.round(imp.sheet_width_mm), h: Math.round(imp.sheet_height_mm) })
    : 'A4';
  return (
    <QDialog
      open={open}
      onOpenChange={onOpenChange}
      title={t('canvas.testPrintTitle')}
      description={t('canvas.testPrintDesc', { page: activePage })}
      size="sm"
      testId="test-print-dialog"
      footer={
        <QButton variant="secondary" size="sm" dialogDismiss onClick={() => onOpenChange(false)}>
          {t('common.close')}
        </QButton>
      }
    >
      <div className={styles.testPrintChoices}>
        {textDraftCount > 0 && (
          <p
            role="note"
            data-testid="test-print-drafts-note"
            className={`${studioStyles.optHint} ${studioStyles.optHintWarn}`}
          >
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </p>
        )}
        {choices.length > 1 && (
          <div className={styles.testPrintPickerRow}>
            <span className={studioStyles.optLabel}>{t('canvas.testPrintPickPage')}</span>
            <QSegmentedControl<string>
              value={String(activePage)}
              ariaLabel={t('canvas.testPrintPickPage')}
              testId="test-print-page-picker"
              options={choices.map((p) => ({
                value: String(p),
                label: blankSet.has(p)
                  ? t('canvas.pageNumBlank', { page: p })
                  : t('canvas.pageNum', { page: p }),
                testId: `test-print-pick-p${p}`,
              }))}
              onChange={(val) => setSelectedPage(Number(val))}
            />
          </div>
        )}
        {isBlankActive && (
          <p
            className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}
            style={{ color: 'var(--q-warn)' }}
            data-testid="test-print-blank-note"
          >
            {t('canvas.testPrintBlankNote', { page: activePage })}
          </p>
        )}

        <div className={studioStyles.blockCard}>
          <QSectionHeading>{t('canvas.testPrintSingleTitle')}</QSectionHeading>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSingleHint')}
          </p>
          <QButton
            variant="secondary"
            size="sm"
            icon={<Printer size={13} />}
            testId="btn-test-print-single"
            onClick={() => {
              onOpenChange(false);
              void downloadTestPrint({ page: activePage, imposedSheet: false, nodeId });
            }}
          >
            {t('canvas.testPrintSingleAction', { page: activePage })}
          </QButton>
        </div>

        <div className={studioStyles.blockCard}>
          <QSectionHeading>
            {t('canvas.testPrintSheetTitle', { sheet: sheetDesc })}
          </QSectionHeading>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSheetHint')}
          </p>
          <QButton
            variant="primary"
            size="sm"
            icon={<Printer size={13} />}
            testId="btn-test-print-sheet"
            onClick={() => {
              onOpenChange(false);
              void downloadTestPrint({ page: activePage, imposedSheet: true, nodeId });
            }}
          >
            {t('canvas.testPrintSheetAction')}
          </QButton>
        </div>
      </div>
    </QDialog>
  );
}
