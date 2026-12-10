import type { PageNumberPosition, RunningHeadRecto, TextCase } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import {
  QCaseSegmented,
  QNumberInput,
  QSectionHeading,
  QSelect,
  QSubGroup,
  QSwitch,
  QToggleChip,
} from '@/ui';
import { BookOpen } from '@/ui/icons';
import { type BookOptionsSectionProps, FieldReason } from './sectionKit';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

/** Page numbers, the running heads switch, and the running head's content and type. */
export function RunningHeadSection({ layout, bounds, apply, linkProps }: BookOptionsSectionProps) {
  const { t } = useI18n();
  const off = !layout.running_headers;
  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<BookOpen size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionRunningHeads')}
      </QSectionHeading>
      <div className={studioStyles.formGrid}>
        <div {...linkProps('pageNumbers', true)}>
          <QSelect<PageNumberPosition>
            label={t('typeset.pageNumberPosition')}
            title={t('bookOpt.pageNumberHint')}
            value={layout.page_number_position}
            testId="select-page-number-position"
            options={[
              { value: 'bottom_center', label: t('typeset.pageNumberBottomCenter') },
              { value: 'bottom_outer', label: t('typeset.pageNumberBottomOuter') },
              { value: 'top_outer', label: t('typeset.pageNumberTopOuter') },
            ]}
            onChange={(page_number_position) => apply('pageNumbers', { page_number_position })}
          />
        </div>
        <div className={styles.switchCell}>
          <div {...linkProps('runningHeaders', true)}>
            <QSwitch
              label={t('typeset.runningHeaders')}
              title={t('bookOpt.headersHint')}
              checked={layout.running_headers}
              testId="switch-headers"
              onChange={(running_headers) => apply('runningHeaders', { running_headers })}
            />
          </div>
        </div>
      </div>

      <QSubGroup label={t('bookOpt.groupRunningHead')} off={off} testId="book-opt-group-running-head">
        <div className={studioStyles.formGrid}>
          <div {...linkProps('runningHeaders')}>
            <QSelect<RunningHeadRecto>
              label={t('bookOpt.rectoShows')}
              title={t('bookOpt.rectoShowsHint')}
              value={layout.running_head_recto}
              disabled={off}
              testId="select-running-head-recto"
              options={[
                { value: 'chapter', label: t('bookOpt.rectoChapter') },
                { value: 'part_and_chapter', label: t('bookOpt.rectoPartChapter') },
                { value: 'book', label: t('bookOpt.rectoBook') },
              ]}
              onChange={(running_head_recto) => apply('runningHeaders', { running_head_recto })}
            />
          </div>
          <div {...linkProps('runningHeaders')}>
            <QNumberInput
              label={t('bookOpt.size')}
              title={t('bookOpt.runningHeadSizeHint', {
                min: bounds.running_head_size_pt.min,
                max: bounds.running_head_size_pt.max,
              })}
              value={layout.running_head_size_pt}
              min={bounds.running_head_size_pt.min}
              max={bounds.running_head_size_pt.max}
              step={0.5}
              disabled={off}
              unit={t('unit.pt')}
              testId="input-running-head-size"
              onChange={(running_head_size_pt) => apply('runningHeaders', { running_head_size_pt })}
            />
          </div>
        </div>
        <div className={styles.grid3}>
          <div {...linkProps('runningHeaders')}>
            <QCaseSegmented<TextCase>
              label={t('bookOpt.case')}
              ariaLabel={t('bookOpt.runningHeadCaseAria')}
              caseLabels={{
                asWritten: t('bookOpt.caseAsWritten'),
                uppercase: t('bookOpt.caseUppercase'),
                smallCaps: t('bookOpt.caseSmallCaps'),
              }}
              value={layout.running_head_case}
              disabled={off}
              testId="case-running-head"
              onChange={(running_head_case) => apply('runningHeaders', { running_head_case })}
            />
          </div>
          <div {...linkProps('runningHeaders')}>
            <QNumberInput
              label={t('bookOpt.tracking')}
              title={t('bookOpt.trackingHint', {
                min: bounds.running_head_tracking_em.min,
                max: bounds.running_head_tracking_em.max,
              })}
              value={layout.running_head_tracking_em}
              min={bounds.running_head_tracking_em.min}
              max={bounds.running_head_tracking_em.max}
              step={0.01}
              disabled={off}
              unit={t('unit.em')}
              testId="input-running-head-tracking"
              onChange={(running_head_tracking_em) =>
                apply('runningHeaders', { running_head_tracking_em })
              }
            />
          </div>
          <div {...linkProps('runningHeaders')}>
            <div className={styles.chipField} data-disabled={off ? '' : undefined}>
              <span className={styles.inkLabel}>{t('bookOpt.italic')}</span>
              <QToggleChip
                label={t('bookOpt.italic')}
                glyph={<em>I</em>}
                title={t('bookOpt.italicHint')}
                pressed={layout.running_head_italic}
                disabled={off}
                testId="toggle-running-head-italic"
                onChange={(running_head_italic) => apply('runningHeaders', { running_head_italic })}
              />
            </div>
          </div>
        </div>
        <div className={styles.reasonSlot}>
          {off && (
            <FieldReason
              text={t('bookOpt.headersOffReason')}
              tip={t('bookOpt.headersOffReasonTip')}
              testId="book-opt-reason-running-head"
            />
          )}
        </div>
      </QSubGroup>
    </div>
  );
}
