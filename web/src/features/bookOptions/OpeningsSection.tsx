import type { OpeningLeadIn, OpeningLeadInStyle } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { inferInitialLetter } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import {
  QButton,
  QInput,
  QNumberInput,
  QSectionHeading,
  QSelect,
  QSubGroup,
} from '@/ui';
import { DropCap, Palette } from '@/ui/icons';
import {
  type BookOptionsSectionProps,
  FieldReason,
  fontOptions,
  MATCH_BODY,
} from './sectionKit';
import type { TextCommitField } from './useBlurCommitField';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

export interface OpeningsSectionProps extends BookOptionsSectionProps {
  fontFamilies: string[];
  ornaments: readonly string[];
  initials: readonly string[];
  sceneBreakField: TextCommitField;
  onOpenAssets: () => void;
}

/** Drop cap, the opening lead-in, and scene breaks. */
export function OpeningsSection({
  layout,
  bounds,
  apply,
  follow,
  linkProps,
  fontFamilies,
  ornaments,
  initials,
  sceneBreakField,
  onOpenAssets,
}: OpeningsSectionProps) {
  const { t } = useI18n();
  const drop = layout.drop_cap;
  const dropMode = drop.mode;
  const dropLines = dropMode === 'none' ? bounds.drop_cap_lines.default : drop.lines;
  const dropGap = dropMode === 'none' ? bounds.drop_cap_gap_mm.default : drop.gap_mm;
  const leadIn = layout.opening_lead_in;
  const hasOrnaments = ornaments.length > 0 || Boolean(layout.scene_break_asset);
  const hasOrnamentSelected = Boolean(layout.scene_break_asset);
  const shownSceneBreak = sceneBreakField.draft ?? layout.scene_break_glyph;

  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<DropCap size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionOpenings')}
      </QSectionHeading>

      <div className={studioStyles.formGrid} style={{ alignItems: 'flex-start' }}>
        <div {...linkProps('dropCap', true)}>
          <QSelect<'none' | 'typographic' | 'woodcut'>
            label={t('typeset.dropCap')}
            title={t('bookOpt.dropCapHint')}
            testId="select-drop-cap"
            value={dropMode === 'woodcut_images' ? 'woodcut' : dropMode === 'typographic' ? 'typographic' : 'none'}
            onChange={(mode) => {
              if (mode === 'woodcut') {
                const byLetter: Record<string, string> =
                  drop.mode === 'woodcut_images' ? { ...drop.assets_by_letter } : {};
                for (const id of initials) {
                  const letter = inferInitialLetter(id);
                  if (letter) byLetter[letter] = id;
                }
                apply('dropCap', {
                  drop_cap: {
                    mode: 'woodcut_images',
                    assets_by_letter: byLetter,
                    lines: bounds.drop_cap_lines.default,
                    gap_mm: bounds.drop_cap_gap_mm.default,
                  },
                });
                return;
              }
              apply('dropCap', {
                drop_cap:
                  mode === 'typographic'
                    ? {
                        mode: 'typographic',
                        lines: bounds.drop_cap_lines.default,
                        gap_mm: bounds.drop_cap_gap_mm.default,
                      }
                    : { mode: 'none' },
              });
            }}
            options={[
              { value: 'none', label: t('typeset.dropCapNone') },
              { value: 'typographic', label: t('typeset.dropCapTypographic') },
              ...(initials.length > 0 || dropMode === 'woodcut_images'
                ? [{ value: 'woodcut' as const, label: t('typeset.dropCapWoodcut') }]
                : []),
            ]}
          />
        </div>

        <div {...linkProps('dropCap')} className={`${linkProps('dropCap').className} ${styles.linkFieldRow}`}>
          <QNumberInput
            label={t('bookOpt.dropCapLines')}
            title={t('bookOpt.dropCapLinesHint', {
              min: bounds.drop_cap_lines.min,
              max: bounds.drop_cap_lines.max,
            })}
            value={dropLines}
            min={bounds.drop_cap_lines.min}
            max={bounds.drop_cap_lines.max}
            step={1}
            integer
            disabled={dropMode === 'none'}
            width={46}
            testId="input-drop-cap-lines"
            onChange={(lines) => {
              if (drop.mode === 'none') return;
              apply('dropCap', { drop_cap: { ...drop, lines } });
            }}
          />
          <QNumberInput
            label={t('bookOpt.dropCapGap')}
            title={t('bookOpt.dropCapGapHint')}
            value={dropGap}
            min={bounds.drop_cap_gap_mm.min}
            max={bounds.drop_cap_gap_mm.max}
            step={0.5}
            disabled={dropMode === 'none'}
            unit={t('unit.mm')}
            width={52}
            testId="input-drop-cap-gap"
            onChange={(gap_mm) => {
              if (drop.mode === 'none') return;
              apply('dropCap', { drop_cap: { ...drop, gap_mm } });
            }}
          />
        </div>

        <div {...linkProps('dropCap')}>
          <QSelect
            label={t('bookOpt.dropCapFont')}
            title={t('bookOpt.dropCapFontHint')}
            disabled={dropMode !== 'typographic'}
            testId="select-drop-cap-font"
            value={drop.mode === 'typographic' ? (drop.font_family ?? MATCH_BODY) : MATCH_BODY}
            onChange={(val) => {
              if (drop.mode !== 'typographic') return;
              apply('dropCap', {
                drop_cap: { ...drop, font_family: val === MATCH_BODY ? null : val },
              });
            }}
            options={fontOptions(fontFamilies, null, t)}
          />
        </div>
        <div className={styles.fieldReasonCellBottom}>
          {dropMode === 'typographic' ? (
            <FieldReason
              text={t('bookOpt.notInPreview')}
              tip={t('bookOpt.dropCapFontNoPreviewTip')}
              testId="book-opt-reason-drop-cap-font"
            />
          ) : (
            <FieldReason text={t('bookOpt.dropCapTypographicOnly')} />
          )}
        </div>
      </div>

      <QSubGroup label={t('bookOpt.groupLeadIn')} off={leadIn === 'none'} testId="book-opt-group-lead-in">
        <div className={styles.grid3}>
          <div {...linkProps('leadIn', true)}>
            <QSelect<OpeningLeadIn>
              label={t('bookOpt.leadIn')}
              title={t('bookOpt.leadInHint')}
              value={leadIn}
              testId="select-lead-in"
              options={[
                { value: 'none', label: t('bookOpt.leadInOff') },
                { value: 'first_line', label: t('bookOpt.leadInFirstLine') },
                { value: 'words', label: t('bookOpt.leadInWords') },
              ]}
              onChange={(opening_lead_in) => apply('leadIn', { opening_lead_in })}
            />
          </div>
          <div {...linkProps('leadIn')}>
            <QSelect<OpeningLeadInStyle>
              label={t('bookOpt.leadInStyle')}
              title={t('bookOpt.leadInStyleHint')}
              value={layout.opening_lead_in_style}
              disabled={leadIn === 'none'}
              testId="select-lead-in-style"
              options={[
                { value: 'small_caps', label: t('bookOpt.caseSmallCaps') },
                { value: 'uppercase', label: t('bookOpt.caseUppercase') },
                { value: 'bold_uppercase', label: t('bookOpt.leadInBoldUppercase') },
              ]}
              onChange={(opening_lead_in_style) => apply('leadIn', { opening_lead_in_style })}
            />
          </div>
          <div {...linkProps('leadIn')}>
            <QNumberInput
              label={t('bookOpt.leadInWordCount')}
              title={t('bookOpt.leadInWordCountHint', {
                min: bounds.opening_lead_in_words.min,
                max: bounds.opening_lead_in_words.max,
              })}
              value={layout.opening_lead_in_words}
              min={bounds.opening_lead_in_words.min}
              max={bounds.opening_lead_in_words.max}
              step={1}
              integer
              disabled={leadIn !== 'words'}
              testId="input-lead-in-words"
              onChange={(opening_lead_in_words) => apply('leadIn', { opening_lead_in_words })}
            />
            <div className={styles.reasonSlot}>
              {leadIn !== 'words' && (
                <FieldReason
                  text={leadIn === 'none' ? t('bookOpt.leadInOffReason') : t('bookOpt.leadInWordsOnly')}
                  testId="book-opt-reason-lead-in"
                />
              )}
            </div>
          </div>
        </div>
      </QSubGroup>

      <div className={studioStyles.formGrid} style={{ alignItems: 'flex-start' }}>
        {hasOrnaments && (
          <div {...linkProps('sceneBreak')}>
            <QSelect
              label={t('bookOpt.sceneBreakOrnament')}
              title={t('bookOpt.ornamentHint')}
              testId="select-scene-break-ornament"
              value={layout.scene_break_asset ?? '__none__'}
              onChange={(val) =>
                apply('sceneBreak', { scene_break_asset: val === '__none__' ? null : val })
              }
              options={[
                { value: '__none__', label: t('bookOpt.textGlyphFallback') },
                ...ornaments.map((id) => ({ value: id, label: id })),
                ...(layout.scene_break_asset && !ornaments.includes(layout.scene_break_asset)
                  ? [{ value: layout.scene_break_asset, label: layout.scene_break_asset }]
                  : []),
              ]}
            />
          </div>
        )}

        <div {...linkProps('sceneBreak', !hasOrnamentSelected)}>
          <QInput
            label={t('typeset.sceneBreak')}
            title={t('bookOpt.sceneBreakHint')}
            value={shownSceneBreak}
            disabled={hasOrnamentSelected}
            invalid={Boolean(sceneBreakField.error)}
            testId="input-scene-break-glyph"
            onChange={(val) => {
              follow('sceneBreak');
              sceneBreakField.setDraft(val);
            }}
            onBlur={() => void sceneBreakField.commit()}
            onEnter={() => void sceneBreakField.commit()}
          />
          {sceneBreakField.error && (
            <span className={styles.fieldError} role="alert" data-testid="scene-break-glyph-error">
              {sceneBreakField.error}
            </span>
          )}
        </div>

        {hasOrnaments && (
          <div {...linkProps('sceneBreak', hasOrnamentSelected)}>
            <QNumberInput
              label={t('bookOpt.ornamentHeight')}
              title={t('bookOpt.ornamentHeightHint', {
                min: bounds.scene_break_height_mm.min,
                max: bounds.scene_break_height_mm.max,
              })}
              value={layout.scene_break_height_mm ?? bounds.scene_break_height_mm.default}
              min={bounds.scene_break_height_mm.min}
              max={bounds.scene_break_height_mm.max}
              step={1}
              disabled={!hasOrnamentSelected}
              unit={t('unit.mm')}
              testId="input-scene-break-height"
              onChange={(scene_break_height_mm) => apply('sceneBreak', { scene_break_height_mm })}
            />
          </div>
        )}
      </div>

      <div className={styles.actionRow}>
        <QButton
          variant="secondary"
          size="sm"
          icon={<Palette size={13} />}
          title={t('tip.assets')}
          testId="book-options-open-assets"
          onClick={onOpenAssets}
        >
          {t('file.manageAssets')}
        </QButton>
      </div>
    </div>
  );
}
