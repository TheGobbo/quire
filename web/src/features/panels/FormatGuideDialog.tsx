import { useI18n, type MessageKey } from '@/i18n';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import { FileText } from '@/ui/icons';
import styles from './FormatGuideDialog.module.css';

const IMPORT_ROWS: ReadonlyArray<{ ext: string; desc: MessageKey }> = [
  { ext: '.epub', desc: 'canvas.formatGuideEpub' },
  { ext: '.pdf', desc: 'canvas.formatGuidePdf' },
  { ext: '.docx', desc: 'canvas.formatGuideDocx' },
  { ext: '.md', desc: 'canvas.formatGuideMd' },
  { ext: '.txt', desc: 'canvas.formatGuideTxt' },
  { ext: '.html', desc: 'canvas.formatGuideHtml' },
  { ext: '.quire', desc: 'canvas.formatGuideQuire' },
];

export function FormatGuideButton({ testId, disabled }: { testId: string; disabled: boolean }) {
  const { t } = useI18n();
  const phone = usePhoneLayout();
  const setOpen = useStudioSelector((s) => s.setFormatGuideOpen);
  const label = t('canvas.formatGuideToggle');
  return (
    <QButton
      variant="ghost"
      size="sm"
      icon={<FileText size={16} />}
      ariaLabel={label}
      title={phone ? label : t('canvas.formatGuideTitle')}
      testId={testId}
      disabled={disabled}
      onClick={() => setOpen(true)}
    >
      {!phone && label}
    </QButton>
  );
}

export function StudioFormatGuide() {
  const { open, setOpen } = useStudioShallow((s) => ({
    open: s.formatGuideOpen,
    setOpen: s.setFormatGuideOpen,
  }));
  return open ? <FormatGuideDialog onOpenChange={setOpen} /> : null;
}

export function FormatGuideDialog({ onOpenChange }: { onOpenChange: (open: boolean) => void }) {
  const { t } = useI18n();
  return (
    <QDialog
      open
      onOpenChange={onOpenChange}
      size="lg"
      bodyLayout="document"
      title={t('canvas.formatGuideToggle')}
      testId="welcome-format-guide"
    >
      <div className={styles.guide}>
        <section className={styles.imports}>
          <h3>{t('canvas.formatGuideImport')}</h3>
          <p>{t('canvas.formatGuideSummary')}</p>
          <dl>
            {IMPORT_ROWS.map(({ ext, desc }) => (
              <div key={ext}>
                <dt>{ext}</dt>
                <dd>{t(desc)}</dd>
              </div>
            ))}
          </dl>
        </section>
        <section className={styles.exports}>
          <h3>{t('canvas.formatGuideExport')}</h3>
          <h4>{t('exportManuscript.format.quire.label')} (.quire)</h4>
          <p>{t('canvas.formatGuideBackup')}</p>
          <h4>{t('canvas.formatGuideLayout')}</h4>
          <p>{t('canvas.formatGuideLayoutDetails')}</p>
          <h4>{t('canvas.formatGuideEditable')}</h4>
          <p>
            {t('canvas.formatGuideEditableDetails', { option: t('exportManuscript.includeBookLayout') })}{' '}
            {t('exportManuscript.bookLayoutReimport')}
          </p>
        </section>
      </div>
    </QDialog>
  );
}
