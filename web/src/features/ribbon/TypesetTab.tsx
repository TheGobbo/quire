import { Play, SlidersHorizontal } from '@/ui/icons';
import { useState } from 'react';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  QButton,
  QNumberInput,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import { BookOptionsDialog } from '@/features/bookOptions';

const TRIM_PRESETS = [
  { id: 'a5', labelKey: 'typeset.trimA5', w: 148, h: 210 },
  { id: 'trade', labelKey: 'typeset.trimTrade', w: 152.4, h: 228.6 },
  { id: 'pocket', labelKey: 'typeset.trimPocket', w: 110, h: 178 },
  { id: 'royal', labelKey: 'typeset.trimRoyal', w: 156, h: 234 },
] as const;

export function TypesetTab() {
  const { t } = useI18n();
  const {
    loadedStructureFonts,
    loadedAssetFonts,
    layout,
    compileState,
    structuralBusy,
    bookOptionsOpen,
    setBookOptionsOpen,
    updateTypography,
    compileActiveVolume,
  } = useStudioShallow((s) => ({
    loadedStructureFonts: s.structure?.loaded_font_families,
    loadedAssetFonts: s.localAssets?.loaded_font_families,
    layout: s.volumeSettings?.layout,
    compileState: s.compileState,
    structuralBusy: s.structuralBusy,
    bookOptionsOpen: s.bookOptionsOpen,
    setBookOptionsOpen: s.setBookOptionsOpen,
    updateTypography: s.updateTypography,
    compileActiveVolume: s.compileActiveVolume,
  }));
  const [customTrimForced, setCustomTrimForced] = useState(false);

  const disabled = !layout;

  const fontFamilies = Array.from(
    new Set([
      ...(loadedStructureFonts ?? []),
      ...(loadedAssetFonts ?? []),
      layout?.font_family ?? DEFAULT_FONT_FAMILY,
    ]),
  ).sort();

  const matchedTrimPreset = !layout
    ? 'a5'
    : (TRIM_PRESETS.find(
        (p) =>
          Math.abs(p.w - layout.trim_width_mm) < 0.6 &&
          Math.abs(p.h - layout.trim_height_mm) < 0.6,
      )?.id ?? 'custom');
  // Unloaded layout always reads as A5, so the idle ribbon never shows Custom W/H inputs.
  const currentTrimPreset = customTrimForced && layout ? 'custom' : matchedTrimPreset;

  return (
    <>
      <QToolbar
        ariaLabel={t('ribbon.tab.typeset')}
        testId="ribbon-panel-typeset"
        scrollLeftLabel={t('ribbon.scrollLeft')}
        scrollRightLabel={t('ribbon.scrollRight')}
      >
        <QToolbarGroup label={t('typeset.group.page')} disabled={disabled}>
          {/* mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::validate) */}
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
                ...TRIM_PRESETS.map((p) => ({ value: p.id, label: t(p.labelKey) })),
                { value: 'custom', label: t('common.customMm') },
              ]}
              onChange={(id) => {
                if (id === 'custom') {
                  setCustomTrimForced(true);
                  return;
                }
                setCustomTrimForced(false);
                const p = TRIM_PRESETS.find((x) => x.id === id);
                if (p) {
                  void updateTypography({ trim_width_mm: p.w, trim_height_mm: p.h });
                }
              }}
            />
            {currentTrimPreset === 'custom' && (
              // mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::validate)
              <div className={styles.ribbonRow}>
                <QNumberInput
                  ariaLabel={t('typeset.trimWidth')}
                  title={t('tip.trimWidth')}
                  value={layout?.trim_width_mm ?? 148}
                  min={50}
                  max={500}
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
                  min={50}
                  max={600}
                  step={1}
                  unit={t('unit.height')}
                  disabled={disabled}
                  testId="input-trim-height"
                  onChange={(v) => void updateTypography({ trim_height_mm: v })}
                />
              </div>
            )}
          </div>

          {/* mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::validate) */}
          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginInner')}
                title={t('tip.marginInner')}
                value={layout?.margin_inner_mm ?? 18}
                min={4}
                max={60}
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
                min={4}
                max={60}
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
                min={4}
                max={60}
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
                min={4}
                max={60}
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
          {/* mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::validate) */}
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.fontFamily')}
              title={t('tip.fontFamily')}
              value={layout?.font_family ?? DEFAULT_FONT_FAMILY}
              disabled={disabled}
              testId="select-font-family"
              minWidth={134}
              options={fontFamilies.map((f) => ({ value: f, label: f }))}
              onChange={(font_family) => void updateTypography({ font_family })}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.fontSize')}
                title={t('tip.fontSize')}
                value={layout?.font_size_pt ?? 10}
                min={6}
                max={24}
                step={0.5}
                unit={t('unit.pt')}
                disabled={disabled}
                testId="input-font-size"
                onChange={(font_size_pt) => {
                  const currentLeading = layout?.leading_pt ?? 13.5;
                  if (font_size_pt > currentLeading) {
                    const scaled = Math.min(36, Math.round(font_size_pt * 1.35 * 2) / 2);
                    void updateTypography({
                      font_size_pt,
                      leading_pt: Math.max(font_size_pt, scaled),
                    });
                  } else if (currentLeading > font_size_pt * 4) {
                    void updateTypography({
                      font_size_pt,
                      leading_pt: Math.max(font_size_pt, Math.round(font_size_pt * 1.35 * 2) / 2),
                    });
                  } else {
                    void updateTypography({ font_size_pt });
                  }
                }}
              />
              <QNumberInput
                ariaLabel={t('typeset.leading')}
                title={t('tip.leading')}
                value={layout?.leading_pt ?? 13.5}
                min={8}
                max={36}
                step={0.5}
                unit={t('unit.leading')}
                disabled={disabled}
                testId="input-leading"
                onChange={(leading_pt) => void updateTypography({ leading_pt })}
              />
              <QNumberInput
                ariaLabel={t('typeset.indent')}
                title={t('tip.indent')}
                value={layout?.indent_em ?? 1.2}
                min={0}
                max={5}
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
              title={t('tip.hyphenate')}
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
              onChange={(widow_orphan_control) => void updateTypography({ widow_orphan_control })}
            />
          </div>
          <QButton
            variant="ribbon"
            icon={<SlidersHorizontal size={17} />}
            title={t('tip.bookOptions')}
            disabled={disabled}
            testId="btn-more-typeset-options"
            onClick={() => setBookOptionsOpen(true)}
          >
            {t('typeset.bookOptions')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.compile')} disabled={disabled} pinned>
          <QButton
            variant="ribbonPrimary"
            icon={<Play size={15} />}
            title={t('tip.compileBook')}
            disabled={disabled || structuralBusy}
            busy={compileState === 'compiling'}
            testId="ribbon-compile-book"
            onClick={() => void compileActiveVolume()}
          >
            {compileState === 'compiling' ? t('typeset.compiling') : t('typeset.compileBook')}
          </QButton>
        </QToolbarGroup>
      </QToolbar>

      {bookOptionsOpen && <BookOptionsDialog fontFamilies={fontFamilies} />}
    </>
  );
}
