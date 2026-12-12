import { useState } from 'react';
import { useI18n, type MessageKey } from '@/i18n';
import { FileText } from '@/ui/icons';
import { QButton, QDialog } from '@/ui';
import styles from './StudioLanding.module.css';

const FORMAT_ROWS: ReadonlyArray<{ ext: string; desc: MessageKey }> = [
  { ext: '.epub', desc: 'canvas.formatGuideEpub' },
  { ext: '.pdf', desc: 'canvas.formatGuidePdf' },
  { ext: '.docx', desc: 'canvas.formatGuideDocx' },
  { ext: '.md', desc: 'canvas.formatGuideMd' },
  { ext: '.txt', desc: 'canvas.formatGuideTxt' },
  { ext: '.html', desc: 'canvas.formatGuideHtml' },
  { ext: '.quire', desc: 'canvas.formatGuideQuire' },
];

/** The first-visit head button and the dialog that lists what Import accepts. */
export function FormatGuide() {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  return (
    <>
      <QButton
        variant="secondary"
        size="sm"
        icon={<FileText size={16} />}
        className={styles.guideButton}
        ariaExpanded={open}
        testId="welcome-format-guide-toggle"
        onClick={() => setOpen(true)}
      >
        {t('canvas.formatGuideToggle')}
      </QButton>
      <QDialog
        open={open}
        onOpenChange={setOpen}
        size="sm"
        title={t('canvas.formatGuideTitle')}
        testId="welcome-format-guide"
      >
        <dl className={styles.guideList}>
          {FORMAT_ROWS.map(({ ext, desc }) => (
            <div key={ext} className={styles.guideRow}>
              <dt className={styles.guideExt}>{ext}</dt>
              <dd className={styles.guideDesc}>{t(desc)}</dd>
            </div>
          ))}
        </dl>
      </QDialog>
    </>
  );
}
