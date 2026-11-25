import { Eye, Play, SlidersHorizontal } from '@/ui/icons';
import { useState } from 'react';
import type {
  ChapterHeadingStyle,
  ChapterStart,
  FolioPosition,
  PageDirection,
  TocStyle,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QButton,
  QDialog,
  QInput,
  QNumberInput,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

const TRIM_PRESETS = [
  { id: 'a5', label: 'A5 (148 × 210 mm)', w: 148, h: 210 },
  { id: 'trade', label: 'Trade 6×9" (152 × 229 mm)', w: 152.4, h: 228.6 },
  { id: 'pocket', label: 'Pocket (110 × 178 mm)', w: 110, h: 178 },
  { id: 'royal', label: 'Royal (156 × 234 mm)', w: 156, h: 234 },
] as const;

export function TypesetTab() {
  const { t } = useI18n();
  const {
    structure,
    volumeSettings,
    localAssets,
    compileState,
    updateTypography,
    previewCurrentChapter,
    compileActiveVolume,
  } = useStudio();
  const [craftModalOpen, setCraftModalOpen] = useState(false);

  const layout = volumeSettings?.layout;
  const toc = volumeSettings?.toc;
  const disabled = !layout;

  const fontFamilies = Array.from(
    new Set([
      ...(structure?.loaded_font_families ?? []),
      ...(localAssets?.loaded_font_families ?? []),
      layout?.font_family ?? 'Liberation Serif',
    ]),
  ).sort();

  const currentTrimPreset =
    TRIM_PRESETS.find(
      (p) =>
        layout &&
        Math.abs(p.w - layout.trim_width_mm) < 0.6 &&
        Math.abs(p.h - layout.trim_height_mm) < 0.6,
    )?.id ?? 'custom';

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.typeset')} testId="ribbon-panel-typeset">
        <QToolbarGroup label={t('typeset.group.trim')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.trimPreset')}
              value={currentTrimPreset}
              disabled={disabled}
              testId="select-trim-preset"
              minWidth={136}
              options={[
                ...TRIM_PRESETS.map((p) => ({ value: p.id, label: p.label })),
                { value: 'custom', label: 'Custom mm' },
              ]}
              onChange={(id) => {
                const p = TRIM_PRESETS.find((x) => x.id === id);
                if (p) {
                  void updateTypography({ trim_width_mm: p.w, trim_height_mm: p.h });
                }
              }}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.trimWidth')}
                value={layout?.trim_width_mm ?? 148}
                min={50}
                max={500}
                step={1}
                unit="W"
                width={44}
                disabled={disabled}
                testId="input-trim-width"
                onChange={(v) => void updateTypography({ trim_width_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.trimHeight')}
                value={layout?.trim_height_mm ?? 210}
                min={50}
                max={600}
                step={1}
                unit="H"
                width={44}
                disabled={disabled}
                testId="input-trim-height"
                onChange={(v) => void updateTypography({ trim_height_mm: v })}
              />
            </div>
          </div>

          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginInner')}
                value={layout?.margin_inner_mm ?? 18}
                min={4}
                max={60}
                step={0.5}
                unit="In"
                width={42}
                disabled={disabled}
                testId="input-margin-inner"
                onChange={(v) => void updateTypography({ margin_inner_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginOuter')}
                value={layout?.margin_outer_mm ?? 14}
                min={4}
                max={60}
                step={0.5}
                unit="Out"
                width={42}
                disabled={disabled}
                testId="input-margin-outer"
                onChange={(v) => void updateTypography({ margin_outer_mm: v })}
              />
            </div>
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.marginTop')}
                value={layout?.margin_top_mm ?? 16}
                min={4}
                max={60}
                step={0.5}
                unit="Top"
                width={42}
                disabled={disabled}
                testId="input-margin-top"
                onChange={(v) => void updateTypography({ margin_top_mm: v })}
              />
              <QNumberInput
                ariaLabel={t('typeset.marginBottom')}
                value={layout?.margin_bottom_mm ?? 18}
                min={4}
                max={60}
                step={0.5}
                unit="Bot"
                width={42}
                disabled={disabled}
                testId="input-margin-bottom"
                onChange={(v) => void updateTypography({ margin_bottom_mm: v })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.typeface')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect
              compact
              ariaLabel={t('typeset.fontFamily')}
              value={layout?.font_family ?? 'Liberation Serif'}
              disabled={disabled}
              testId="select-font-family"
              minWidth={134}
              options={fontFamilies.map((f) => ({ value: f, label: f }))}
              onChange={(font_family) => void updateTypography({ font_family })}
            />
            <div className={styles.ribbonRow}>
              <QNumberInput
                ariaLabel={t('typeset.fontSize')}
                value={layout?.font_size_pt ?? 10}
                min={6}
                max={24}
                step={0.5}
                unit="pt"
                width={42}
                disabled={disabled}
                testId="input-font-size"
                onChange={(font_size_pt) => void updateTypography({ font_size_pt })}
              />
              <QNumberInput
                ariaLabel={t('typeset.leading')}
                value={layout?.leading_pt ?? 13.5}
                min={8}
                max={36}
                step={0.5}
                unit="ld"
                width={42}
                disabled={disabled}
                testId="input-leading"
                onChange={(leading_pt) => void updateTypography({ leading_pt })}
              />
              <QNumberInput
                ariaLabel={t('typeset.indent')}
                value={layout?.indent_em ?? 1.2}
                min={0}
                max={5}
                step={0.2}
                unit="em"
                width={40}
                disabled={disabled}
                testId="input-indent"
                onChange={(indent_em) => void updateTypography({ indent_em })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.chapters')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <div className={styles.ribbonRow}>
              <QSelect<ChapterStart>
                compact
                ariaLabel={t('typeset.chapterStart')}
                value={layout?.chapter_start ?? 'recto'}
                disabled={disabled}
                testId="select-chapter-start"
                minWidth={108}
                options={[
                  { value: 'recto', label: t('typeset.chapterStartRecto') },
                  { value: 'next_page', label: t('typeset.chapterStartNext') },
                  { value: 'same_page', label: t('typeset.chapterStartSame') },
                ]}
                onChange={(chapter_start) => void updateTypography({ chapter_start })}
              />
              <QSelect<PageDirection>
                compact
                ariaLabel={t('typeset.direction')}
                value={layout?.page_direction ?? 'ltr'}
                disabled={disabled}
                testId="select-page-direction"
                minWidth={118}
                options={[
                  { value: 'ltr', label: t('typeset.dirLtr') },
                  { value: 'rtl', label: t('typeset.dirRtl') },
                ]}
                onChange={(dir) =>
                  void updateTypography({ page_direction: dir, text_direction: dir })
                }
              />
            </div>
            <div className={styles.ribbonRow}>
              <QSwitch
                label={t('typeset.justify')}
                checked={layout?.justify ?? true}
                disabled={disabled}
                testId="switch-justify"
                onChange={(justify) => void updateTypography({ justify })}
              />
              <QSwitch
                label={t('typeset.hyphenate')}
                checked={layout?.hyphenate ?? true}
                disabled={disabled}
                testId="switch-hyphenate"
                onChange={(hyphenate) => void updateTypography({ hyphenate })}
              />
              <QSwitch
                label={t('typeset.runningHeaders')}
                checked={layout?.running_headers ?? true}
                disabled={disabled}
                testId="switch-headers"
                onChange={(running_headers) => void updateTypography({ running_headers })}
              />
            </div>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.ornaments')} disabled={disabled}>
          <div className={styles.ribbonCol}>
            <QSelect<FolioPosition>
              compact
              ariaLabel={t('typeset.folioPosition')}
              value={layout?.folio_position ?? 'bottom_center'}
              disabled={disabled}
              testId="select-folio-position"
              minWidth={118}
              options={[
                { value: 'bottom_center', label: t('typeset.folioBottomCenter') },
                { value: 'bottom_outer', label: t('typeset.folioBottomOuter') },
                { value: 'top_outer', label: t('typeset.folioTopOuter') },
              ]}
              onChange={(folio_position) => void updateTypography({ folio_position })}
            />
            <QButton
              variant="secondary"
              size="xs"
              icon={<SlidersHorizontal size={12} />}
              disabled={disabled}
              testId="btn-more-typeset-options"
              onClick={() => setCraftModalOpen(true)}
            >
              {t('typeset.moreOptions')}
            </QButton>
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('typeset.group.compile')} disabled={disabled}>
          <QButton
            variant="ribbon"
            icon={<Eye size={17} />}
            disabled={disabled}
            testId="ribbon-quick-preview"
            onClick={() => void previewCurrentChapter()}
          >
            {t('typeset.quickPreview')}
          </QButton>
          <QButton
            variant="primary"
            size="md"
            icon={<Play size={15} />}
            disabled={disabled || compileState === 'compiling'}
            testId="ribbon-compile-book"
            onClick={compileActiveVolume}
          >
            {compileState === 'compiling' ? t('typeset.compiling') : t('typeset.compileBook')}
          </QButton>
        </QToolbarGroup>
      </QToolbar>

      {/* TOC, Heading Style, Title Page, Scene Break & Drop Caps Modal */}
      <QDialog
        open={craftModalOpen}
        onOpenChange={setCraftModalOpen}
        title={t('typeset.group.ornaments')}
        testId="typeset-craft-dialog"
      >
        {layout && toc && (
          <>
            <div className={styles.formGrid}>
              <QSelect<ChapterHeadingStyle>
                label={t('typeset.headingStyle')}
                value={layout.chapter_heading_style}
                onChange={(chapter_heading_style) =>
                  void updateTypography({ chapter_heading_style })
                }
                options={[
                  { value: 'centered', label: t('typeset.headingCentered') },
                  { value: 'left', label: t('typeset.headingLeft') },
                  { value: 'ornamental', label: t('typeset.headingOrnamental') },
                ]}
              />
              <QInput
                label={t('typeset.sceneBreak')}
                value={layout.scene_break_glyph}
                onChange={(scene_break_glyph) => void updateTypography({ scene_break_glyph }, false)}
              />
            </div>

            <div className={styles.formRow}>
              <QSwitch
                label={t('typeset.titlePage')}
                checked={layout.include_title_page}
                onChange={(include_title_page) => void updateTypography({ include_title_page })}
              />
              <QSwitch
                label={t('typeset.toc')}
                checked={toc.enabled}
                testId="switch-toc-enabled"
                onChange={(enabled) => void updateTypography({ toc: { enabled } })}
              />
            </div>

            {toc.enabled && (
              <div className={styles.formGrid}>
                <QInput
                  label={t('typeset.tocTitle')}
                  value={toc.title}
                  onChange={(title) => void updateTypography({ toc: { title } }, false)}
                />
                <QSelect<TocStyle>
                  label={t('typeset.tocStyle')}
                  value={toc.style}
                  onChange={(style) => void updateTypography({ toc: { style } })}
                  options={[
                    { value: 'classic', label: 'Classic (leaders)' },
                    { value: 'clean', label: 'Clean' },
                    { value: 'compact', label: 'Compact' },
                  ]}
                />
                <QNumberInput
                  label={t('typeset.tocDepth')}
                  value={toc.depth}
                  min={1}
                  max={3}
                  step={1}
                  onChange={(depth) => void updateTypography({ toc: { depth } })}
                />
              </div>
            )}

            <div className={styles.formGrid}>
              <QSelect<'none' | 'typographic'>
                label={t('typeset.dropCap')}
                value={layout.drop_cap.mode === 'typographic' ? 'typographic' : 'none'}
                onChange={(mode) =>
                  void updateTypography({
                    drop_cap:
                      mode === 'typographic'
                        ? { mode: 'typographic', lines: 3, gap_mm: 2.0 }
                        : { mode: 'none' },
                  })
                }
                options={[
                  { value: 'none', label: t('typeset.dropCapNone') },
                  { value: 'typographic', label: t('typeset.dropCapTypographic') },
                ]}
              />
              {localAssets && localAssets.ornaments.length > 0 && (
                <QSelect
                  label="Scene-break ornament asset"
                  value={layout.scene_break_asset ?? '__none__'}
                  onChange={(val) =>
                    void updateTypography({
                      scene_break_asset: val === '__none__' ? null : val,
                    })
                  }
                  options={[
                    { value: '__none__', label: t('common.none') },
                    ...localAssets.ornaments.map((id) => ({ value: id, label: id })),
                  ]}
                />
              )}
            </div>
          </>
        )}
      </QDialog>
    </>
  );
}
