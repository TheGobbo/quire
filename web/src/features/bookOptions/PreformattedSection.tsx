import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { QSectionHeading, QSelect } from '@/ui';
import { Code2 } from '@/ui/icons';
import { type BookOptionsSectionProps, FieldReason, fontOptions, MATCH_BODY } from './sectionKit';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

export interface PreformattedSectionProps extends Pick<BookOptionsSectionProps, 'layout' | 'apply'> {
  fontFamilies: string[];
}

/** The monospace font for preformatted text. The preview prints none, so it says so. */
export function PreformattedSection({ layout, apply, fontFamilies }: PreformattedSectionProps) {
  const { t } = useI18n();
  const matchesBody = !layout.monospace_font;
  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<Code2 size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionPreformatted')}
      </QSectionHeading>
      <div className={studioStyles.formGrid}>
        {/* Same field layout as its siblings; the preview has no preformatted text to link. */}
        <div className={styles.linkField}>
          <QSelect
            label={t('bookOpt.monospaceFont')}
            title={t('bookOpt.monospaceFontHint')}
            testId="select-code-font"
            value={layout.monospace_font ?? MATCH_BODY}
            options={fontOptions(fontFamilies, layout.monospace_font, t)}
            onChange={(val) =>
              apply(null, { monospace_font: val === MATCH_BODY ? null : val })
            }
          />
        </div>
        <div className={`${styles.fieldReasonCellBottom} ${styles.reasonStack}`}>
          {matchesBody && (
            <FieldReason
              text={t('bookOpt.monospaceColumnsWarn')}
              tip={t('bookOpt.monospaceColumnsWarnTip')}
              tone="warn"
              testId="book-opt-reason-monospace-columns"
            />
          )}
          <FieldReason
            text={t('bookOpt.notInPreview')}
            tip={t('bookOpt.monospaceFontNoPreviewTip')}
            testId="book-opt-reason-code-font"
          />
        </div>
      </div>
    </div>
  );
}
