import type { PageDirection, TextDirection, TocConfig, TocStyle } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { QButton, QInput, QSectionHeading, QSelect, QSwitch } from '@/ui';
import { PageFrame } from '@/ui/icons';
import { type BookOptionsSectionProps, FieldReason } from './sectionKit';
import type { TextCommitField } from './useBlurCommitField';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

export interface BookPagesSectionProps extends BookOptionsSectionProps {
  toc: TocConfig;
  tocTitleField: TextCommitField;
  bookHasGroups: boolean;
  /** Deepest TOC level the book has, held steady while a reply is in flight. */
  maxTocLevel: number;
  customPageCount: number;
  onOpenBookPages: () => void;
}

/** Binding, text flow, the title and end pages, and the Table of Contents. */
export function BookPagesSection({
  layout,
  apply,
  follow,
  linkProps,
  toc,
  tocTitleField,
  bookHasGroups,
  maxTocLevel,
  customPageCount,
  onOpenBookPages,
}: BookPagesSectionProps) {
  const { t, tp } = useI18n();
  const shownTocTitle = tocTitleField.draft ?? toc.title;
  const showDepthReason = toc.enabled && maxTocLevel > 0 && maxTocLevel < toc.depth;

  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<PageFrame size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionBookPages')}
      </QSectionHeading>

      <div className={studioStyles.formGrid}>
        <div {...linkProps('binding', true)}>
          <QSelect<PageDirection>
            label={t('typeset.direction')}
            title={t('bookOpt.directionHint')}
            value={layout.page_direction}
            testId="select-page-direction"
            options={[
              { value: 'ltr', label: t('typeset.dirLtr') },
              { value: 'rtl', label: t('typeset.dirRtl') },
            ]}
            onChange={(page_direction) => apply('binding', { page_direction })}
          />
        </div>
        <div {...linkProps('textFlow', true)}>
          <QSelect<TextDirection>
            label={t('typeset.textDirection')}
            title={t('bookOpt.textDirHint')}
            value={layout.text_direction}
            testId="select-text-direction"
            options={[
              { value: 'ltr', label: t('typeset.textLtr') },
              { value: 'rtl', label: t('typeset.textRtl') },
            ]}
            onChange={(text_direction) => apply('textFlow', { text_direction })}
          />
        </div>
      </div>

      <div className={optStyles.bookOptSwitchGrid}>
        <div className={optStyles.markCell}>
          <div {...linkProps('titlePage', true)}>
            <QSwitch
              label={t('typeset.titlePage')}
              title={t('bookOpt.titlePageHint')}
              checked={layout.include_title_page}
              testId="switch-title-page"
              onChange={(include_title_page) => apply('titlePage', { include_title_page })}
            />
          </div>
        </div>
        <div className={optStyles.markCell}>
          <div {...linkProps('endPage', true)}>
            <QSwitch
              label={t('bookOpt.endPageLabel')}
              title={t('bookOpt.endPageHint')}
              checked={Boolean(layout.include_end_page)}
              testId="switch-end-page"
              onChange={(include_end_page) => apply('endPage', { include_end_page })}
            />
          </div>
        </div>
        <div className={optStyles.markCell}>
          <div {...linkProps('toc', true)}>
            <QSwitch
              label={t('typeset.toc')}
              title={t('bookOpt.tocHint')}
              checked={toc.enabled}
              testId="switch-toc-enabled"
              onChange={(enabled) => {
                const nextToc: Partial<TocConfig> = { enabled };
                if (enabled && bookHasGroups && toc.depth === 1) nextToc.depth = 2;
                apply('toc', { toc: nextToc });
              }}
            />
          </div>
        </div>
      </div>

      {/* TOC fields stay in place (disabled while the TOC is off) so the form never jumps. */}
      <div className={studioStyles.formGrid}>
        <div {...linkProps('tocTitle', true)}>
          <QInput
            label={t('typeset.tocTitle')}
            title={t('bookOpt.tocTitleHint')}
            value={shownTocTitle}
            disabled={!toc.enabled}
            invalid={Boolean(tocTitleField.error)}
            testId="input-toc-title"
            onChange={(val) => {
              follow('tocTitle');
              tocTitleField.setDraft(val);
            }}
            onBlur={() => void tocTitleField.commit()}
            onEnter={() => void tocTitleField.commit()}
          />
          {tocTitleField.error && (
            <span className={styles.fieldError} role="alert" data-testid="toc-title-error">
              {tocTitleField.error}
            </span>
          )}
        </div>

        <div {...linkProps('tocStyle', true)}>
          <QSelect<TocStyle>
            label={t('typeset.tocStyle')}
            title={t('bookOpt.tocStyleHint')}
            value={toc.style}
            disabled={!toc.enabled}
            testId="select-toc-style"
            onChange={(style) => apply('tocStyle', { toc: { style } })}
            options={[
              { value: 'classic', label: t('bookOpt.tocStyleClassic') },
              { value: 'clean', label: t('bookOpt.tocStyleClean') },
              { value: 'compact', label: t('bookOpt.tocStyleCompact') },
            ]}
          />
        </div>

        <div {...linkProps('tocDepth', true)}>
          <QSelect<string>
            label={t('typeset.tocDepth')}
            title={t('bookOpt.tocDepthHint')}
            value={String(toc.depth)}
            disabled={!toc.enabled}
            testId="select-toc-depth"
            onChange={(val) => apply('tocDepth', { toc: { depth: Number(val) } })}
            options={
              bookHasGroups
                ? [
                    { value: '1', label: t('bookOpt.tocDepthGrouped1') },
                    { value: '2', label: t('bookOpt.tocDepthGrouped2') },
                    { value: '3', label: t('bookOpt.tocDepthGrouped3') },
                  ]
                : [
                    { value: '1', label: t('bookOpt.tocDepthFlat1') },
                    { value: '2', label: t('bookOpt.tocDepthFlat2') },
                    { value: '3', label: t('bookOpt.tocDepthFlat3') },
                  ]
            }
          />
        </div>

        {/* Beside Depth: no deeper levels while the TOC is on, else why the TOC fields are off. */}
        <div className={styles.fieldReasonCellBottom}>
          {showDepthReason ? (
            <FieldReason
              text={t('bookOpt.tocDepthNoEffect')}
              tip={t('bookOpt.tocDepthNoEffectTip', { level: maxTocLevel })}
              testId="book-opt-reason-toc-depth"
            />
          ) : !toc.enabled ? (
            <FieldReason text={t('bookOpt.tocDisabledReason')} />
          ) : null}
        </div>
      </div>

      <div className={styles.actionRow}>
        <QButton
          variant="secondary"
          size="sm"
          icon={<PageFrame size={13} />}
          title={t('tip.bookPages')}
          testId="book-options-customize-pages"
          onClick={onOpenBookPages}
        >
          {t('pageDesign.dialogTitle')}
        </QButton>
        {customPageCount > 0 && (
          <span className={styles.artworkCountHint}>
            {tp('bookOpt.customPagesCount', customPageCount)}
          </span>
        )}
      </div>
    </div>
  );
}
