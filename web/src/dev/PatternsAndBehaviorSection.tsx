import { useLayoutEffect, useRef, useState } from 'react';
import type { ImpositionPatch, ImpositionSpec, ImpositionSummary } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { CanvasPill, PillDivider, ZoomControls } from '@/features/canvas/CanvasPill';
import { useFitZoom } from '@/features/canvas/canvasHooks';
import { FormatGuideDialog } from '@/features/panels/FormatGuideDialog';
import optStyles from '@/ui/options/options.module.css';
import { PrinterControls } from '@/features/ribbon/PrinterControls';
import { ribbonCmdProps } from '@/features/ribbon/ribbonLabels';
import { SheetControls } from '@/features/ribbon/SheetControls';
import { trimClearanceLabels } from '@/features/printSummary';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import type { RibbonTabId } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QNumberInput,
  QScrollCue,
  QSectionHeading,
  QSegmentedControl,
  QSelect,
  QSeparator,
  QSlider,
  QSwitch,
  QTabs,
  QTabsList,
  QTabsTab,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
  useHorizontalScrollEdges,
  useMediaQuery,
  useVerticalScrollEdges,
  type ToastNotice,
} from '@/ui';
import {
  BookOpen,
  ChevronLeft,
  ChevronRight,
  Creep,
  FileDown,
  FileEdit,
  FileText,
  FolderOpen,
  Layers,
  OrientLandscape,
  OrientPortrait,
  PanelLeft,
  Printer,
  RotateCcw,
  More,
  SheetFold,
  Type,
} from '@/ui/icons';
import { QMenu } from '@/ui/QMenu';
import { QPopover } from '@/ui/QPopover';
import styles from './KitchenSink.module.css';
import { sampleText, toolbarStyle, type KitchenCase } from './kitchenCase';

type ContainerPreset = 'desktop' | 'compact' | 'phone';
type PreviewDemoTab = 'signatures' | 'sheet' | 'duplex' | 'creep';
type ViewDemoMode = 'edit' | 'spread' | 'imposed';

const INITIAL_IMP: ImpositionSpec = {
  sheet_width_mm: 297,
  sheet_height_mm: 210,
  format: 'quarto',
  sheets_per_signature: 4,
  balance_signatures: true,
  uniform_signatures: false,
  custom_signatures: null,
  flip_edge: 'short_edge',
  duplex_mode: 'duplex',
  reverse_manual_backs: false,
  creep_mm: 0.45,
  creep_mode: 'manual',
  back_offset_x_mm: 0,
  back_offset_y_mm: 0,
  print_offset_x_mm: 0,
  print_offset_y_mm: 0,
  printer_checked: false,
  sheet_margin_mm: 5,
  scaling_mode: 'fit',
  page_positioning: 'spine_aligned',
  fold_marks: true,
  trim_marks: true,
  collation_marks: true,
  spine_bounds_marks: false,
  mark_tone: 'dark_gray',
  mark_line_style: 'solid',
  sewing_marks: { mode: 'none', stations: 4, margin_mm: 12, tape_width_mm: 0, style: 'tick' },
  page_direction: 'ltr',
  blank_placement: 'all_at_back',
  front_flyleaves: 0,
  back_flyleaves: 0,
  page_range: null,
  source_rotation: 'none',
};

const DEMO_IMP_SUMMARY: ImpositionSummary = {
  pages_per_sheet: 8,
  spine_fold_layers: 2,
  max_sewing_stations: 12,
  back_needs_180: false,
  centerfold_is_back: true,
  vertical_fold_fracs: [0.5],
  horizontal_fold_fracs: [0.5],
  trim_suppressed: true,
  trim_clearance_mm: 0,
  trim_min_margin_mm: 5,
  spine_bounds_suppressed: false,
  suggested_creep_mm: 0.63,
  effective_creep_mm: 0.45,
  creep_step_mm: 0.15,
  page_scale: 1,
  page_room_width_mm: 143.5,
  page_room_height_mm: 100,
  source_turn_suggestion: null,
};

const INITIAL_DIALOG_DRAFT = {
  note: 'Edition draft',
  preset: 'a4',
  margin: 12,
};

export interface PatternsAndBehaviorSectionProps {
  replay?: KitchenCase;
  onRaiseToast: (tone: ToastNotice['tone'], message: string, withAction?: boolean) => void;
}

