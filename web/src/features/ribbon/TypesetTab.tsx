import { Play, SlidersHorizontal } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import { inchesFromMm } from '@/client/sheetPresets';
import type { NumericBound } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import { isCompileCurrent } from '@/state/store/helpers';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QButton,
  QNumberInput,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

const TYPE_STEP_PT = 0.5;
const TRIM_PRESETS = [
  { id: 'a5', labelKey: 'typeset.trimA5', w: 148, h: 210 },
  { id: 'trade', labelKey: 'typeset.trimTrade', w: 152.4, h: 228.6 },
  { id: 'pocket', labelKey: 'typeset.trimPocket', w: 110, h: 178 },
  { id: 'royal', labelKey: 'typeset.trimRoyal', w: 156, h: 234 },
] as const;

function leadingRange(size: number, ratio: NumericBound) {
  return { min: size * ratio.min, max: size * ratio.max };
}

export function TypesetTab({ fontFamilies }: { fontFamilies: string[] }) {
  const { locale, t, formatNumber } = useI18n();
  const cmdLabel = (label: string) => ribbonCmdProps(label, locale);
  const {
    projectGen,
    volumeId,
    layout,
    language,
    bounds,
    compileState,
    compileCurrent,
    structuralBusy,
    setBookOptionsOpen,
    updateTypography,
    compileActiveVolume,
  } = useStudioShallow((s) => ({
    projectGen: s.projectGen,
    volumeId: s.activeVolumeId,
    layout: s.volumeSettings?.layout,
    language: s.volumeSettings?.language,
    bounds: s.volumeSettings?.bounds.layout,
    compileState: s.compileState,
    compileCurrent: isCompileCurrent(s),
    structuralBusy: s.structuralBusy,
    setBookOptionsOpen: s.setBookOptionsOpen,
    updateTypography: s.updateTypography,
    compileActiveVolume: s.compileActiveVolume,
  }));
  const [customTrim, setCustomTrim] = useState<{ projectGen: number; volumeId: number } | null>(null);

  const store = useStudioStoreApi();
  const adjustmentSeq = useRef(0);
  const [noticeId, setNoticeId] = useState<number>();
  useEffect(() => () => {
    adjustmentSeq.current += 1;
  }, [projectGen, volumeId]);

  // Undo, a manual leading change or a new book retires the previous adjustment notice.
  useEffect(() => () => {
    if (noticeId !== undefined) store.getState().dismissToast(noticeId);
  }, [store, noticeId, projectGen, volumeId, layout?.leading_pt]);

  const changeFontSize = async (font_size_pt: number) => {
    const current = store.getState();
    const settings = current.volumeSettings;
    if (!settings || current.projectGen !== projectGen || settings.volume_id !== volumeId) return;
    const ratio = settings.bounds.layout.leading_ratio;
    const { min, max } = leadingRange(font_size_pt, ratio);
    if (settings.layout.leading_pt >= min && settings.layout.leading_pt <= max) {
      await updateTypography({ font_size_pt });
      return;
    }

    const scaled = Math.round(font_size_pt * ratio.default / TYPE_STEP_PT) * TYPE_STEP_PT;
    const leading_pt = Math.max(min, Math.min(max, scaled));
    const seq = ++adjustmentSeq.current;
    if (!await updateTypography({ font_size_pt, leading_pt })) return;
    const after = store.getState();
    if (
      seq !== adjustmentSeq.current || after.projectGen !== projectGen ||
      after.activeVolumeId !== volumeId || after.volumeSettings?.layout.leading_pt !== leading_pt
    ) return;
    const message = t('toast.leadingAdjusted');
    after.pushToast('neutral', message);
    setNoticeId(store.getState().toasts.find(
      (toast) => toast.tone === 'neutral' && toast.message === message,
    )?.id);
  };

  // Keep the absolute grid origin. Clamping to a size-dependent range would silently
  // change typed leading and shift half-point steps on fractional body sizes.
  let leadingTip = t('tip.leading');
  if (layout && bounds) {
    const { min, max } = leadingRange(layout.font_size_pt, bounds.leading_ratio);
    if (Number(min.toFixed(3)) === min && Number(max.toFixed(3)) === max) {
      leadingTip += ` · ${formatNumber(min, 3)}–${formatNumber(max, 3)} ${t('unit.pt')}`;
    }
  }

  const disabled = !layout;

  const matchedTrimPreset = !layout
    ? 'a5'
    : (TRIM_PRESETS.find(
        (p) => p.w === layout.trim_width_mm && p.h === layout.trim_height_mm,
      )?.id ?? 'custom');
  // Unloaded layout always reads as A5, so the idle ribbon never shows Custom W/H inputs.
  const currentTrimPreset =
    layout && customTrim?.projectGen === projectGen && customTrim.volumeId === volumeId
      ? 'custom'
      : matchedTrimPreset;

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.typeset')}
      testId="ribbon-panel-typeset"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
        <QToolbarGroup label={t('typeset.group.page')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.trimPreset')}
              title={t('tip.trimPreset')}
              value={currentTrimPreset}
              disabled={disabled}
              testId="select-trim-preset"
              fitOptions
              options={[
                ...TRIM_PRESETS.map(({ id, labelKey, w, h }) => ({
                  value: id,
                  label: t(labelKey, {
                    w: formatNumber(w),
                    h: formatNumber(h),
                    inchW: formatNumber(inchesFromMm(w), 2),
                    inchH: formatNumber(inchesFromMm(h), 2),
                  }),
                })),
                { value: 'custom', label: t('common.customMm') },
              ]}
              onChange={(id) => {
                if (id === 'custom') {
                  setCustomTrim({ projectGen, volumeId });
                  return;
                }
                setCustomTrim(null);
                const p = TRIM_PRESETS.find((x) => x.id === id);
                if (p) {
                  void updateTypography({ trim_width_mm: p.w, trim_height_mm: p.h });
                }
              }}
            />
            {currentTrimPreset === 'custom' && (
              <div className={`${styles.ribbonRow} ${styles.ribbonTrimPair}`}>
                <QNumberInput
                  ariaLabel={t('common.width')}
                  title={t('tip.trimWidth')}
                  value={layout?.trim_width_mm ?? 148}
                  min={bounds?.trim_width_mm.min}
                  max={bounds?.trim_width_mm.max}
                  step={1}
                  unit={t('unit.width')}
                  disabled={disabled}
                  testId="input-trim-width"
                  onChange={(v) => void updateTypography({ trim_width_mm: v })}
                />
                <QNumberInput
                  ariaLabel={t('typeset.trimHeight')}
                  title={t('tip.trimHeight')}
                  value={layout?.trim_height_mm ?? 210}
                  min={bounds?.trim_height_mm.min}
                  max={bounds?.trim_height_mm.max}
                  step={1}
                  unit={t('unit.height')}
                  disabled={disabled}
                  testId="input-trim-height"
                  onChange={(v) => void updateTypography({ trim_height_mm: v })}
                />
              </div>
            )}
          </div>

          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginInner')}
                title={t('tip.marginInner')}
                value={layout?.margin_inner_mm ?? 18}
                min={bounds?.margin_inner_mm.min}
                max={bounds?.margin_inner_mm.max}
                step={0.5}
                unit={t('unit.inner')}
                disabled={disabled}
                testId="input-margin-inner"
                onChange={(v) => void updateTypography({ margin_inner_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginOuter')}
                title={t('tip.marginOuter')}
                value={layout?.margin_outer_mm ?? 14}
                min={bounds?.margin_outer_mm.min}
                max={bounds?.margin_outer_mm.max}
                step={0.5}
                unit={t('unit.outer')}
                disabled={disabled}
                testId="input-margin-outer"
                onChange={(v) => void updateTypography({ margin_outer_mm: v })}
              />
            </div>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginTop')}
                title={t('tip.marginTop')}
                value={layout?.margin_top_mm ?? 16}
                min={bounds?.margin_top_mm.min}
                max={bounds?.margin_top_mm.max}
                step={0.5}
                unit={t('unit.top')}
                disabled={disabled}
                testId="input-margin-top"
                onChange={(v) => void updateTypography({ margin_top_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginBottom')}
                title={t('tip.marginBottom')}
                value={layout?.margin_bottom_mm ?? 18}
                min={bounds?.margin_bottom_mm.min}
                max={bounds?.margin_bottom_mm.max}
                step={0.5}
                unit={t('unit.bottom')}
                disabled={disabled}
                testId="input-margin-bottom"
                onChange={(v) => void updateTypography({ margin_bottom_mm: v })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.type')} disabled={disabled}>
          <div className={`${styles.ribbonCol} ${styles.ribbonTypeFields}`}>
            <QSelect
              compact
              userText
              ariaLabel={t('typeset.fontFamily')}
              title={t('tip.fontFamily')}
              value={layout?.font_family ?? DEFAULT_FONT_FAMILY}
              disabled={disabled}
              testId="select-font-family"
              options={fontFamilies.map((f) => ({ value: f, label: f }))}
              onChange={(font_family) => void updateTypography({ font_family })}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.fontSize')}
                title={t('tip.fontSize')}
                value={layout?.font_size_pt ?? 10}
                min={bounds?.font_size_pt.min}
                max={bounds?.font_size_pt.max}
                step={TYPE_STEP_PT}
                unit={t('unit.pt')}
                disabled={disabled}
                testId="input-font-size"
                onChange={(v) => void changeFontSize(v)}
              />
              <QNumberInput
                ariaLabel={t('typeset.leading')}
                title={leadingTip}
                value={layout?.leading_pt ?? 13.5}
                min={bounds?.leading_pt.min}
                max={bounds?.leading_pt.max}
                step={TYPE_STEP_PT}
                unit={t('unit.leading')}
                disabled={disabled}
                testId="input-leading"
                onChange={(leading_pt) => {
                  adjustmentSeq.current += 1;
                  void updateTypography({ leading_pt });
                }}
              />
              <QNumberInput
                ariaLabel={t('typeset.indent')}
                title={t('tip.indent')}
                value={layout?.indent_em ?? 1.2}
                min={bounds?.indent_em.min}
                max={bounds?.indent_em.max}
                step={0.2}
                unit={t('unit.indent')}
                disabled={disabled}
                testId="input-indent"
                onChange={(indent_em) => void updateTypography({ indent_em })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.paragraph')} disabled={disabled}>
          <div className={styles.ribbonStack}>
            <QSwitch
              label={t('typeset.justify')}
              title={t('tip.justify')}
              checked={layout?.justify ?? true}
              disabled={disabled}
              testId="switch-justify"
              onChange={(justify) => void updateTypography({ justify })}
            />
            <QSwitch
              label={t('typeset.hyphenate')}
              title={
                language && !language.hyphenates
                  ? t('bookOpt.languageNoHyphensTip', {
                      language: languageName(language.typeset, locale),
                    })
                  : t('tip.hyphenate')
              }
              checked={layout?.hyphenate ?? true}
              disabled={disabled}
              testId="switch-hyphenate"
              onChange={(hyphenate) => void updateTypography({ hyphenate })}
            />
            <QSwitch
              label={t('typeset.widowControl')}
              title={t('tip.widowControl')}
              checked={layout?.widow_orphan_control ?? true}
              disabled={disabled}
              testId="switch-widow-control"
              tutorialTarget="switch-widow-control"
              onChange={(widow_orphan_control) => void updateTypography({ widow_orphan_control })}
            />
          </div>
          <QButton
            variant="ribbon"
            icon={<SlidersHorizontal />}
            title={t('tip.bookOptions')}
            disabled={disabled}
            testId="btn-more-typeset-options"
            onClick={() => setBookOptionsOpen(true)}
            {...cmdLabel(t('typeset.bookOptions'))}
          />
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.compile')} disabled={disabled} pinned sheetFooterOnly>
          <QButton
            variant="ribbonPrimary"
            sheetFooter
            icon={<Play />}
            title={compileCurrent ? t('common.upToDate') : t('tip.compileBook')}
            disabled={disabled || structuralBusy || compileCurrent}
            busy={compileState === 'compiling'}
            testId="ribbon-compile-book"
            onClick={() => void compileActiveVolume()}
            {...cmdLabel(compileState === 'compiling' ? t('typeset.compiling') : t('typeset.compileBook'))}
          />
        </QToolbarGroup>
      </QToolbar>
  );
}
