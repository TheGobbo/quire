import { Assets, BookPages, FileText, Palette, Play, SlidersHorizontal } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import { DEFAULT_FONT_FAMILY } from '@/client/fontSummary';
import type { NumericBound } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import { resolveDefaultBookPagesTarget } from '@/features/bookPages/bookPagesModel';
import { pageSizeLabel } from '@/features/printSummary';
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
  useToolbarContext,
} from '@/ui';
import { ribbonCmdProps } from './ribbonLabels';

const TYPE_STEP_PT = 0.5;

function leadingRange(size: number, ratio: NumericBound) {
  return { min: size * ratio.min, max: size * ratio.max };
}

/**
 * Design ribbon, the Spread view's tab: the page (size and margins, and the book's own pages), the
 * type, the paragraph, the book's options and presets, and the full typeset. Fonts & Ornaments,
 * the library that fills the font list, opens beside it.
 */
export function DesignTab({ fontFamilies }: { fontFamilies: string[] }) {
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
    setPagePaperOpen,
    setPresetDialogOpen,
    setAssetsOpen,
    setPageDesignTarget,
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
    setPagePaperOpen: s.setPagePaperOpen,
    setPresetDialogOpen: s.setPresetDialogOpen,
    setAssetsOpen: s.setAssetsOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    updateTypography: s.updateTypography,
    compileActiveVolume: s.compileActiveVolume,
  }));

  const store = useStudioStoreApi();
  const inSheet = useToolbarContext().variant === 'sheet';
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

  // The page size no longer shows on the ribbon, so its button names it.
  const pagePaperTip = layout
    ? `${t('tip.pagePaper')} · ${pageSizeLabel({ t, formatNumber }, layout)}`
    : t('tip.pagePaper');

  const openBookPages = () => {
    const s = store.getState();
    setPageDesignTarget(
      resolveDefaultBookPagesTarget({
        canvasView: s.canvasView,
        activeSpreadPage: s.activeSpreadPage,
        diagnostics: s.diagnostics,
        selectedNodeId: s.selectedNodeId,
        tree: s.structure?.tree,
      }),
    );
  };

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.design')}
      testId="ribbon-panel-design"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <QToolbarGroup label={t('design.group.page')} disabled={disabled}>
        <QButton
          variant="ribbon"
          icon={<FileText />}
          title={pagePaperTip}
          disabled={disabled}
          testId="ribbon-page-paper"
          onClick={() => setPagePaperOpen(true)}
          {...cmdLabel(t('typeset.pagePaper'))}
        />
        <QButton
          variant="ribbon"
          icon={<BookPages />}
          title={t('tip.bookPages')}
          disabled={disabled}
          testId="ribbon-book-pages"
          onClick={openBookPages}
          {...cmdLabel(t('pageDesign.dialogTitle'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('typeset.group.type')} disabled={disabled}>
        <div className={styles.ribbonCol}>
          <div className={styles.ribbonFieldAction}>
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
            <QButton
              variant="ghost"
              size={inSheet ? 'md' : 'xs'}
              icon={<Assets />}
              ariaLabel={t('file.manageAssets')}
              title={t('tip.assets')}
              disabled={disabled}
              testId="ribbon-design-fonts"
              onClick={() => setAssetsOpen(true)}
            />
          </div>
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
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('ribbon.group.book')} disabled={disabled}>
        <QButton
          variant="ribbon"
          icon={<SlidersHorizontal />}
          title={t('tip.bookOptions')}
          disabled={disabled}
          testId="btn-more-typeset-options"
          onClick={() => setBookOptionsOpen(true)}
          {...cmdLabel(t('typeset.bookOptions'))}
        />
        {/* File has the same command; both tab panels stay mounted, so each needs its own id. */}
        <QButton
          variant="ribbon"
          icon={<Palette />}
          title={t('tip.stylePresets')}
          disabled={disabled}
          testId="ribbon-design-style-presets"
          onClick={() => setPresetDialogOpen(true)}
          {...cmdLabel(t('file.stylePresets'))}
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
