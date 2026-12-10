import type {
  ChapterHeadingOrnamentPosition,
  ChapterLabelWord,
  ChapterHeadingStyle,
  ChapterLabelMode,
  ChapterStart,
  ImageDiagnostic,
  TextCase,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { dpiSeverityLabel, imageWarningHint } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import {
  QBadge,
  QButton,
  QCaseSegmented,
  QInput,
  QNumberInput,
  QSectionHeading,
  QSegmentedControl,
  QSelect,
  QSubGroup,
} from '@/ui';
import { FileText, Palette } from '@/ui/icons';
import { headingStackHasGap, ornamentPositionPatch } from './bookOptionsModel';
import {
  chapterLabelText,
  labelModeUsesWord,
  labelWordFor,
  PREVIEW_CHAPTER_NUMBER,
} from './previewType';
import {
  type BookOptionsSectionProps,
  FieldReason,
  fontOptions,
  MATCH_BODY,
} from './sectionKit';
import type { TextCommitField } from './useBlurCommitField';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

export interface ChapterOpenerSectionProps extends BookOptionsSectionProps {
  fontFamilies: string[];
  ornaments: readonly string[];
  artworkDiagnostics: readonly ImageDiagnostic[];
  labelTextField: TextCommitField;
  /** Words the label line prints around its numeral in the book's language, from core. */
  defaultChapterLabel: ChapterLabelWord;
  onOpenAssets: () => void;
}

/** Chapter start, heading style, title type, label line, and opener art. */
export function ChapterOpenerSection({
  layout,
  bounds,
  apply,
  follow,
  linkProps,
  fontFamilies,
  ornaments,
  artworkDiagnostics,
  labelTextField,
  defaultChapterLabel,
  onOpenAssets,
}: ChapterOpenerSectionProps) {
  const { t } = useI18n();
  const isSame = layout.chapter_start === 'same_page';
  const caseLabels = {
    asWritten: t('bookOpt.caseAsWritten'),
    uppercase: t('bookOpt.caseUppercase'),
    smallCaps: t('bookOpt.caseSmallCaps'),
  };

  // Label line
  const labelMode = layout.chapter_label_mode;
  const shownLabelText = labelTextField.draft ?? layout.chapter_label_text ?? '';
  const labelWord = labelWordFor(shownLabelText, defaultChapterLabel);
  const labelOption = (mode: ChapterLabelMode) =>
    chapterLabelText(mode, labelWord, PREVIEW_CHAPTER_NUMBER) ?? t('bookOpt.labelOff');
  const labelTextOn = labelModeUsesWord(labelMode);

  // Opener art
  const art = layout.chapter_heading_ornament_asset ?? null;
  const hasArt = Boolean(art);
  const canPickArt = ornaments.length > 0 || hasArt;
  const behind = hasArt && layout.chapter_heading_ornament_position === 'behind';
  const gapOn = headingStackHasGap(layout);
  const artDpi = art
    ? (artworkDiagnostics.find(
        (d) => d.role === 'chapter_heading_ornament' && d.asset_id === art && d.severity !== 'ok',
      ) ?? null)
    : null;
  const replacesRule =
    hasArt &&
    layout.chapter_heading_style === 'ornamental' &&
    layout.chapter_heading_ornament_position === 'below';
  const opacity = layout.chapter_heading_ornament_opacity;

  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<FileText size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionOpener')}
      </QSectionHeading>
      <div className={studioStyles.formGrid}>
        <div {...linkProps('chapterStart', true)}>
          <QSelect<ChapterStart>
            label={t('typeset.chapterStart')}
            title={t('bookOpt.chapterStartHint')}
            value={layout.chapter_start}
            testId="select-chapter-start"
            options={[
              { value: 'recto', label: t('typeset.chapterStartRecto') },
              { value: 'next_page', label: t('typeset.chapterStartNext') },
              { value: 'same_page', label: t('typeset.chapterStartSame') },
            ]}
            onChange={(chapter_start) => apply('chapterStart', { chapter_start })}
          />
        </div>
        <div {...linkProps('chapterHeading', true)}>
          <QSelect<ChapterHeadingStyle>
            label={t('typeset.headingStyle')}
            title={t('bookOpt.headingHint')}
            value={layout.chapter_heading_style}
            testId="select-heading-style"
            options={[
              { value: 'centered', label: t('typeset.headingCentered') },
              { value: 'left', label: t('typeset.headingLeft') },
              { value: 'ornamental', label: t('typeset.headingOrnamental') },
            ]}
            onChange={(chapter_heading_style) => apply('chapterHeading', { chapter_heading_style })}
          />
        </div>

        {/* One slot: the sink on page-opening starts, the inline gap on Same page. */}
        {isSame ? (
          <div key="gap" {...linkProps('inlineGap', true)}>
            <QNumberInput
              label={t('typeset.chapterBreakSpace')}
              title={t('bookOpt.chapterBreakSpaceHint')}
              value={layout.chapter_break_space_mm}
              min={bounds.chapter_break_space_mm.min}
              max={bounds.chapter_break_space_mm.max}
              step={2}
              unit={t('unit.mm')}
              testId="input-chapter-break-space"
              onChange={(chapter_break_space_mm) => apply('inlineGap', { chapter_break_space_mm })}
            />
          </div>
        ) : (
          <div key="sink" {...linkProps('chapterSink', true)}>
            <QNumberInput
              label={t('typeset.chapterTopSpace')}
              title={t('bookOpt.chapterTopSpaceHint')}
              value={layout.chapter_top_space_mm}
              min={bounds.chapter_top_space_mm.min}
              max={bounds.chapter_top_space_mm.max}
              step={2}
              unit={t('unit.mm')}
              testId="input-chapter-top-space"
              onChange={(chapter_top_space_mm) => apply('chapterSink', { chapter_top_space_mm })}
            />
          </div>
        )}
        <div {...linkProps('chapterAfter', true)}>
          <QNumberInput
            label={t('bookOpt.spaceBelow')}
            title={t('bookOpt.spaceBelowHint')}
            value={layout.chapter_after_space_mm}
            min={bounds.chapter_after_space_mm.min}
            max={bounds.chapter_after_space_mm.max}
            step={1}
            unit={t('unit.mm')}
            testId="input-chapter-after-space"
            onChange={(chapter_after_space_mm) => apply('chapterAfter', { chapter_after_space_mm })}
          />
        </div>

        <div {...linkProps('chapterHeading')}>
          <QSelect
            label={t('bookOpt.headingFont')}
            title={t('bookOpt.headingFontHint')}
            testId="select-heading-font"
            value={layout.chapter_heading_font ?? MATCH_BODY}
            options={fontOptions(fontFamilies, layout.chapter_heading_font, t)}
            onChange={(val) =>
              apply('chapterHeading', { chapter_heading_font: val === MATCH_BODY ? null : val })
            }
          />
        </div>
        <div className={styles.fieldReasonCellBottom}>
          <FieldReason
            text={t('bookOpt.notInPreview')}
            tip={t('bookOpt.headingFontNoPreviewTip')}
            testId="book-opt-reason-heading-font"
          />
        </div>
      </div>

      <QSubGroup label={t('bookOpt.groupTitle')} testId="book-opt-group-title">
        <div className={styles.grid3}>
          <div {...linkProps('chapterTitle', true)}>
            <QNumberInput
              label={t('bookOpt.size')}
              title={t('bookOpt.titleSizeHint', {
                min: bounds.chapter_title_size_pt.min,
                max: bounds.chapter_title_size_pt.max,
              })}
              value={layout.chapter_title_size_pt}
              min={bounds.chapter_title_size_pt.min}
              max={bounds.chapter_title_size_pt.max}
              step={0.5}
              unit={t('unit.pt')}
              testId="input-chapter-title-size"
              onChange={(chapter_title_size_pt) => apply('chapterTitle', { chapter_title_size_pt })}
            />
          </div>
          <div {...linkProps('chapterTitle')}>
            <QCaseSegmented<TextCase>
              label={t('bookOpt.case')}
              ariaLabel={t('bookOpt.titleCaseAria')}
              caseLabels={caseLabels}
              value={layout.chapter_title_case}
              testId="case-chapter-title"
              onChange={(chapter_title_case) => apply('chapterTitle', { chapter_title_case })}
            />
          </div>
          <div {...linkProps('chapterTitle')}>
            <QNumberInput
              label={t('bookOpt.tracking')}
              title={t('bookOpt.trackingHint', {
                min: bounds.chapter_title_tracking_em.min,
                max: bounds.chapter_title_tracking_em.max,
              })}
              value={layout.chapter_title_tracking_em}
              min={bounds.chapter_title_tracking_em.min}
              max={bounds.chapter_title_tracking_em.max}
              step={0.01}
              unit={t('unit.em')}
              testId="input-chapter-title-tracking"
              onChange={(chapter_title_tracking_em) =>
                apply('chapterTitle', { chapter_title_tracking_em })
              }
            />
          </div>
        </div>
      </QSubGroup>

      <QSubGroup label={t('bookOpt.groupLabel')} off={labelMode === 'none'} testId="book-opt-group-label">
        <div className={studioStyles.formGrid}>
          <div {...linkProps('chapterLabel', true)}>
            <QSelect<ChapterLabelMode>
              label={t('bookOpt.label')}
              title={t('bookOpt.labelHint')}
              value={labelMode}
              testId="select-chapter-label-mode"
              options={(
                ['none', 'number', 'roman', 'labeled_number', 'labeled_roman'] as const
              ).map((mode) => ({ value: mode, label: labelOption(mode) }))}
              onChange={(chapter_label_mode) => apply('chapterLabel', { chapter_label_mode })}
            />
          </div>
          <div {...linkProps('chapterLabel')}>
            <QInput
              label={t('bookOpt.labelText')}
              title={t('bookOpt.labelTextHint')}
              placeholder={`${defaultChapterLabel.before.trim()}${defaultChapterLabel.after}`}
              value={shownLabelText}
              maxLength={bounds.chapter_label_max_chars}
              disabled={!labelTextOn}
              invalid={Boolean(labelTextField.error)}
              testId="input-chapter-label-text"
              onChange={(val) => {
                follow('chapterLabel');
                labelTextField.setDraft(val);
              }}
              onBlur={() => void labelTextField.commit()}
              onEnter={() => void labelTextField.commit()}
            />
            <div className={styles.reasonSlot}>
              {labelTextField.error ? (
                <span className={styles.fieldError} role="alert" data-testid="chapter-label-text-error">
                  {labelTextField.error}
                </span>
              ) : !labelTextOn ? (
                <FieldReason
                  text={labelMode === 'none' ? t('bookOpt.labelOffReason') : t('bookOpt.labelNumberOnly')}
                  testId="book-opt-reason-label-text"
                />
              ) : null}
            </div>
          </div>
        </div>
      </QSubGroup>

      <QSubGroup label={t('bookOpt.groupArt')} off={!hasArt} testId="book-opt-group-art">
        <div className={studioStyles.formGrid}>
          <div {...linkProps('chapterHeadingOrnament', true)}>
            <QSelect
              label={t('bookOpt.art')}
              title={t('bookOpt.headingOrnamentHint')}
              disabled={!canPickArt}
              testId="select-heading-ornament"
              value={art ?? '__none__'}
              onChange={(val) =>
                apply('chapterHeadingOrnament', {
                  chapter_heading_ornament_asset: val === '__none__' ? null : val,
                })
              }
              options={[
                { value: '__none__', label: t('bookOpt.headingOrnamentNone') },
                ...ornaments.map((id) => ({ value: id, label: id })),
                ...(art && !ornaments.includes(art) ? [{ value: art, label: art }] : []),
              ]}
            />
            <div className={styles.reasonSlot}>
              {!canPickArt ? (
                <QButton
                  variant="secondary"
                  size="sm"
                  icon={<Palette size={13} />}
                  title={t('bookOpt.addOrnamentInAssetsTip')}
                  testId="book-options-add-heading-ornament"
                  onClick={onOpenAssets}
                >
                  {t('bookOpt.addOrnamentInAssets')}
                </QButton>
              ) : artDpi ? (
                <QBadge
                  tone={artDpi.severity === 'critical' ? 'danger' : 'warn'}
                  focusable
                  title={imageWarningHint(artDpi, t) ?? dpiSeverityLabel(artDpi.severity, t)}
                  testId="book-opt-heading-ornament-dpi"
                >
                  {artDpi.effective_dpi != null
                    ? t('images.dpiValue', { dpi: Math.floor(artDpi.effective_dpi) })
                    : dpiSeverityLabel(artDpi.severity, t)}
                </QBadge>
              ) : replacesRule ? (
                <FieldReason
                  text={t('bookOpt.headingOrnamentReplacesRule')}
                  tip={t('bookOpt.headingOrnamentReplacesRuleTip')}
                  testId="book-opt-reason-heading-ornament-rule"
                />
              ) : null}
            </div>
          </div>
          <div
            {...linkProps('chapterHeadingOrnament')}
            className={`${linkProps('chapterHeadingOrnament').className} ${styles.segFill}`}
          >
            <QSegmentedControl<ChapterHeadingOrnamentPosition>
              label={t('bookOpt.position')}
              title={t('bookOpt.headingOrnamentPositionHint')}
              ariaLabel={t('bookOpt.headingOrnamentPositionAria')}
              value={layout.chapter_heading_ornament_position}
              disabled={!hasArt}
              testId="select-heading-ornament-position"
              options={[
                { value: 'above', label: t('bookOpt.headingOrnamentAbove'), testId: 'heading-ornament-position-above' },
                { value: 'below', label: t('bookOpt.headingOrnamentBelow'), testId: 'heading-ornament-position-below' },
                { value: 'behind', label: t('bookOpt.headingOrnamentBehind'), testId: 'heading-ornament-position-behind' },
              ]}
              onChange={(position) =>
                apply('chapterHeadingOrnament', ornamentPositionPatch(position, opacity, bounds))
              }
            />
            <div className={styles.reasonSlot}>
              {!hasArt && canPickArt && (
                <FieldReason
                  text={t('bookOpt.headingOrnamentPickReason')}
                  testId="book-opt-reason-heading-ornament"
                />
              )}
            </div>
          </div>
        </div>
        <div className={styles.grid3}>
          <div {...linkProps('chapterHeadingOrnament')}>
            <QNumberInput
              label={t('bookOpt.height')}
              title={t('bookOpt.headingOrnamentHeightHint', {
                min: bounds.chapter_heading_ornament_height_mm.min,
                max: bounds.chapter_heading_ornament_height_mm.max,
              })}
              value={layout.chapter_heading_ornament_height_mm}
              min={bounds.chapter_heading_ornament_height_mm.min}
              max={bounds.chapter_heading_ornament_height_mm.max}
              step={1}
              disabled={!hasArt}
              unit={t('unit.mm')}
              testId="input-heading-ornament-height"
              onChange={(chapter_heading_ornament_height_mm) =>
                apply('chapterHeadingOrnament', { chapter_heading_ornament_height_mm })
              }
            />
          </div>
          <div {...linkProps('chapterHeadingOrnament')}>
            <QNumberInput
              label={t('bookOpt.opacity')}
              title={t('bookOpt.opacityHint')}
              value={Math.round(opacity * 100)}
              min={Math.round(bounds.chapter_heading_ornament_opacity.min * 100)}
              max={Math.round(bounds.chapter_heading_ornament_opacity.max * 100)}
              step={5}
              integer
              disabled={!behind}
              unit={t('unit.percent')}
              testId="input-heading-ornament-opacity"
              onChange={(pct) =>
                apply('chapterHeadingOrnament', { chapter_heading_ornament_opacity: pct / 100 })
              }
            />
            <div className={styles.reasonSlot}>
              {hasArt && !behind && (
                <FieldReason
                  text={t('bookOpt.opacityBehindOnly')}
                  tip={t('bookOpt.opacityBehindOnlyTip')}
                  testId="book-opt-reason-ornament-opacity"
                />
              )}
            </div>
          </div>
          <div {...linkProps('chapterGap', true)}>
            <QNumberInput
              label={t('bookOpt.gap')}
              title={t('bookOpt.headingGapHint')}
              value={layout.chapter_ornament_gap_mm}
              min={bounds.chapter_ornament_gap_mm.min}
              max={bounds.chapter_ornament_gap_mm.max}
              step={0.5}
              disabled={!gapOn}
              unit={t('unit.mm')}
              testId="input-chapter-ornament-gap"
              onChange={(chapter_ornament_gap_mm) => apply('chapterGap', { chapter_ornament_gap_mm })}
            />
            <div className={styles.reasonSlot}>
              {!gapOn && (
                <FieldReason
                  text={t('bookOpt.gapStackOnly')}
                  tip={t('bookOpt.gapStackOnlyTip')}
                  testId="book-opt-reason-ornament-gap"
                />
              )}
            </div>
          </div>
        </div>
      </QSubGroup>
    </div>
  );
}
