import { Download } from '@/ui/icons';
import { useMemo, useState } from 'react';
import studioStyles from '@/components/studio.module.css';
import { flipInstruction, PrintDetails, printSize } from '@/features/printSummary';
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
  previewLabel,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  visiblePages: number[];
  blankPages?: number[];
  nodeId?: number;
  previewLabel?: string;
}) {
  const i18n = useI18n();
  const { t, tp } = i18n;
  const { downloadTestPrint, volumeSettings, textDraftCount, isPdfProject } = useStudioShallow((s) => ({
    downloadTestPrint: s.downloadTestPrint,
    isPdfProject: s.isPdfProject,
    volumeSettings: s.volumeSettings,
    textDraftCount: selectTextDraftCount(s),
  }));
  const choices = visiblePages.length > 0 ? visiblePages : [1];
  const blankSet = useMemo(() => new Set(blankPages ?? []), [blankPages]);
  const [selectedPage, setSelectedPage] = useState<number | null>(null);
  const activePage =
    selectedPage !== null && choices.includes(selectedPage) ? selectedPage : choices[0];
  const isBlankActive = blankSet.has(activePage);

  if (!volumeSettings) return null;
  const { imposition, layout } = volumeSettings;
  // Imported PDFs keep each source page's own size, including mixed-size documents.
  const pageSize = isPdfProject ? null : printSize(i18n, layout);
  const description = t('canvas.testPrintDesc', { page: activePage });
  return (
    <QDialog
      open={open}
      onOpenChange={onOpenChange}
      title={t('canvas.testPrintTitle')}
      description={<PrintDetails items={[previewLabel, description]} />}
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

        <div className={styles.testPrintOption}>
          <QSectionHeading ruled badge={pageSize}>{t('canvas.testPrintSingleTitle')}</QSectionHeading>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSingleHint')}
          </p>
          <QButton
            variant="secondary"
            size="sm"
            icon={<Download size={13} />}
            testId="btn-test-print-single"
            onClick={() => {
              onOpenChange(false);
              void downloadTestPrint({ page: activePage, imposedSheet: false, nodeId });
            }}
          >
            {t('canvas.testPrintSingleAction')}
          </QButton>
        </div>

        <div className={styles.testPrintOption}>
          <QSectionHeading ruled badge={printSize(i18n, imposition)}>
            {t('canvas.testPrintSheetTitle')}
          </QSectionHeading>
          <p className={`${studioStyles.optHint} ${styles.testPrintCardHint}`}>
            {t('canvas.testPrintSheetHint', { flip: flipInstruction(t, imposition) })}
          </p>
          <QButton
            variant="primary"
            size="sm"
            icon={<Download size={13} />}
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