export function PatternsAndBehaviorSection({ onRaiseToast, replay }: PatternsAndBehaviorSectionProps) {
  const { locale, t, tp, formatNumber } = useI18n();
  const notice = replay?.sample === 'notices' ? replay : undefined;
  const count = notice?.count;
  const pages = count === undefined ? '' : formatNumber(count, 0);

  // Container-driven specimen state (QToolbar <540px unpin, CanvasPill container query, QSegmentedControl fit)
  const narrowViewport = useMediaQuery('(max-width: 560px)');
  const [containerWidth, setContainerWidth] = useState<ContainerPreset>('desktop');
  const compactRibbonTabs = containerWidth === 'phone' || narrowViewport;
  const [ribbonTab, setRibbonTab] = useState<RibbonTabId>('print');
  const [previewTab, setPreviewTab] = useState<PreviewDemoTab>('sheet');
  const [viewMode, setViewMode] = useState<ViewDemoMode>('spread');
  const [imp, setImp] = useState<ImpositionSpec>(INITIAL_IMP);
  const [pillPage, setPillPage] = useState(1);
  const [pillGuides, setPillGuides] = useState(true);
  const zoomState = useFitZoom();

  const trimWhy = imp.trim_marks && DEMO_IMP_SUMMARY.trim_suppressed
    ? t('impose.trimSuppressed', trimClearanceLabels(formatNumber, DEMO_IMP_SUMMARY))
    : null;
  const patchImp = (patch: ImpositionPatch) => {
    setImp((prev) => ({
      ...prev,
      ...(patch.sheet_width_mm !== undefined ? { sheet_width_mm: patch.sheet_width_mm } : {}),
      ...(patch.sheet_height_mm !== undefined ? { sheet_height_mm: patch.sheet_height_mm } : {}),
      ...(patch.format !== undefined ? { format: patch.format } : {}),
      ...(patch.fold_marks !== undefined ? { fold_marks: patch.fold_marks } : {}),
      ...(patch.trim_marks !== undefined ? { trim_marks: patch.trim_marks } : {}),
      ...(patch.collation_marks !== undefined ? { collation_marks: patch.collation_marks } : {}),
    }));
  };

  // Segmented pairs
  const [orientation, setOrientation] = useState<'portrait' | 'landscape'>('landscape');
  const [creepMode, setCreepMode] = useState<'manual' | 'auto'>('manual');
  const [creepMm, setCreepMm] = useState(0.45);

  // Core input controls (keyboard / wheel / disabled parity)
  const [titleText, setTitleText] = useState(
    notice?.text === 'token' ? sampleText.token : 'The Canterville Ghost',
  );
  const [sheetPreset, setSheetPreset] = useState('a4');
  const [marginMm, setMarginMm] = useState(12);
  const [sliderScale, setSliderScale] = useState(100);
  const [checkEnabled, setCheckEnabled] = useState(true);
  const [matchCase, setMatchCase] = useState(false);

  // Scroll cues
  const [scrollBodyEl, setScrollBodyEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom } = useVerticalScrollEdges(scrollBodyEl);
  const chipStripRef = useRef<HTMLDivElement | null>(null);
  const chipEdges = useHorizontalScrollEdges(chipStripRef, containerWidth);

  // Live QDialog dirty-guard bench (dirty strictly derived from draft vs saved state)
  const [dialogOpen, setDialogOpen] = useState(false);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [guideOpen, setGuideOpen] = useState(false);
  const [savedDraft, setSavedDraft] = useState(INITIAL_DIALOG_DRAFT);
  const [draft, setDraft] = useState(INITIAL_DIALOG_DRAFT);
  const [dirty, setDirty, isDirty] = useDirtyState(false);
  const toastTelemetryRef = useRef<HTMLSpanElement | null>(null);

  const updateDraft = (next: typeof INITIAL_DIALOG_DRAFT) => {
    setDraft(next);
    setDirty(
      next.note !== savedDraft.note ||
        next.preset !== savedDraft.preset ||
        next.margin !== savedDraft.margin,
    );
  };

  const dirtyGuard = useDirtyGuard(
    dirty,
    () => {
      setDraft(savedDraft);
      setDirty(false);
    },
    isDirty,
  );

  // Live readout of real computed --q-toast-lift, the stack's place over a dialog, and data-q-dialog-open.
  useLayoutEffect(() => {
    const out = toastTelemetryRef.current;
    if (!out) return;
    const sync = () => {
      const stack = document.querySelector<HTMLElement>('[data-testid="toast-stack"]');
      if (!stack || stack.children.length === 0) {
        out.textContent = 'toasts: 0 · lift: 0px · dock: none';
        return;
      }
      const visible = Array.from(stack.children).filter(
        (c) => getComputedStyle(c).display !== 'none',
      ).length;
      const lift = stack.style.getPropertyValue('--q-toast-lift').trim() || '0px';
      const outside = stack.getAttribute('data-q-toast-docked');
      const dock = outside
        ? `${outside} the dialog`
        : stack.hasAttribute('data-q-toast-lane')
          ? 'in the footer row'
          : stack.hasAttribute('data-q-toast-docked')
            ? 'over the dialog body'
            : 'none';
      const inDialog = stack.hasAttribute('data-q-dialog-open');
      out.textContent = `toasts: ${visible}/${stack.children.length} visible · lift: ${lift} · dock: ${dock}${inDialog ? ' · dialog' : ''}`;
    };
    sync();
    const observer = new MutationObserver(sync);
    const stack = document.querySelector('[data-testid="toast-stack"]');
    if (stack) observer.observe(stack, { attributes: true, childList: true });
    window.addEventListener('resize', sync);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', sync);
    };
  }, [dialogOpen]);

  const containerClass =
    containerWidth === 'phone'
      ? styles.viewportPhone
      : containerWidth === 'compact'
        ? styles.viewportCompact
        : styles.viewportDesktop;

  const pillZoom = zoomState.mode === 'width' ? 1.15 : zoomState.zoom;

  return (
    <section id="patterns" className={styles.card} data-testid="ks-patterns-section">
      <div className={styles.sectionHeaderRow}>
        <div className={styles.sectionHeaderGrow}>
          <QSectionHeading ruled as="h2" icon={<PanelLeft size={15} aria-hidden="true" />}>
            Core Q* Patterns &amp; Interaction Lab
          </QSectionHeading>
        </div>
        <QSegmentedControl<ContainerPreset>
          ariaLabel="Container width simulator"
          value={containerWidth}
          testId="ks-viewport-sim"
          onChange={setContainerWidth}
          options={[
            { value: 'desktop', label: 'Wide 100%' },
            { value: 'compact', label: 'Compact 500px' },
            { value: 'phone', label: 'Narrow 350px' },
          ]}
        />
      </div>

      <div className={styles.patternGrid}>
        {/* Container-Responsive Shell: S2 Headers, QTabs, QToolbar, CanvasPill, QSegmentedControl fit */}
        <div className={`${styles.patternBox} ${styles.patternBoxFull}`}>
          <div className={styles.kicker}>
            <span>Container-Responsive Chrome: Ribbon Toolbar, Canvas Pill &amp; Fit Tabs</span>
            <span className={styles.kickerNote}>
              {containerWidth === 'desktop'
                ? 'Wide: Print Output pinned outside track, full pill labels, fit tabs expanded'
                : containerWidth === 'compact'
                  ? '500px (<540px): QToolbar unpins trailing group into scroll track; CanvasPill hides labels'
                  : '350px: compact QTabsList, scrolled QToolbar & CanvasPill, fit tabs collapse when labels exceed width'}
            </span>
          </div>

          <div className={`${styles.viewportFrame} ${containerClass}`} data-testid="ks-viewport-frame">
            <div className={styles.sectionHeaderRow}>
              <div className={styles.sectionHeaderGrow}>
                <QSectionHeading ruled icon={<Layers size={15} aria-hidden="true" />}>
                  {t('impose.section.signatures')} (S2 ruled)
                </QSectionHeading>
              </div>
              <QSectionHeading>{t('settings.appearance')} (unruled)</QSectionHeading>
            </div>

            <div className={styles.tabBarSurface}>
              <QTabs<RibbonTabId> value={ribbonTab} onChange={setRibbonTab} testId="ks-ribbon-tabs">
                <QTabsList
                  compact={compactRibbonTabs}
                  ariaLabel={t('ribbon.tabsAria')}
                  scrollKey={`${containerWidth}:${narrowViewport}`}
                >
                  <QTabsTab
                    value="file"
                    icon={<FolderOpen size={15} />}
                    ariaLabel={t('ribbon.tab.file')}
                    title={compactRibbonTabs ? t('ribbon.tab.file') : undefined}
                  >
                    {t('ribbon.tab.file')}
                  </QTabsTab>
                  <QTabsTab
                    value="manuscript"
                    icon={<FileEdit size={15} />}
                    ariaLabel={t('ribbon.tab.manuscript')}
                    title={compactRibbonTabs ? t('ribbon.tab.manuscript') : undefined}
                  >
                    {t('ribbon.tab.manuscript')}
                  </QTabsTab>
                  <QTabsTab
                    value="design"
                    icon={<Type size={15} />}
                    ariaLabel={t('ribbon.tab.design')}
                    title={compactRibbonTabs ? t('ribbon.tab.design') : undefined}
                  >
                    {t('ribbon.tab.design')}
                  </QTabsTab>
                  <QTabsTab
                    value="print"
                    icon={<Printer size={15} />}
                    ariaLabel={t('ribbon.tab.print')}
                    title={compactRibbonTabs ? t('ribbon.tab.print') : undefined}
                  >
                    {t('ribbon.tab.print')}
                  </QTabsTab>
                </QTabsList>
              </QTabs>
            </div>

            {/* Real production QToolbar + SheetControls (after a full command) + PrinterControls (with the group launcher) + pinned trailing Output group */}
            <div
              className={styles.ribbonWrap}
              data-testid="ks-ribbon-toolbar-wrap"
              style={toolbarStyle(replay?.sample === 'ribbon' ? replay.width : undefined)}
            >
              <QToolbar
                ariaLabel={t('ribbon.tab.print')}
                testId="ks-ribbon-toolbar"
                scrollLeftLabel={t('ribbon.scrollLeft')}
                scrollRightLabel={t('ribbon.scrollRight')}
              >
                <QToolbarGroup label={t('impose.group.sheet')}>
                  <QButton
                    variant="ribbon"
                    icon={<FileText />}
                    title={t('tip.pagePaper')}
                    testId="ks-ribbon-page-paper"
                    onClick={() => onRaiseToast('ok', t('typeset.pagePaper'))}
                    {...ribbonCmdProps(t('typeset.pagePaper'), locale)}
                  />
                  <SheetControls imp={imp} onPatch={patchImp} />
                </QToolbarGroup>
                <QToolbarSeparator />
                <QToolbarGroup
                  label={t('impose.group.printer')}
                  launcher={{
                    label: t('impose.section.duplex'),
                    title: `${t('impose.optionsButton')} · ${t('impose.section.duplex')}`,
                    icon: <Printer />,
                    testId: 'ks-ribbon-printer-launcher',
                    onClick: () => onRaiseToast('ok', t('impose.section.duplex')),
                  }}
                >
                  <PrinterControls imp={imp} onPatch={patchImp} />
                </QToolbarGroup>
                <QToolbarSeparator />
                <QToolbarGroup label={t('impose.group.output')} pinned>
                  <QButton
                    variant="ribbon"
                    icon={<FileDown size={20} />}
                    title={t('common.download')}
                    testId="ks-ribbon-export-btn"
                    onClick={() => onRaiseToast('ok', t('common.copied'))}
                  >
                    {t('common.download')}
                  </QButton>
                </QToolbarGroup>
              </QToolbar>
            </div>

            {/* Real production CanvasPill + ZoomControls inside genuine `canvas-area` container query */}
            <div className={styles.canvasAreaDemo} data-testid="ks-canvas-area-demo">
              <span className={styles.canvasDemoLabel}>
                @container canvas-area · {t('canvas.sheetOf', { sheet: pillPage, total: 16 })}
              </span>
              <CanvasPill testId="ks-canvas-pill" ariaLabel={t('canvas.pillLabel')}>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<ChevronLeft />}
                  ariaLabel={t('canvas.prevSpread')}
                  title={t('canvas.prevSpread')}
                  disabled={pillPage <= 1}
                  testId="ks-pill-prev"
                  onClick={() => setPillPage((p) => Math.max(1, p - 1))}
                />
                <span className={studioStyles.pageIndicator} data-testid="ks-pill-indicator">
                  {t('canvas.sheetOf', { sheet: pillPage, total: 16 })}
                </span>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<ChevronRight />}
                  ariaLabel={t('canvas.nextSpread')}
                  title={t('canvas.nextSpread')}
                  disabled={pillPage >= 16}
                  testId="ks-pill-next"
                  onClick={() => setPillPage((p) => Math.min(16, p + 1))}
                />
                <PillDivider />
                <ZoomControls
                  zoomState={zoomState}
                  shown={pillZoom}
                  relative={zoomState.zoom}
                  fitLabel={t('canvas.zoomFitLabel')}
                  fitWidth
                />
                <PillDivider />
                <QButton
                  variant="ghost"
                  size="xs"
                  title={t('canvas.guidesTip')}
                  active={pillGuides}
                  pressed={pillGuides}
                  testId="ks-pill-guides"
                  onClick={() => setPillGuides((v) => !v)}
                >
                  {t('canvas.guides')}
                </QButton>
              </CanvasPill>
            </div>

            {/* Container-measured QSegmentedControl labels="fit" */}
            <div className={styles.fitRow}>
              <QSegmentedControl<PreviewDemoTab>
                ariaLabel={t('impose.preview.tabsLabel')}
                value={previewTab}
                labels="fit"
                testId="ks-fit-segmented"
                onChange={setPreviewTab}
                options={[
                  { value: 'signatures', label: t('impose.preview.tabFolding'), icon: <Layers size={15} /> },
                  { value: 'sheet', label: t('impose.preview.tabSheet'), icon: <SheetFold size={15} /> },
                  { value: 'duplex', label: t('impose.preview.tabDuplex'), icon: <Printer size={15} /> },
                  { value: 'creep', label: t('impose.preview.tabCreep'), icon: <Creep size={15} /> },
                ]}
              />
            </div>

            {/* Horizontal scroll edge fade strip */}
            <div
              ref={chipStripRef}
              className={styles.scrollStrip}
              data-scroll-start={chipEdges.canScrollStart ? '' : undefined}
              data-scroll-end={chipEdges.canScrollEnd ? '' : undefined}
              data-testid="ks-horizontal-scroll-strip"
            >
              <QBadge tone="accent">{t('impose.preview.sheetCount.other', { count: 16 })}</QBadge>
              <QBadge tone="neutral">4 {t('impose.section.signatures')}</QBadge>
              <QBadge tone="ok">0 blank</QBadge>
              <QBadge tone="warn">{t('impose.creep')} 0.63 {t('unit.mm')}</QBadge>
              <QBadge tone="neutral">A4 {t('impose.orientationLandscape')}</QBadge>
              <QBadge tone="neutral">{t('impose.flipShort')}</QBadge>
              <QBadge tone="neutral">{t('impose.formatQuartoShort')}</QBadge>
            </div>
          </div>

          {/* Media-query specimen kept honestly OUTSIDE the container simulator */}
          <div className={styles.mediaQueryRow}>
            <span className={styles.kickerNote}>
              Real viewport media query (labels=&quot;collapse&quot; hides labels below 1366px window width):
            </span>
            <QSegmentedControl<ViewDemoMode>
              ariaLabel={t('topbar.canvasViewAria')}
              value={viewMode}
              labels="collapse"
              testId="ks-collapse-segmented"
              onChange={setViewMode}
              options={[
                { value: 'edit', label: t('topbar.viewEdit'), icon: <FileEdit size={13} />, title: t('tip.viewEdit') },
                { value: 'spread', label: t('topbar.viewSpread'), icon: <BookOpen size={13} />, title: t('tip.viewSpread') },
                { value: 'imposed', label: t('topbar.viewImposed'), icon: <Layers size={13} />, title: t('tip.viewImposed') },
              ]}
            />
          </div>
        </div>

        {/* Segmented Pairs (Portrait/Landscape & Manual/Auto) */}
        <div className={styles.patternBox}>
          <div className={styles.kicker}>
            <span>Segmented Pairs</span>
            <span className={styles.kickerNote}>Natural width + readOnly QNumberInput</span>
          </div>

          <div className={styles.fieldCol}>
            <span className={styles.fieldLabel}>{t('impose.orientation')}</span>
            <QSegmentedControl<'portrait' | 'landscape'>
              ariaLabel={t('impose.orientation')}
              value={orientation}
              testId="ks-orientation-pair"
              onChange={setOrientation}
              options={[
                {
                  value: 'portrait',
                  label: t('impose.orientationPortrait'),
                  icon: <OrientPortrait size={15} />,
                },
                {
                  value: 'landscape',
                  label: t('impose.orientationLandscape'),
                  icon: <OrientLandscape size={15} />,
                },
              ]}
            />
          </div>

          <div className={styles.fieldRow}>
            <div className={styles.fieldCol}>
              <span className={styles.fieldLabel}>{t('impose.creepMode')}</span>
              <QSegmentedControl<'manual' | 'auto'>
                ariaLabel={t('impose.creepMode')}
                value={creepMode}
                testId="ks-creep-mode-pair"
                onChange={setCreepMode}
                options={[
                  { value: 'manual', label: t('impose.creepManual') },
                  { value: 'auto', label: t('impose.creepAuto') },
                ]}
              />
            </div>
            <QNumberInput
              label={t('impose.creep')}
              ariaLabel={t('impose.creep')}
              title={creepMode === 'auto' ? t('impose.creepModeHint') : t('tip.creep')}
              value={creepMode === 'auto' ? 0.63 : creepMm}
              min={0}
              max={15}
              step={0.05}
              unit={t('unit.mm')}
              readOnly={creepMode === 'auto'}
              testId="ks-creep-number"
              onChange={setCreepMm}
            />
          </div>
        </div>

        {/* Warning-Bar Switches: a QSwitch with `warn` beside plain ones */}
        <div className={styles.patternBox}>
          <div className={styles.kicker}>
            <span>Warning-Bar Switches</span>
            <span className={styles.kickerNote}>
              2px gutter warn bar adds zero horizontal shift; trim note explains suppression
            </span>
          </div>
          <div className={optStyles.bookOptSwitchGrid}>
            <div className={optStyles.markCell}>
              <QSwitch
                label={t('impose.foldMarks')}
                checked={imp.fold_marks}
                testId="ks-switch-fold"
                onChange={(fold_marks) => patchImp({ fold_marks })}
              />
            </div>
            <div className={optStyles.markCell}>
              <QSwitch
                label={t('impose.trimMarks')}
                title={trimWhy ?? undefined}
                checked={imp.trim_marks}
                warn={Boolean(trimWhy)}
                testId="ks-switch-warn"
                onChange={(trim_marks) => patchImp({ trim_marks })}
              />
              {trimWhy && (
                <span className={optStyles.bookOptNote} role="note" data-q-tip={trimWhy}>
                  {t('impose.trimSuppressedShort')}
                </span>
              )}
            </div>
            <div className={optStyles.markCell}>
              <QSwitch
                label={t('impose.sourceRotationPdfOnly')}
                checked={false}
                disabled
                testId="ks-switch-disabled"
                onChange={() => {}}
              />
            </div>
          </div>
        </div>

        {/* Core Inputs & Full Disabled Parity */}
        <div className={styles.patternBox}>
          <div className={styles.kicker}>
            <span>Form Controls &amp; Disabled Parity</span>
            <span className={styles.kickerNote}>Localized labels, fitOptions, opacity + not-allowed</span>
          </div>
          <div className={styles.fieldRow}>
            <QSelect
              label={t('impose.sheetPreset')}
              ariaLabel={t('impose.sheetPreset')}
              value={sheetPreset}
              fitOptions
              testId="ks-select-sheet"
              onChange={setSheetPreset}
              options={[
                { value: 'a4', label: 'A4 (297 x 210 mm)', group: 'ISO' },
                { value: 'a3', label: 'A3 (420 x 297 mm)', group: 'ISO' },
                { value: 'letter', label: 'Letter (8.5 × 11 in)', group: 'US' },
                { value: 'tabloid', label: 'Tabloid (disabled)', group: 'US', disabled: true },
              ]}
            />
            <QNumberInput
              label={t('impose.sheetMargin')}
              ariaLabel={t('impose.sheetMargin')}
              value={marginMm}
              min={0}
              max={40}
              step={1}
              unit={t('unit.mm')}
              testId="ks-input-margin"
              onChange={setMarginMm}
            />
            <QPopover label={t('edit.findOptionsAria')} trigger="Aa" active={matchCase} testId="ks-popover">
              <QCheckbox label={t('edit.caseSensitive')} checked={matchCase} onChange={setMatchCase} testId="ks-match-case" />
            </QPopover>
            <QMenu<'title' | 'untitled'>
              size="xs"
              icon={<More size={13} />}
              ariaLabel={t('edit.blockActions', { index: 1 })}
              title={t('edit.blockActions', { index: 1 })}
              testId="ks-menu"
              items={[
                {
                  value: 'title',
                  label: t('edit.splitUseAsTitle'),
                  disabled: true,
                  detail: t('edit.splitChapterTitleTooLongTip', { max: '500' }),
                  testId: 'ks-menu-disabled',
                },
                { value: 'untitled', label: t('edit.splitUntitled'), testId: 'ks-menu-item' },
              ]}
              onAction={(choice) =>
                onRaiseToast('ok', choice === 'title' ? t('edit.splitUseAsTitle') : t('edit.splitUntitled'))
              }
            />
          </div>
          <div className={styles.fieldRow}>
            <QInput
              label={t('edit.titleItem')}
              value={titleText}
              testId="ks-input-title"
              onChange={setTitleText}
            />
            <QCheckbox
              label={t('typeset.runningHeaders')}
              checked={checkEnabled}
              testId="ks-checkbox-headers"
              onChange={setCheckEnabled}
            />
          </div>
          <QSlider
            label={t('impose.scalingMode')}
            value={sliderScale}
            min={50}
            max={150}
            step={5}
            displayValue={`${sliderScale}%`}
            testId="ks-slider-scale"
            onChange={setSliderScale}
          />

          <QSeparator />

          {/* Disabled parity row covering every form primitive */}
          <div className={styles.disabledGrid} data-testid="ks-disabled-form-parity">
            <QInput
              label={`${t('edit.titleItem')} (disabled)`}
              value="Locked value"
              disabled
              testId="ks-input-disabled"
              onChange={() => {}}
            />
            <QSelect
              label={`${t('impose.sourceRotation')} (disabled)`}
              ariaLabel={t('impose.sourceRotation')}
              value="none"
              disabled
              testId="ks-select-disabled"
              onChange={() => {}}
              options={[{ value: 'none', label: t('impose.rotNone') }]}
            />
            <QNumberInput
              label={`${t('impose.sheetMargin')} (disabled)`}
              ariaLabel={t('impose.sheetMargin')}
              value={10}
              min={0}
              max={40}
              unit={t('unit.mm')}
              disabled
              testId="ks-number-disabled"
              onChange={() => {}}
            />
            <QCheckbox
              label={`${t('typeset.titlePage')} (disabled)`}
              checked
              disabled
              testId="ks-checkbox-disabled"
              onChange={() => {}}
            />
            <QSlider
              label={`${t('impose.scalingMode')} (disabled)`}
              value={100}
              min={50}
              max={150}
              displayValue="100%"
              disabled
              testId="ks-slider-disabled"
              onChange={() => {}}
            />
          </div>
        </div>

        {/* Pointer Tips, Vertical Scroll Cue, Confirm Dialog & Dirty-Guard / Toast Bench */}
        <div id="notices" className={styles.patternBox}>
          <div className={styles.kicker}>
            <span>Tips, Scroll Cue &amp; Dialog / Toast Bench</span>
            <span className={styles.kickerNote}>HoverTipLayer + QToastStack + QDialog</span>
          </div>

          <div className={styles.chipRow}>
            <QButton
              variant="secondary"
              size="xs"
              title="Anchored centered to this button's bounding box (default HoverTipLayer placement)."
              testId="ks-tip-box-btn"
            >
              Box-anchored tip
            </QButton>
            <QButton
              variant="primary"
              size="xs"
              testId="ks-open-behavior-dialog"
              onClick={() => setDialogOpen(true)}
            >
              Open Dirty-Guard Dialog
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-open-confirm-dialog"
              onClick={() => setConfirmOpen(true)}
            >
              Open Confirm Dialog
            </QButton>
            <QButton testId="welcome-format-guide-toggle" onClick={() => setGuideOpen(true)}>
              {t('canvas.formatGuideToggle')}
            </QButton>
            {guideOpen && <FormatGuideDialog onOpenChange={setGuideOpen} />}
            <QButton
              variant="ghost"
              size="xs"
              testId="ks-raise-toast-btn"
              onClick={() => onRaiseToast(
                'ok',
                count === undefined
                  ? t('common.copied')
                  : tp('toast.importedPages', count, { count: pages, title: titleText }),
                true,
              )}
            >
              Raise Toast{pages ? ` (${t('bookshelf.pdfPages', { pages })})` : ''}
            </QButton>
          </div>

          <span ref={toastTelemetryRef} className={styles.liveTelemetry} data-testid="ks-toast-telemetry">
            toasts: 0 · lift: 0px · dock: none
          </span>

          <div
            className={styles.pointerTarget}
            data-testid="ks-tip-pointer-target"
            data-q-tip="Follows pointer with 20px cursor clearance (used on SVGs and thin turn-edge lines)."
            data-q-tip-place="pointer"
          >
            <span>Move pointer across this wide target</span>
            <span className="q-mono">data-q-tip-place=&quot;pointer&quot;</span>
          </div>

          {/* Vertical QScrollCue specimen */}
          <div className={styles.scrollDemoWrap}>
            <div ref={setScrollBodyEl} className={styles.scrollDemoBody} data-testid="ks-scroll-cue-demo">
              <span>QScrollCue renders a non-interactive bottom fade while content sits below the fold.</span>
              <span>Line 2: Scroll down inside this container to watch the chevron disappear at the bottom.</span>
              <span>Line 3: Matches surface or subtle surface tokens with pointer-events: none.</span>
              <span>Line 4: Used in QDialog, ImposeOptionsDialog, BookOptionsDialog, and IllustrationsDialog.</span>
              <span>Line 5: Bottom reached.</span>
            </div>
            <QScrollCue visible={canScrollBottom} />
          </div>
        </div>
      </div>

      {/* Live QDialog for testing dirty guard, Escape layering (Select + NumberInput + Tip), and toast layout */}
      <QDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        title="Dialog Behavior & Toast Bench"
        description="Edit any field to arm the dirty guard. Test QSelect Escape layering, QNumberInput blur-commit, HoverTipLayer, and live toast layout."
        size="md"
        testId="ks-behavior-dialog"
        dirtyGuard={dirtyGuard}
        footer={({ requestClose, requestGuard }) => (
          <div className={studioStyles.dialogFooterSpread}>
            <QButton
              variant="ghost"
              size="sm"
              icon={<RotateCcw size={13} />}
              testId="ks-dialog-reset"
              onClick={() => {
                requestGuard(() => {
                  setSavedDraft(INITIAL_DIALOG_DRAFT);
                  setDraft(INITIAL_DIALOG_DRAFT);
                  setDirty(false);
                  onRaiseToast('neutral', t('common.reset'));
                });
              }}
            >
              {t('common.reset')}
            </QButton>
            <div className={styles.chipRow}>
              <QButton
                variant="primary"
                size="sm"
                disabled={!dirty}
                testId="ks-dialog-save"
                onClick={() => {
                  setSavedDraft(draft);
                  setDirty(false);
                  onRaiseToast('ok', t('common.save'));
                }}
              >
                {t('common.save')}
              </QButton>
              <QButton variant="secondary" size="sm" testId="ks-dialog-close" onClick={requestClose}>
                {t('common.close')}
              </QButton>
            </div>
          </div>
        )}
      >
        <div className={styles.dialogBodyDemo}>
          <QInput
            label={t('edit.titleItem')}
            value={draft.note}
            testId="ks-dialog-draft-input"
            onChange={(note) => updateDraft({ ...draft, note })}
          />
          <div className={styles.fieldRow}>
            <QSelect
              label={t('impose.sheetPreset')}
              ariaLabel={t('impose.sheetPreset')}
              value={draft.preset}
              fitOptions
              testId="ks-dialog-select"
              onChange={(preset) => updateDraft({ ...draft, preset })}
              options={[
                { value: 'a4', label: 'A4 (297 x 210 mm)' },
                { value: 'a3', label: 'A3 (420 x 297 mm)' },
                { value: 'letter', label: 'Letter (8.5 × 11 in)' },
              ]}
            />
            <QNumberInput
              label={t('impose.sheetMargin')}
              ariaLabel={t('impose.sheetMargin')}
              title={t('impose.sheetMarginHint')}
              value={draft.margin}
              min={0}
              max={40}
              step={1}
              unit={t('unit.mm')}
              testId="ks-dialog-margin"
              onChange={(margin) => updateDraft({ ...draft, margin })}
            />
          </div>
          <QSeparator />
          <div className={styles.chipRow}>
            <QButton
              variant="secondary"
              size="xs"
              title="Hover tip inside modal top-layer (dismisses cleanly on Escape or leave)."
              testId="ks-dialog-tip-btn"
            >
              In-dialog tip
            </QButton>
            <QButton
              variant="secondary"
              size="xs"
              testId="ks-dialog-raise-ok"
              onClick={() => onRaiseToast('ok', t('common.copied'), true)}
            >
              Raise OK Toast
            </QButton>
            <QButton
              variant="danger"
              size="xs"
              testId="ks-dialog-raise-danger"
              onClick={() => onRaiseToast('danger', t('settings.clipboardUnavailable'), true)}
            >
              Raise Danger Toast
            </QButton>
          </div>
        </div>
      </QDialog>

      {/* Live confirm QDialog specimen (confirm=true marks data-q-confirm for file-drop gating) */}
      <QDialog
        open={confirmOpen}
        onOpenChange={setConfirmOpen}
        title={t('tour.confirmTitle')}
        size="sm"
        testId="ks-confirm-dialog"
        confirm
        footer={
          <>
            <QButton variant="secondary" testId="ks-confirm-cancel" onClick={() => setConfirmOpen(false)}>
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="danger"
              testId="ks-confirm-proceed"
              onClick={() => {
                setConfirmOpen(false);
                onRaiseToast('warn', t('common.discard'));
              }}
            >
              {t('common.discard')}
            </QButton>
          </>
        }
      >
        <p className={styles.confirmCopy}>
          Setting confirm=true marks the dialog with data-q-confirm=&quot;true&quot; so window file drops are blocked while the confirmation is open (agent action refusal uses data-agent-confirm on buttons).
        </p>
      </QDialog>
    </section>
  );
}
