import { Download, Layers } from '@/ui/icons';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import studioStyles from '@/components/studio.module.css';
import { flipInstruction, PrintDetails, printSize } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { selectTextDraftCount } from '@/state/store/helpers';
import type { TestPrintReport } from '@/state/store/types';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QSectionHeading, QSegmentedControl } from '@/ui';
import styles from './SpreadView.module.css';

/**
 * Test Print samples one page or groups nearby pages on a single sheet.
 * The Signatures dialog maps the book's imposed signatures in their actual page order.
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
  const {
    downloadTestPrint,
    selectedPage,
    setSelectedPage,
    projectGen,
    activeVolumeId,
    setSignaturesDialogOpen,
    volumeSettings,
    textDraftCount,
    isPdfProject,
  } = useStudioShallow((s) => ({
    downloadTestPrint: s.downloadTestPrint,
    selectedPage: nodeId === undefined ? s.activeSpreadPage : s.previewSpreadPage,
    setSelectedPage: nodeId === undefined ? s.setActiveSpreadPage : s.setPreviewSpreadPage,
    projectGen: s.projectGen,
    activeVolumeId: s.activeVolumeId,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    isPdfProject: s.isPdfProject,
    volumeSettings: s.volumeSettings,
    textDraftCount: selectTextDraftCount(s),
  }));
  const choices = visiblePages.length > 0 ? visiblePages : [1];
  const blankSet = useMemo(() => new Set(blankPages ?? []), [blankPages]);
  // The chosen page must also be the page the canvas keeps when the spread narrows.
  const activePage = choices.includes(selectedPage) ? selectedPage : choices[0];
  const isBlankActive = blankSet.has(activePage);

  // A dismissed request can finish after the user reopens Test Print for another page.
  const scope = open ? `${projectGen}:${activeVolumeId}:${nodeId}:${activePage}` : null;
  const request = useRef(0);
  const [sample, setSample] = useState<{ scope: string; report: TestPrintReport | null } | null>(null);
  if (sample && sample.scope !== scope) setSample(null);
  useLayoutEffect(() => () => { request.current++; }, [scope]);
  const pending = sample?.report === null;
  const report = sample?.report;
  const download = async (imposedSheet: boolean) => {
    if (!scope || pending) return;
    const seq = ++request.current;
    setSample({ scope, report: null });
    const result = await downloadTestPrint({ page: activePage, imposedSheet, nodeId });
    if (seq !== request.current) return;
    setSample(result?.warnings.length ? { scope, report: result } : null);
    if (result && !result.warnings.length) onOpenChange(false);
  };

  if (!volumeSettings) return null;
  const { imposition, layout } = volumeSettings;
  const trimOmitted = volumeSettings.structured_warnings?.some((w) => w.code === 'trim_marks_suppressed');
  const sewingOmitted = volumeSettings.structured_warnings?.some((w) => w.code === 'sewing_marks_suppressed');
  // Imported PDFs keep each source page's own size, including mixed-size documents.
  // The printed page, named plainly: whether it follows the paper is Page & Paper's to say.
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
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="secondary"
            size="sm"
            icon={<Layers size={13} />}
            title={t('tip.signaturesMap')}
            testId="test-print-open-signatures-map"
            onClick={() => {
              onOpenChange(false);
              setSignaturesDialogOpen(true, { view: 'map' });
            }}
          >
            {t('canvas.testPrintCheckOrder')}
          </QButton>
          <QButton variant="secondary" size="sm" dialogDismiss onClick={() => onOpenChange(false)}>
            {t('common.close')}
          </QButton>
        </div>
      }
    >
      <div className={styles.testPrintChoices}>
        {report && (
          <div role="status" data-testid="test-print-warnings" className={styles.testPrintOption}>
            <div className={studioStyles.preflightSummary}>
              <QBadge tone="warn">{tp('status.warnings', report.warnings.length)}</QBadge>
              <bdi dir="ltr" className={studioStyles.guidanceSamples}>{report.filename}</bdi>
            </div>
            <ul className={studioStyles.preflightList}>
              {report.warnings.map((warning, index) => <li key={index}>{warning}</li>)}
            </ul>
          </div>
        )}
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
              disabled={pending}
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
            className={`${studioStyles.optHint} ${styles.testPrintCardHint} ${studioStyles.optHintWarn}`}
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
            disabled={pending}
            onClick={() => void download(false)}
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
          {trimOmitted && (
            <p role="note" className={`${studioStyles.optHint} ${styles.testPrintCardHint} ${studioStyles.optHintWarn}`}>
              {t('impose.trimSuppressedShort')}
            </p>
          )}
          {sewingOmitted && (
            <p className={`${studioStyles.optHint} ${styles.testPrintCardHint} ${studioStyles.optHintWarn}`}>
              {t('warn.sewingMarksOmitted')}
            </p>
          )}
          <QButton
            variant="primary"
            size="sm"
            icon={<Download size={13} />}
            testId="btn-test-print-sheet"
            disabled={pending}
            onClick={() => void download(true)}
          >
            {t('canvas.testPrintSheetAction')}
          </QButton>
        </div>
      </div>
    </QDialog>
  );
}
