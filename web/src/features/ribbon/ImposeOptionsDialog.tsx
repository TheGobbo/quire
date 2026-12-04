import { CropMarks, Creep, Layers, Printer, RotateCcw, SheetFold } from '@/ui/icons';
import { useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type {
  CreepMode,
  DuplexMode,
  FlipEdge,
  ImpositionPatch,
  ImpositionSpec,
  ImpositionSummary,
  MarkLineStyle,
  MarkTone,
  PageDirection,
  PagePositioning,
  ScalingMode,
  SewingMarkStyle,
  SewingMarksMode,
  SourceRotation,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import {
  matchesMedia,
  QButton,
  QDialog,
  QNumberInput,
  QScrollCue,
  QSegmentedControl,
  QSelect,
  QSwitch,
  scrollElementIntoContainer,
  useRevealScroll,
  useVerticalScrollEdges,
} from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './OptionsDialog.module.css';
import {
  CALIPER_MAX_MM,
  CALIPER_MIN_MM,
  caliperFromStack,
  DEFAULT_PAPER_CALIPER_MM,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';
import { CustomSigsField, PageRangeField } from './ImposeDraftFields';
import {
  ImposePreview,
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
  linkOf,
} from './ImposePreview';
import { type MarkSwitch, MarkSwitches } from './MarkSwitches';
import { SheetControls } from './SheetControls';
import { useImpositionPreview } from './useImpositionPreview';

type Patch = (patch: ImpositionPatch) => void;

type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

/** The figure parts each shared mark switch is linked to. */
const MARK_LINK = {
  fold: 'foldMarks',
  trim: 'trimMarks',
  collation: 'collation',
} as const satisfies Record<MarkSwitch, ImposePreviewLink>;

// `preview_imposition` clamps `sheet_in_sig` to `sheets_in_sig - 1`, so any large index
// always selects the exact innermost sheet of the newly planned signature.
const INNER_SHEET_IN_SIG = 1024;

// mirrors crates/quire-core/src/model/imposition.rs (SewingMarksSpec::default)
export const DEFAULT_SEWING = {
  mode: 'none' as SewingMarksMode,
  stations: 5,
  margin_mm: 15,
  tape_width_mm: 0,
  style: 'crosshair' as SewingMarkStyle,
};

interface BodyProps {
  imp: ImpositionSpec;
  fallbackSheetsPerSig: number[];
  fallbackSummary: ImpositionSummary | null;
  logicalPages: number | null;
  sourcePage: { w: number; h: number } | null;
  /** EPUB pages are typeset upright; source rotation is for PDF imports only. */
  uprightSource: boolean;
  caliperMm: number;
  /** Typeset inner margin the preview checks creep against; `null` for imported PDFs. */
  marginInnerMm: number | null;
  compiledTotalPages: number | null;
  planWarnings: string[];
  resetNonce: number;
  onCustomSigsDirtyChange: (dirty: boolean) => void;
  onPageRangeDirtyChange: (dirty: boolean) => void;
  onOpenSignaturesMap: () => void;
  onPatch: Patch;
  /** Applies a draft field's patch; resolves `true` once the engine accepted it. */
  onApplyDraft: (patch: ImpositionPatch) => Promise<boolean>;
  /** Runs `action` at once, or after the user agrees to discard unsaved draft fields. */
  guardDrafts: (action: () => void) => void;
}

function ImposeOptionsBody({
  imp,
  fallbackSheetsPerSig,
  fallbackSummary,
  logicalPages,
  sourcePage,
  uprightSource,
  caliperMm,
  marginInnerMm,
  compiledTotalPages,
  planWarnings,
  resetNonce,
  onCustomSigsDirtyChange,
  onPageRangeDirtyChange,
  onOpenSignaturesMap,
  onPatch,
  onApplyDraft,
  guardDrafts,
}: BodyProps) {
  const { t, formatNumber } = useI18n();
  const showPrintGuides = useStudioSelector((s) => s.showPrintGuides);
  const setShowPrintGuides = useStudioSelector((s) => s.setShowPrintGuides);
  // Bumped when a preset replaces the gatherings: both draft fields remount on their saved text.
  const [draftResetNonce, setDraftResetNonce] = useState(0);
  // Only the caliper is stored; the stack fields are a ruler aid linked to it both ways.
  const [stackSheets, setStackSheets] = useState(DEFAULT_STACK_SHEETS);
  const [stackMm, setStackMm] = useState(() =>
    stackHeightForCaliper(caliperMm, DEFAULT_STACK_SHEETS),
  );
  const [syncedCaliper, setSyncedCaliper] = useState(caliperMm);
  const [lastResetNonce, setLastResetNonce] = useState(resetNonce);
  if (resetNonce !== lastResetNonce || caliperMm !== syncedCaliper) {
    // A caliper set elsewhere (Reset Defaults, undo) re-derives the stack height; one the stack
    // fields just set keeps the height as typed.
    const reset = resetNonce !== lastResetNonce;
    const sheets = reset ? DEFAULT_STACK_SHEETS : stackSheets;
    setLastResetNonce(resetNonce);
    setSyncedCaliper(caliperMm);
    if (reset) setStackSheets(sheets);
    if (reset || caliperFromStack(stackMm, sheets)?.caliperMm !== caliperMm) {
      setStackMm(stackHeightForCaliper(caliperMm, sheets));
    }
  }
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);
  const stackCalc = caliperFromStack(stackMm, stackSheets);
  // Front / Back shows most settings at once, so the dialog opens on it.
  const [tab, setTab] = useState<ImposePreviewTab>('sheet');
  const [side, setSide] = useState<ImposePreviewSide>('front');
  // Front / Back shows the outer sheet of signature 1; a sewing edit in Signature center mode
  // turns to the inner sheet, where those marks print. Any other edit turns back.
  const [innerSheet, setInnerSheet] = useState(false);
  // Hovering or focusing a field, or hovering a figure part, accents the figure parts of that link.
  const [hoverLink, setHoverLink] = useState<ImposePreviewLink | null>(null);
  const [focusLink, setFocusLink] = useState<ImposePreviewLink | null>(null);
  const linked = hoverLink ?? focusLink;
  /** `target`: the field a click on the figure part goes to (one per link at a time). */
  const linkAttrs = (link: ImposePreviewLink, target = false) => ({
    'data-link': link,
    'data-link-target': target ? '' : undefined,
  });
  const linkProps = (link: ImposePreviewLink, target = false) => ({
    className: styles.linkField,
    ...linkAttrs(link, target),
  });

  /** A click on a linked figure part scrolls its field into view and focuses its control. */
  const goToLinkField = (link: ImposePreviewLink) => {
    const field = controlsEl?.querySelector(`[data-link="${link}"][data-link-target]`);
    const control = [...(field?.querySelectorAll<HTMLElement>('input, button, [tabindex]') ?? [])].find(
      (el) => el.tabIndex >= 0 && !el.matches(':disabled') && el.getClientRects().length > 0,
    );
    if (!control) return;
    const reduce = matchesMedia('(prefers-reduced-motion: reduce)');
    scrollElementIntoContainer(control, { block: 'center', behavior: reduce ? 'auto' : 'smooth' });
    control.focus({ preventScroll: true, focusVisible: true } as FocusOptions);
  };

  /** Editing a setting brings forward the preview that shows its effect. */
  const focus = (next: ImposePreviewTab, nextSide?: ImposePreviewSide) => {
    setTab(next);
    if (nextSide) setSide(nextSide);
    setInnerSheet(false);
  };

  const baseQuery = {
    logical_pages: logicalPages,
    source_page_w_mm: sourcePage?.w ?? null,
    source_page_h_mm: sourcePage?.h ?? null,
    upright_source: uprightSource,
    caliper_mm: caliperMm,
    margin_inner_mm: marginInnerMm,
  };

  const {
    preview,
    error: previewError,
    fresh: previewFresh,
  } = useImpositionPreview(imp, {
    ...baseQuery,
    is_back: side === 'back',
    sheet_in_sig: tab === 'sheet' && innerSheet ? INNER_SHEET_IN_SIG : 0,
    sig_index: 0,
    include_light_table: tab === 'duplex',
  });

  const sheetsPerSig = preview?.plan.sheets_per_sig.length
    ? preview.plan.sheets_per_sig
    : fallbackSheetsPerSig;
  const summary = preview?.summary ?? fallbackSummary;
  const duplexMode = imp.duplex_mode ?? 'duplex';
  const sewing = { ...DEFAULT_SEWING, ...imp.sewing_marks };
  const sewingFieldsRef = useRevealScroll<HTMLDivElement>(sewing.mode !== 'none');
  const totalSheets = sheetsPerSig.reduce((a, b) => a + b, 0) || 1;
  const maxSheets = Math.max(1, ...sheetsPerSig);

  // The Creep tab shows the sheet that creeps most: the front of the innermost sheet of the
  // largest signature.
  const creepPreview = useImpositionPreview(
    imp,
    {
      ...baseQuery,
      is_back: false,
      sheet_in_sig: INNER_SHEET_IN_SIG,
      sig_index: Math.max(0, sheetsPerSig.indexOf(maxSheets)),
    },
    tab === 'creep',
  );
  const shown =
    tab === 'creep' ? creepPreview : { preview, error: previewError, fresh: previewFresh };

  /** Where each sewing mode prints: the side and sheet the preview should show. */
  const focusSewing = (mode: SewingMarksMode) => {
    if (mode === 'signature_center') {
      focus('sheet', summary?.centerfold_is_back ? 'back' : 'front');
      setInnerSheet(true);
    } else {
      focus('sheet', 'front');
    }
  };

  const spineTicksWouldBeSkipped = Boolean(imp.spine_bounds_marks && summary?.spine_bounds_suppressed);
  // The Signatures figure draws a collation mark on each gathering's spine only with two or more.
  const collationTab: ImposePreviewTab = sheetsPerSig.length > 1 ? 'signatures' : 'sheet';
  const maxSewingStations = summary?.max_sewing_stations ?? 12;

  const creepMode: CreepMode = imp.creep_mode ?? 'manual';
  const autoCreep = creepMode === 'auto';

  /** A stack edit stores the caliper it measures; an out-of-range one only shows the alert. */
  const editStack = (mm: number, sheets: number) => {
    focus('creep');
    setStackMm(mm);
    setStackSheets(sheets);
    const calc = caliperFromStack(mm, sheets);
    if (calc?.inRange && calc.caliperMm !== caliperMm) {
      onPatch({ paper_caliper_mm: calc.caliperMm });
    }
  };

  const hasCustom = Boolean(imp.custom_signatures && imp.custom_signatures.length > 0);
  const bookletUnsupported = totalSheets > 64;
  // Gate Booklet on a fresh engine plan so a rapid format switch never writes stale `totalSheets`.
  const bookletDisabled = !previewFresh || bookletUnsupported;
  const isBooklet =
    previewFresh &&
    !hasCustom &&
    !bookletUnsupported &&
    totalSheets > 1 &&
    imp.sheets_per_signature >= totalSheets;
  // Presets set the gathering size only; Uniform and Balance belong to the Signatures Map.
  const isStandard = !hasCustom && imp.sheets_per_signature === 4 && !isBooklet;
  const isPerfect = !hasCustom && imp.sheets_per_signature === 1 && !isBooklet;
  const activePreset: SigPresetId = isStandard
    ? 'standard'
    : isBooklet
      ? 'booklet'
      : isPerfect
        ? 'perfect'
        : 'custom';
  const gatheringModeLabel = hasCustom
    ? t('impose.gatheringModeCustom')
    : imp.uniform_signatures
      ? t('impose.gatheringModeUniform')
      : (imp.balance_signatures ?? true)
        ? t('impose.gatheringModeBalanced')
        : t('impose.gatheringModeFixed');

  const applyPreset = (preset: SigPresetId) => {
    const sheetsPerSignature =
      preset === 'standard'
        ? 4
        : preset === 'booklet' && !bookletDisabled
          ? Math.min(64, Math.max(1, totalSheets))
          : preset === 'perfect'
            ? 1
            : null;
    if (sheetsPerSignature === null) return;
    guardDrafts(() => {
      focus('signatures');
      setDraftResetNonce((n) => n + 1);
      onPatch({ custom_signatures: null, sheets_per_signature: sheetsPerSignature });
    });
  };

  return (
    <div className={styles.bookOptLayout}>
      <div className={styles.bookOptControlsWrap}>
      <div
        ref={setControlsEl}
        className={styles.bookOptControls}
        onPointerOver={(e) => setHoverLink(linkOf(e.target))}
        onPointerLeave={() => setHoverLink(null)}
        onFocus={(e) => setFocusLink(linkOf(e.target))}
        onBlur={() => setFocusLink(null)}
      >
        {planWarnings.length > 0 && (
          <div
            className={`${studioStyles.banner} ${studioStyles.bannerWarn} ${styles.bookOptWarnings}`}
            data-testid="impose-options-warnings"
          >
            {planWarnings.map((w, idx) => (
              <span key={idx}>{humanizeWarningText(w, t)}</span>
            ))}
          </div>
        )}

        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            <Layers size={15} aria-hidden="true" />
            {t('impose.section.signatures')}
          </h3>
          <div className={studioStyles.formGrid}>
            <div {...linkProps('gathering')}>
              <QSelect<SigPresetId>
                label={t('impose.sigPresets')}
                ariaLabel={t('impose.sigPresets')}
                title={
                  bookletUnsupported
                    ? t('impose.sigPresetsBookletLimit', { sheets: totalSheets })
                    : t('impose.sigPresetsHint')
                }
                value={activePreset}
                testId="select-sig-preset"
                options={[
                  { value: 'standard', label: t('impose.presetStandard') },
                  {
                    value: 'booklet',
                    label: t('impose.presetBooklet'),
                    disabled: bookletDisabled,
                  },
                  { value: 'perfect', label: t('impose.presetPerfect') },
                  ...(activePreset === 'custom' ? [{ value: 'custom' as const, label: t('impose.presetCustom') }] : []),
                ]}
                onChange={applyPreset}
              />
            </div>
            {/* The same gathering size the presets set: editing it shows the preset it matches. */}
            <div {...linkProps('gathering', !hasCustom)}>
              <QNumberInput
                label={t('impose.sheetsPerSig')}
                title={hasCustom ? t('tip.sheetsPerSigCustom') : t('tip.sheetsPerSig')}
                value={imp.sheets_per_signature}
                min={1}
                max={64}
                step={1}
                integer
                disabled={hasCustom}
                testId="input-sheets-per-sig"
                onChange={(sheets_per_signature) => {
                  focus('signatures');
                  onPatch({ sheets_per_signature });
                }}
              />
            </div>
            <div {...linkProps('gathering', hasCustom)}>
              <CustomSigsField
                key={`custom-sigs:${imp.custom_signatures?.join(',') ?? ''}:${draftResetNonce}:${resetNonce}`}
                savedValue={imp.custom_signatures}
                onDirtyChange={onCustomSigsDirtyChange}
                onPatch={(patch) => {
                  focus('signatures');
                  return onApplyDraft(patch);
                }}
              />
            </div>
            <PageRangeField
              key={`page-range:${imp.page_range ?? ''}:${draftResetNonce}:${resetNonce}`}
              savedValue={imp.page_range}
              compiledTotalPages={compiledTotalPages}
              onDirtyChange={onPageRangeDirtyChange}
              onPatch={(patch) => {
                focus('signatures');
                return onApplyDraft(patch);
              }}
            />
          </div>
          <div className={styles.bookOptAssetsBanner} data-testid="impose-gathering-banner">
            <span>{t('impose.gatheringBanner', { mode: gatheringModeLabel })}</span>
            <QButton
              variant="secondary"
              size="xs"
              icon={<Layers size={12} />}
              title={t('impose.openSignaturesMapHint')}
              testId="impose-options-open-signatures-map"
              onClick={onOpenSignaturesMap}
            >
              {t('impose.signaturesMap')}
            </QButton>
          </div>
        </div>

        {/* Sheet layout → Front / Back preview */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            <SheetFold size={15} aria-hidden="true" />
            {t('impose.section.layout')}
          </h3>
          <div className={studioStyles.formGrid}>
            <SheetControls
              variant="form"
              imp={imp}
              onPatch={onPatch}
              onEdit={() => focus('sheet')}
              foldFieldProps={linkAttrs('format', true)}
            />
            <QSelect<PageDirection>
              label={t('impose.bindingDirection')}
              ariaLabel={t('impose.bindingDirection')}
              title={t('impose.bindingDirectionHint')}
              value={imp.page_direction ?? 'ltr'}
              testId="select-impose-page-direction"
              options={[
                { value: 'ltr', label: t('typeset.dirLtr') },
                { value: 'rtl', label: t('typeset.dirRtl') },
              ]}
              onChange={(page_direction) => {
                focus('sheet');
                onPatch({ page_direction });
              }}
            />
            <QNumberInput
              label={t('impose.sheetMargin')}
              ariaLabel={t('impose.sheetMargin')}
              title={t('impose.sheetMarginHint')}
              value={imp.sheet_margin_mm ?? 0}
              min={0}
              max={40}
              step={0.5}
              unit={t('unit.mm')}
              testId="input-sheet-margin"
              onChange={(sheet_margin_mm) => {
                focus('sheet');
                onPatch({ sheet_margin_mm });
              }}
            />
            <QSelect<SourceRotation>
              label={t('impose.sourceRotation')}
              ariaLabel={t('impose.sourceRotation')}
              title={uprightSource ? t('impose.sourceRotationPdfOnly') : undefined}
              value={uprightSource ? 'none' : (imp.source_rotation ?? 'none')}
              disabled={uprightSource}
              testId="select-source-rotation"
              options={[
                { value: 'none', label: t('impose.rotNone') },
                { value: 'cw90', label: t('impose.rotCw') },
                { value: 'ccw90', label: t('impose.rotCcw') },
                { value: 'odd_cw_even_ccw', label: t('impose.rotOddCw') },
                { value: 'odd_ccw_even_cw', label: t('impose.rotOddCcw') },
              ]}
              onChange={(source_rotation) => {
                focus('sheet');
                onPatch({ source_rotation });
              }}
            />
            <QSelect<ScalingMode>
              label={t('impose.scalingMode')}
              ariaLabel={t('impose.scalingMode')}
              title={t('impose.scalingHint')}
              value={imp.scaling_mode ?? 'original'}
              testId="select-scaling-mode"
              options={[
                { value: 'original', label: t('impose.scalingOriginal') },
                { value: 'fit', label: t('impose.scalingFit') },
              ]}
              onChange={(scaling_mode) => {
                focus('sheet');
                onPatch({ scaling_mode });
              }}
            />
            <QSelect<PagePositioning>
              label={t('impose.pagePositioning')}
              ariaLabel={t('impose.pagePositioning')}
              title={t('impose.posHint')}
              value={imp.page_positioning ?? 'spine_aligned'}
              testId="select-page-positioning"
              options={[
                { value: 'spine_aligned', label: t('impose.posSpine') },
                { value: 'centered', label: t('impose.posCentered') },
              ]}
              onChange={(page_positioning) => {
                focus('sheet');
                onPatch({ page_positioning });
              }}
            />
          </div>
        </div>

        {/* Printer & duplex → Duplex preview */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            <Printer size={15} aria-hidden="true" />
            {t('impose.section.duplex')}
          </h3>
          <div className={studioStyles.formGrid}>
            <div {...linkProps('printer', true)}>
              <QSelect<DuplexMode>
                label={t('impose.duplexMode')}
                ariaLabel={t('impose.duplexMode')}
                title={t('impose.duplexModeHint')}
                value={duplexMode}
                testId="select-duplex-mode"
                options={[
                  { value: 'duplex', label: t('impose.duplexAuto') },
                  { value: 'manual_duplex', label: t('impose.duplexManual') },
                  { value: 'fronts_only', label: t('impose.duplexFronts') },
                  { value: 'backs_only', label: t('impose.duplexBacks') },
                ]}
                onChange={(duplex_mode) => {
                  focus('duplex');
                  onPatch({ duplex_mode });
                }}
              />
            </div>
            <div {...linkProps('flip', true)}>
              <QSelect<FlipEdge>
                label={t('impose.flipEdge')}
                ariaLabel={t('impose.flipEdge')}
                title={t('tip.flipEdge')}
                value={imp.flip_edge ?? 'short_edge'}
                testId="select-flip-edge"
                options={[
                  { value: 'short_edge', label: t('impose.flipShort') },
                  { value: 'long_edge', label: t('impose.flipLong') },
                ]}
                onChange={(flip_edge) => {
                  focus('duplex');
                  onPatch({ flip_edge });
                }}
              />
            </div>
          </div>
          {(duplexMode === 'manual_duplex' || duplexMode === 'backs_only') && (
            <QSwitch
              label={t('impose.reverseManualBacks')}
              title={t('impose.reverseManualBacksHint')}
              checked={imp.reverse_manual_backs ?? true}
              testId="switch-reverse-manual-backs"
              onChange={(reverse_manual_backs) => {
                focus('duplex');
                onPatch({ reverse_manual_backs });
              }}
            />
          )}
          <div className={studioStyles.formGrid}>
            <div {...linkProps('registration', true)}>
              <QNumberInput
                label={t('impose.offsetX')}
                ariaLabel={t('impose.offsetX')}
                title={t('tip.offsetX')}
                value={imp.back_offset_x_mm ?? 0}
                min={-25}
                max={25}
                step={0.25}
                unit={t('unit.mm')}
                testId="input-offset-x"
                onChange={(back_offset_x_mm) => {
                  focus('duplex');
                  onPatch({ back_offset_x_mm });
                }}
              />
            </div>
            <div {...linkProps('registration')}>
              <QNumberInput
                label={t('impose.offsetY')}
                ariaLabel={t('impose.offsetY')}
                title={t('tip.offsetY')}
                value={imp.back_offset_y_mm ?? 0}
                min={-25}
                max={25}
                step={0.25}
                unit={t('unit.mm')}
                testId="input-offset-y"
                onChange={(back_offset_y_mm) => {
                  focus('duplex');
                  onPatch({ back_offset_y_mm });
                }}
              />
            </div>
          </div>
        </div>

        {/* Folding & creep → Creep preview */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            <Creep size={15} aria-hidden="true" />
            {t('impose.section.creep')}
          </h3>
          <div className={studioStyles.formGrid3}>
            <QNumberInput
              label={t('impose.caliperStackSheets')}
              ariaLabel={t('impose.caliperStackSheets')}
              title={t('impose.caliperFromStackHint')}
              value={stackSheets}
              min={10}
              max={5000}
              step={10}
              integer
              testId="input-caliper-stack-sheets"
              onChange={(nextSheets) => editStack(stackMm, Math.max(1, Math.round(nextSheets)))}
            />
            <QNumberInput
              label={t('impose.caliperStackHeight')}
              ariaLabel={t('impose.caliperStackHeight')}
              title={t('impose.caliperFromStackHint')}
              value={stackMm}
              min={0.5}
              max={2000}
              step={0.5}
              unit={t('unit.mm')}
              testId="input-caliper-stack-mm"
              onChange={(nextMm) => editStack(nextMm, stackSheets)}
            />
            <QNumberInput
              label={t('impose.caliper')}
              ariaLabel={t('impose.caliper')}
              title={t('tip.caliper')}
              value={caliperMm}
              min={CALIPER_MIN_MM}
              max={CALIPER_MAX_MM}
              step={0.005}
              unit={t('unit.mm')}
              testId="input-caliper"
              onChange={(paper_caliper_mm) => {
                focus('creep');
                setStackMm(stackHeightForCaliper(paper_caliper_mm, stackSheets));
                onPatch({ paper_caliper_mm });
              }}
            />
          </div>
          {stackCalc && !stackCalc.inRange && (
            <span
              className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
              role="alert"
              data-testid="caliper-stack-error"
            >
              {t('impose.caliperStackRange', {
                mm: formatNumber(stackCalc.caliperMm, 3, 3),
                min: formatNumber(CALIPER_MIN_MM, 2, 2),
                max: formatNumber(CALIPER_MAX_MM, 2, 2),
              })}
            </span>
          )}
          <div className={studioStyles.formGrid}>
            <div {...linkProps('creep', autoCreep)}>
              <div className={styles.optField} data-q-tip={t('impose.creepModeHint')}>
                <span className={studioStyles.optLabel}>{t('impose.creepMode')}</span>
                <QSegmentedControl<CreepMode>
                  ariaLabel={t('impose.creepMode')}
                  value={creepMode}
                  testId="creep-mode-control"
                  options={[
                    { value: 'manual', label: t('impose.creepManual'), testId: 'creep-mode-manual' },
                    { value: 'auto', label: t('impose.creepAuto'), testId: 'creep-mode-auto' },
                  ]}
                  onChange={(creep_mode) => {
                    focus('creep');
                    onPatch({ creep_mode });
                  }}
                />
              </div>
            </div>
            {/* Auto keeps the stored manual value and shows the total the engine applies. */}
            <div {...linkProps('creep', !autoCreep)}>
              <QNumberInput
                label={t('impose.creep')}
                ariaLabel={t('impose.creep')}
                title={autoCreep ? t('impose.creepModeHint') : t('tip.creep')}
                value={autoCreep ? (summary?.effective_creep_mm ?? 0) : (imp.creep_mm ?? 0)}
                min={0}
                max={15}
                step={0.05}
                unit={t('unit.mm')}
                readOnly={autoCreep}
                testId="input-creep-mm"
                onChange={(creep_mm) => {
                  focus('creep');
                  onPatch({ creep_mm });
                }}
              />
            </div>
          </div>
        </div>

        {/* Printed marks → Front / Back, or Signatures for the marks it draws on the spines */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            <CropMarks size={15} aria-hidden="true" />
            {t('impose.section.marks')}
          </h3>
          <div className={styles.bookOptSwitchGrid}>
            <MarkSwitches
              variant="form"
              imp={imp}
              summary={summary}
              onPatch={onPatch}
              onEdit={(mark) => (mark === 'collation' ? focus(collationTab, 'front') : focus('sheet', 'front'))}
              cellProps={(mark) => linkAttrs(MARK_LINK[mark], true)}
            />
            <div className={styles.markCell} {...linkAttrs('spineTicks', true)}>
              <QSwitch
                label={t('impose.spineBoundsLabel')}
                title={spineTicksWouldBeSkipped ? t('impose.spineBoundsSuppressed') : t('impose.spineBoundsHint')}
                checked={imp.spine_bounds_marks ?? false}
                warn={spineTicksWouldBeSkipped}
                testId="switch-spine-bounds"
                onChange={(spine_bounds_marks) => {
                  focus('sheet', 'front');
                  onPatch({ spine_bounds_marks });
                }}
              />
              {spineTicksWouldBeSkipped && (
                <span
                  className={styles.bookOptNote}
                  role="note"
                  data-testid="spine-ticks-suppressed-note"
                  data-q-tip={t('impose.spineBoundsSuppressed')}
                >
                  {t('impose.spineBoundsSuppressedShort')}
                </span>
              )}
            </div>
          </div>
          <div className={studioStyles.formGrid}>
            <QSelect<MarkTone>
              label={t('impose.markTone')}
              ariaLabel={t('impose.markTone')}
              title={t('impose.markToneHint')}
              value={imp.mark_tone ?? 'black'}
              testId="select-mark-tone"
              options={[
                { value: 'black', label: t('impose.markToneBlack') },
                { value: 'dark_gray', label: t('impose.markToneDarkGray') },
                { value: 'light_gray', label: t('impose.markToneLightGray') },
              ]}
              onChange={(mark_tone) => {
                focus('sheet', 'front');
                onPatch({ mark_tone });
              }}
            />
            <QSelect<MarkLineStyle>
              label={t('impose.markLineStyle')}
              ariaLabel={t('impose.markLineStyle')}
              title={t('impose.markLineStyleHelp')}
              value={imp.mark_line_style ?? 'solid'}
              testId="select-mark-line-style"
              options={[
                { value: 'solid', label: t('impose.markLineSolid') },
                { value: 'dashed', label: t('impose.markLineDashed') },
                { value: 'dotted', label: t('impose.markLineDotted') },
              ]}
              onChange={(mark_line_style) => {
                focus('sheet', 'front');
                onPatch({ mark_line_style });
              }}
            />
          </div>
          <div className={studioStyles.formGrid}>
            <div {...linkProps('sewing', true)}>
              <QSelect<SewingMarksMode>
                label={t('impose.sewingMarks')}
                ariaLabel={t('impose.sewingMarks')}
                title={t('impose.sewingHint')}
                value={sewing.mode}
                testId="select-sewing-mode"
                options={[
                  { value: 'none', label: t('impose.sewingNone') },
                  { value: 'spine_outside', label: t('impose.sewingOutside') },
                  { value: 'signature_center', label: t('impose.sewingCenter') },
                  { value: 'all_folios', label: t('impose.sewingAll') },
                ]}
                onChange={(mode) => {
                  // Turning sewing on or off shows best as stitches on the gatherings; a change of
                  // mode moves the marks to another sheet, which only Front / Back shows.
                  if (mode === 'none' || sewing.mode === 'none') focus('signatures');
                  else focusSewing(mode);
                  onPatch({ sewing_marks: { mode } });
                }}
              />
            </div>
            {sewing.mode !== 'none' && (
              <div {...linkProps('sewing')}>
                <QSelect<SewingMarkStyle>
                  label={t('impose.sewingStyle')}
                  ariaLabel={t('impose.sewingStyle')}
                  title={t('impose.sewingStyleHint')}
                  value={sewing.style ?? 'crosshair'}
                  testId="select-sewing-style"
                  options={[
                    { value: 'crosshair', label: t('impose.sewingStyleCrosshair') },
                    { value: 'tick', label: t('impose.sewingStyleTick') },
                    { value: 'micro_dot', label: t('impose.sewingStyleMicroDot') },
                  ]}
                  onChange={(style) => {
                    focusSewing(sewing.mode);
                    onPatch({ sewing_marks: { style } });
                  }}
                />
              </div>
            )}
          </div>
          {sewing.mode !== 'none' && (
            <div ref={sewingFieldsRef} className={studioStyles.formGrid3} data-link="sewing">
              <QNumberInput
                label={t('impose.sewingStations')}
                ariaLabel={t('impose.sewingStations')}
                title={t('impose.sewingStationsHint')}
                value={sewing.stations}
                min={2}
                max={maxSewingStations}
                step={1}
                integer
                testId="input-sewing-stations"
                onChange={(stations) => {
                  focus('signatures');
                  onPatch({ sewing_marks: { stations } });
                }}
              />
              <QNumberInput
                label={t('impose.sewingMargin')}
                ariaLabel={t('impose.sewingMargin')}
                title={t('impose.sewingMarginHint')}
                value={sewing.margin_mm}
                min={2}
                max={60}
                step={1}
                unit={t('unit.mm')}
                testId="input-sewing-margin"
                onChange={(margin_mm) => {
                  focusSewing(sewing.mode);
                  onPatch({ sewing_marks: { margin_mm } });
                }}
              />
              <QNumberInput
                label={t('impose.sewingTape')}
                ariaLabel={t('impose.sewingTape')}
                title={t('impose.sewingTapeHint')}
                value={sewing.tape_width_mm}
                min={0}
                max={25}
                step={0.5}
                unit={t('unit.mm')}
                testId="input-sewing-tape"
                onChange={(tape_width_mm) => {
                  focusSewing(sewing.mode);
                  onPatch({ sewing_marks: { tape_width_mm } });
                }}
              />
            </div>
          )}
        </div>
      </div>
      <QScrollCue visible={hasMoreControls} />
      </div>

      <ImposePreview
        imp={imp}
        preview={shown.preview}
        previewError={shown.error}
        previewFresh={shown.fresh}
        summary={summary}
        tab={tab}
        onTabChange={setTab}
        side={side}
        onSideChange={setSide}
        innerSheet={innerSheet}
        sheetsPerSig={sheetsPerSig}
        caliperMm={caliperMm}
        showGuides={showPrintGuides}
        onShowGuidesChange={setShowPrintGuides}
        linked={linked}
        onLinkHover={setHoverLink}
        onLinkActivate={goToLinkField}
      />
    </div>
  );
}

/**
 * Settings the footer's Reset Defaults restores (the `ImpositionSpec::default` values and the
 * default paper caliper). Sheet size, orientation and fold show here too, but they are the
 * press setup shared with the Impose ribbon, so Reset keeps them; so do the fold, trim and
 * collation mark switches, shared with the ribbon too.
 */
// mirrors crates/quire-core/src/model/imposition.rs (ImpositionSpec::default)
export const IMPOSE_DIALOG_DEFAULTS: ImpositionPatch = {
  sheets_per_signature: 4,
  custom_signatures: null,
  page_range: null,
  page_direction: 'ltr',
  duplex_mode: 'duplex',
  reverse_manual_backs: true,
  flip_edge: 'short_edge',
  back_offset_x_mm: 0,
  back_offset_y_mm: 0,
  creep_mm: 0,
  creep_mode: 'manual',
  paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
  scaling_mode: 'original',
  page_positioning: 'spine_aligned',
  sheet_margin_mm: 0,
  source_rotation: 'none',
  spine_bounds_marks: false,
  mark_tone: 'black',
  mark_line_style: 'solid',
  sewing_marks: { ...DEFAULT_SEWING },
};

export function ImposeOptionsDialog() {
  const { t } = useI18n();
  const {
    structure,
    capabilities,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    capabilities: s.capabilities,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: s.imposedOutput,
    imposeOptionsOpen: s.imposeOptionsOpen,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    updateImposition: s.updateImposition,
  }));
  const [resetNonce, setResetNonce] = useState(0);
  const [customSigsDirty, setCustomSigsDirty, isCustomSigsDirty] = useDirtyState();
  const [pageRangeDirty, setPageRangeDirty, isPageRangeDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(
    customSigsDirty || pageRangeDirty,
    () => {
      setCustomSigsDirty(false);
      setPageRangeDirty(false);
    },
    () => isCustomSigsDirty() || isPageRangeDirty(),
  );

  const imp = volumeSettings?.imposition;
  if (!imp) return null;

  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const layout = volumeSettings?.layout;
  const sourcePage = pdf
    ? { w: pdf.page_width_mm, h: pdf.page_height_mm }
    : layout
      ? { w: layout.trim_width_mm, h: layout.trim_height_mm }
      : null;

  const vol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const estimate = vol?.estimated_signature_plan;
  const activePlan =
    volumeSettings.compiled_signature_plan ??
    diagnostics?.signature_plan ??
    imposedOutput?.plan ??
    estimate ??
    null;
  const fallbackSheetsPerSig = activePlan?.sheets_per_sig.length
    ? activePlan.sheets_per_sig
    : [Math.max(1, imp.sheets_per_signature)];
  // Always pass the UNFILTERED document page count so `preview_imposition` never applies `page_range` twice.
  const logicalPages =
    diagnostics?.total_pages ??
    pdf?.page_count ??
    vol?.estimated_pages ??
    null;

  return (
    <QDialog
      open={imposeOptionsOpen}
      onOpenChange={setImposeOptionsOpen}
      title={t('impose.optionsTitle')}
      size="xl"
      testId="impose-options-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose, requestGuard }) => (
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<RotateCcw size={13} />}
            testId="impose-options-reset"
            onClick={() => {
              requestGuard(() => {
                void updateImposition(IMPOSE_DIALOG_DEFAULTS).then((ok) => {
                  if (!ok) return;
                  setCustomSigsDirty(false);
                  setPageRangeDirty(false);
                  setResetNonce((n) => n + 1);
                });
              });
            }}
          >
            {t('impose.resetDefaults')}
          </QButton>
          <QButton variant="primary" size="sm" onClick={requestClose}>
            {t('common.close')}
          </QButton>
        </div>
      )}
    >
      {({ requestGuard }) =>
        imposeOptionsOpen && (
          <ImposeOptionsBody
            key={activeVolumeId}
            imp={imp}
            fallbackSheetsPerSig={fallbackSheetsPerSig}
            fallbackSummary={volumeSettings.imposition_summary ?? null}
            logicalPages={logicalPages}
            sourcePage={sourcePage}
            uprightSource={!pdf}
            caliperMm={volumeSettings?.paper_caliper_mm ?? DEFAULT_PAPER_CALIPER_MM}
            marginInnerMm={capabilities.can_typeset && layout ? layout.margin_inner_mm : null}
            compiledTotalPages={diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? null}
            planWarnings={volumeSettings?.warnings ?? []}
            resetNonce={resetNonce}
            onCustomSigsDirtyChange={setCustomSigsDirty}
            onPageRangeDirtyChange={setPageRangeDirty}
            onOpenSignaturesMap={() =>
              requestGuard(() => {
                setSignaturesDialogOpen(true, { returnToImposeOptions: true });
                setImposeOptionsOpen(false);
              })
            }
            onPatch={(patch) => void updateImposition(patch)}
            onApplyDraft={updateImposition}
            guardDrafts={requestGuard}
          />
        )
      }
    </QDialog>
  );
}
