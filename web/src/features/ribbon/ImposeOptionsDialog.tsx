import { Layers, RotateCcw, Ruler } from '@/ui/icons';
import { useState } from 'react';
import { humanizeWarningText } from '@/client/humanizeError';
import type {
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
import { type I18nContextValue, useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { useDirtyGuard, useDirtyState, useReportDirty } from '@/features/useDirtyGuard';
import { QButton, QDialog, QInput, QNumberInput, QScrollCue, QSelect, QSwitch, useRevealScroll, useVerticalScrollEdges } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './OptionsDialog.module.css';
import {
  CALIPER_MAX_MM,
  CALIPER_MIN_MM,
  caliperFromStack,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';
import {
  ImposePreview,
  type ImposePreviewSheet,
  type ImposePreviewSide,
  type ImposePreviewTab,
} from './ImposePreview';
import { useImpositionPreview } from './useImpositionPreview';

type Translate = I18nContextValue['t'];

function parseCustomSigDraft(
  raw: string,
  t: Translate,
): { list: number[] | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { list: null, error: null };
  const parts = trimmed.split(/[\s,]+/).filter(Boolean);
  const out: number[] = [];
  for (const p of parts) {
    if (!/^\d+$/.test(p)) {
      return { list: null, error: t('impose.customSigsError.invalid', { value: p }) };
    }
    const n = Number(p);
    if (n < 1 || n > 64) {
      return { list: null, error: t('impose.customSigsError.outOfRange', { n }) };
    }
    out.push(n);
  }
  return { list: out.length > 0 ? out : null, error: null };
}

function validatePageRangeDraft(
  raw: string,
  maxPages: number | null,
  t: Translate,
): { normalized: string | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { normalized: null, error: null };

  const segments = trimmed.split(',');
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) {
      return { normalized: null, error: t('impose.pageRangeError.empty') };
    }
    if (seg.includes('-')) {
      const bounds = seg.split('-');
      if (bounds.length !== 2) {
        return { normalized: null, error: t('impose.pageRangeError.invalidRange', { seg }) };
      }
      const startStr = bounds[0].trim();
      const endStr = bounds[1].trim();
      if (!/^\d+$/.test(startStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidStart', { seg }) };
      }
      const start = Number(startStr);
      if (start < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (endStr === '') {
        if (maxPages !== null && start > maxPages) {
          return {
            normalized: null,
            error: t('impose.pageRangeError.exceeds', { page: start, total: maxPages }),
          };
        }
        continue;
      }
      if (!/^\d+$/.test(endStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidEnd', { seg }) };
      }
      const end = Number(endStr);
      if (end < start) {
        return { normalized: null, error: t('impose.pageRangeError.reversed', { seg }) };
      }
      if (maxPages !== null && end > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: end, total: maxPages }),
        };
      }
    } else {
      if (!/^\d+$/.test(seg)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidPage', { seg }) };
      }
      const n = Number(seg);
      if (n < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (maxPages !== null && n > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: n, total: maxPages }),
        };
      }
    }
  }
  return { normalized: trimmed, error: null };
}

type Patch = (patch: ImpositionPatch) => void;

function CustomSigsField({
  savedValue,
  onPatch,
  onDirtyChange,
}: {
  savedValue: number[] | null | undefined;
  onPatch: Patch;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const savedText = (savedValue?.join(', ') ?? '').trim();
  const [draft, setDraft] = useState(savedValue?.join(', ') ?? '');
  const parsed = parseCustomSigDraft(draft, t);
  const isDirtyFor = (next: string) => next.trim() !== savedText;
  useReportDirty(isDirtyFor(draft), onDirtyChange);

  return (
    <div className={styles.optField}>
      <label className={studioStyles.optLabel}>{t('impose.customSigs')}</label>
      <div className={studioStyles.ribbonRow}>
        <QInput
          value={draft}
          placeholder={t('impose.customSigsPlaceholder')}
          title={t('impose.customSigsHint')}
          ariaLabel={t('impose.customSigs')}
          testId="input-custom-signatures"
          onChange={(next) => {
            setDraft(next);
            onDirtyChange(isDirtyFor(next));
          }}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={Boolean(parsed.error)}
          testId="btn-apply-custom-sigs"
          onClick={() => {
            onDirtyChange(false);
            onPatch({ custom_signatures: parsed.list });
          }}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && savedValue.length > 0 && (
          <QButton
            variant="ghost"
            size="xs"
            testId="btn-clear-custom-sigs"
            onClick={() => {
              setDraft('');
              onDirtyChange(false);
              onPatch({ custom_signatures: null });
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
          role="alert"
          data-testid="custom-sigs-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}

function PageRangeField({
  savedValue,
  compiledTotalPages,
  onPatch,
  onDirtyChange,
}: {
  savedValue: string | null | undefined;
  compiledTotalPages: number | null;
  onPatch: Patch;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const savedText = (savedValue ?? '').trim();
  const [draft, setDraft] = useState(savedValue ?? '');
  const parsed = validatePageRangeDraft(draft, compiledTotalPages, t);
  const isDirtyFor = (next: string) => next.trim() !== savedText;
  useReportDirty(isDirtyFor(draft), onDirtyChange);

  return (
    <div className={styles.optField}>
      <label className={studioStyles.optLabel}>{t('impose.pageRange')}</label>
      <div className={studioStyles.ribbonRow}>
        <QInput
          value={draft}
          placeholder={t('impose.pageRangePlaceholder')}
          title={t('impose.pageRangeHint')}
          ariaLabel={t('impose.pageRange')}
          testId="input-page-range"
          onChange={(next) => {
            setDraft(next);
            onDirtyChange(isDirtyFor(next));
          }}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={Boolean(parsed.error)}
          testId="btn-apply-page-range"
          onClick={() => {
            onDirtyChange(false);
            onPatch({ page_range: parsed.normalized });
          }}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && (
          <QButton
            variant="ghost"
            size="xs"
            testId="btn-clear-page-range"
            onClick={() => {
              setDraft('');
              onDirtyChange(false);
              onPatch({ page_range: null });
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
          role="alert"
          data-testid="page-range-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}

type SigPresetId = 'standard' | 'booklet' | 'perfect' | 'custom';

const DEFAULT_SEWING = {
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
  compiledTotalPages: number | null;
  planWarnings: string[];
  resetNonce: number;
  onCustomSigsDirtyChange: (dirty: boolean) => void;
  onPageRangeDirtyChange: (dirty: boolean) => void;
  onOpenSignaturesMap: () => void;
  onPatch: Patch;
}

function ImposeOptionsBody({
  imp,
  fallbackSheetsPerSig,
  fallbackSummary,
  logicalPages,
  sourcePage,
  uprightSource,
  caliperMm,
  compiledTotalPages,
  planWarnings,
  resetNonce,
  onCustomSigsDirtyChange,
  onPageRangeDirtyChange,
  onOpenSignaturesMap,
  onPatch,
}: BodyProps) {
  const { t, formatNumber } = useI18n();
  const { showPrintGuides, setShowPrintGuides } = useStudio();
  const [customResetNonce, setCustomResetNonce] = useState(0);
  const [stackOpen, setStackOpen] = useState(false);
  const [stackSheets, setStackSheets] = useState(DEFAULT_STACK_SHEETS);
  const [stackMm, setStackMm] = useState(() =>
    stackHeightForCaliper(caliperMm, DEFAULT_STACK_SHEETS),
  );
  const [lastResetNonce, setLastResetNonce] = useState(resetNonce);
  if (resetNonce !== lastResetNonce) {
    setLastResetNonce(resetNonce);
    if (stackOpen) setStackOpen(false);
  }
  const stackPanelRef = useRevealScroll<HTMLDivElement>(stackOpen);
  const [controlsEl, setControlsEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreControls } = useVerticalScrollEdges(controlsEl);
  const stackCalc = caliperFromStack(stackMm, stackSheets);
  // Front / Back shows most settings at once, so the dialog opens on it.
  const [tab, setTab] = useState<ImposePreviewTab>('sheet');
  const [side, setSide] = useState<ImposePreviewSide>('front');
  const [sheetPick, setSheetPick] = useState<ImposePreviewSheet>('outer');

  /** Editing a setting brings forward the preview that shows its effect. */
  const focus = (next: ImposePreviewTab, nextSide?: ImposePreviewSide, nextSheet?: ImposePreviewSheet) => {
    setTab(next);
    if (nextSide) setSide(nextSide);
    if (nextSheet) setSheetPick(nextSheet);
  };

  // `preview_imposition` clamps `sheet_in_sig` to `sheets_in_sig - 1`, so any large index
  // always selects the exact innermost sheet of the newly planned first signature.
  const requestedSheetInSig = sheetPick === 'inner' ? 1024 : 0;

  const {
    preview,
    error: previewError,
    fresh: previewFresh,
  } = useImpositionPreview(imp, {
    is_back: side === 'back',
    sheet_in_sig: requestedSheetInSig,
    sig_index: 0,
    logical_pages: logicalPages,
    source_page_w_mm: sourcePage?.w ?? null,
    source_page_h_mm: sourcePage?.h ?? null,
    upright_source: uprightSource,
    caliper_mm: caliperMm,
    include_registration_front: true,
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

  /** Where each sewing mode prints: the side and sheet the preview should show. */
  const focusSewing = (mode: SewingMarksMode) => {
    if (mode === 'signature_center') {
      focus('sheet', summary?.centerfold_is_back ? 'back' : 'front', 'inner');
    } else {
      focus('sheet', 'front', 'outer');
    }
  };

  const trimWouldBeSkipped = Boolean(summary?.trim_suppressed);
  const trimClearanceMm = summary?.trim_clearance_mm ?? 0;
  const trimMinMarginMm = summary?.trim_min_margin_mm ?? 2.5;
  const maxSewingStations = summary?.max_sewing_stations ?? 12;

  const suggestedCreep = summary?.suggested_creep_mm ?? 0;
  const totalBifolia = maxSheets * (summary?.spine_fold_layers ?? 1);
  const showCreepHint = totalBifolia > 1 && Math.abs(suggestedCreep - (imp.creep_mm ?? 0)) >= 0.025;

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
    focus('signatures');
    const base = { custom_signatures: null };
    if (preset === 'standard') {
      setCustomResetNonce((n) => n + 1);
      onPatch({ ...base, sheets_per_signature: 4 });
    } else if (preset === 'booklet' && !bookletDisabled) {
      setCustomResetNonce((n) => n + 1);
      onPatch({ ...base, sheets_per_signature: Math.min(64, Math.max(1, totalSheets)) });
    } else if (preset === 'perfect') {
      setCustomResetNonce((n) => n + 1);
      onPatch({ ...base, sheets_per_signature: 1 });
    }
  };

  return (
    <div className={styles.bookOptLayout}>
      <div className={styles.bookOptControlsWrap}>
      <div ref={setControlsEl} className={styles.bookOptControls}>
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
            {t('impose.section.signatures')}
          </h3>
          <div className={studioStyles.formGrid}>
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
            {/* The same gathering size the presets set: editing it shows the preset it matches. */}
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
            <CustomSigsField
              key={`${imp.custom_signatures?.join(',') ?? ''}:${customResetNonce}:${resetNonce}`}
              savedValue={imp.custom_signatures}
              onDirtyChange={onCustomSigsDirtyChange}
              onPatch={(patch) => {
                focus('signatures');
                onPatch(patch);
              }}
            />
            <PageRangeField
              key={`${imp.page_range ?? ''}:${resetNonce}`}
              savedValue={imp.page_range}
              compiledTotalPages={compiledTotalPages}
              onDirtyChange={onPageRangeDirtyChange}
              onPatch={(patch) => {
                focus('signatures');
                onPatch(patch);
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
            {t('impose.section.layout')}
          </h3>
          <div className={studioStyles.formGrid}>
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
              unit="mm"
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

        {/* Duplex & creep → Duplex & Creep preview */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            {t('impose.section.duplex')}
          </h3>
          <div className={studioStyles.formGrid}>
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
                focus('duplex', 'back');
                onPatch({ flip_edge });
              }}
            />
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
            <QNumberInput
              label={t('impose.offsetX')}
              ariaLabel={t('impose.offsetX')}
              title={t('tip.offsetX')}
              value={imp.back_offset_x_mm ?? 0}
              min={-25}
              max={25}
              step={0.25}
              unit="mm"
              testId="input-offset-x"
              onChange={(back_offset_x_mm) => {
                focus('duplex', 'back');
                onPatch({ back_offset_x_mm });
              }}
            />
            <QNumberInput
              label={t('impose.offsetY')}
              ariaLabel={t('impose.offsetY')}
              title={t('tip.offsetY')}
              value={imp.back_offset_y_mm ?? 0}
              min={-25}
              max={25}
              step={0.25}
              unit="mm"
              testId="input-offset-y"
              onChange={(back_offset_y_mm) => {
                focus('duplex', 'back');
                onPatch({ back_offset_y_mm });
              }}
            />
            <QNumberInput
              label={t('impose.creep')}
              ariaLabel={t('impose.creep')}
              title={t('tip.creep')}
              value={imp.creep_mm ?? 0}
              min={0}
              max={15}
              step={0.05}
              unit="mm"
              testId="input-creep-mm"
              onChange={(creep_mm) => {
                focus('duplex', undefined, 'inner');
                onPatch({ creep_mm });
              }}
            />
            <QNumberInput
              label={t('impose.caliper')}
              ariaLabel={t('impose.caliper')}
              title={t('tip.caliper')}
              value={caliperMm}
              min={CALIPER_MIN_MM}
              max={CALIPER_MAX_MM}
              step={0.005}
              unit="mm"
              testId="input-caliper"
              onChange={(paper_caliper_mm) => {
                focus('duplex');
                onPatch({ paper_caliper_mm });
              }}
            />
          </div>
          <div className={styles.caliperStackRow}>
            <QButton
              variant="ghost"
              size="xs"
              icon={<Ruler size={13} />}
              title={t('impose.caliperFromStackHint')}
              active={stackOpen}
              pressed={stackOpen}
              testId="btn-caliper-stack-toggle"
              onClick={() => {
                if (!stackOpen) {
                  setStackMm(stackHeightForCaliper(caliperMm, stackSheets));
                }
                setStackOpen((prev) => !prev);
              }}
            >
              {t('impose.caliperFromStack')}
            </QButton>
          </div>
          {stackOpen && (
            <div
              ref={stackPanelRef}
              className={styles.caliperStackPanel}
              data-testid="caliper-stack-panel"
            >
              <div className={studioStyles.formGrid}>
                <QNumberInput
                  label={t('impose.caliperStackSheets')}
                  ariaLabel={t('impose.caliperStackSheets')}
                  value={stackSheets}
                  min={10}
                  max={5000}
                  step={10}
                  testId="input-caliper-stack-sheets"
                  onChange={(nextSheets) => setStackSheets(Math.max(1, Math.round(nextSheets)))}
                />
                <QNumberInput
                  label={t('impose.caliperStackHeight')}
                  ariaLabel={t('impose.caliperStackHeight')}
                  value={stackMm}
                  min={0.5}
                  max={2000}
                  step={0.5}
                  unit="mm"
                  testId="input-caliper-stack-mm"
                  onChange={setStackMm}
                />
              </div>
              {stackCalc && (
                <div className={styles.bookOptSuggest}>
                  <span
                    className={
                      stackCalc.inRange
                        ? studioStyles.optHint
                        : `${studioStyles.optHint} ${studioStyles.optHintError}`
                    }
                    role={stackCalc.inRange ? undefined : 'alert'}
                    data-testid={stackCalc.inRange ? 'caliper-stack-result' : 'caliper-stack-error'}
                  >
                    {stackCalc.inRange
                      ? t('impose.caliperStackResult', {
                          mm: formatNumber(stackCalc.caliperMm, 3, 3),
                        })
                      : t('impose.caliperStackRange', {
                          mm: formatNumber(stackCalc.caliperMm, 3, 3),
                          min: formatNumber(CALIPER_MIN_MM, 2, 2),
                          max: formatNumber(CALIPER_MAX_MM, 2, 2),
                        })}
                  </span>
                  <QButton
                    variant="secondary"
                    size="xs"
                    disabled={!stackCalc.inRange}
                    testId="btn-apply-caliper-stack"
                    onClick={() => {
                      focus('duplex');
                      onPatch({ paper_caliper_mm: stackCalc.caliperMm });
                      setStackOpen(false);
                    }}
                  >
                    {t('common.apply')}
                  </QButton>
                </div>
              )}
            </div>
          )}
          {showCreepHint && (
            <div className={styles.bookOptSuggest} data-testid="creep-suggestion">
              <span className={studioStyles.optHint}>
                {t('impose.creepSuggested', { mm: formatNumber(suggestedCreep, 2, 2) })}
              </span>
              <QButton
                variant="ghost"
                size="xs"
                testId="btn-apply-suggested-creep"
                onClick={() => {
                  focus('duplex', undefined, 'inner');
                  onPatch({ creep_mm: suggestedCreep });
                }}
              >
                {t('common.apply')}
              </QButton>
            </div>
          )}
        </div>

        {/* Printed marks → Front / Back preview */}
        <div className={styles.bookOptSection}>
          <h3 className={`${studioStyles.optSectionTitle} ${studioStyles.optSectionTitleRule}`}>
            {t('impose.section.marks')}
          </h3>
          <div className={styles.bookOptSwitchGrid}>
            <QSwitch
              label={t('impose.spineBoundsLabel')}
              title={t('impose.spineBoundsHint')}
              checked={imp.spine_bounds_marks ?? false}
              testId="switch-spine-bounds"
              onChange={(spine_bounds_marks) => {
                focus('sheet', 'front', 'outer');
                onPatch({ spine_bounds_marks });
              }}
            />
          </div>
          {imp.trim_marks && trimWouldBeSkipped && (
            <span
              className={styles.bookOptNote}
              role="note"
              data-testid="trim-marks-suppressed-note"
              data-q-tip={t('impose.trimSuppressed', {
                gap: formatNumber(trimClearanceMm, 1, 1),
                min: trimMinMarginMm,
              })}
            >
              {t('impose.trimSuppressedShort')}
            </span>
          )}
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
                focus('sheet');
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
                focus('sheet');
                onPatch({ mark_line_style });
              }}
            />
          </div>
          <div className={studioStyles.formGrid}>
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
                focusSewing(mode);
                onPatch({ sewing_marks: { mode } });
              }}
            />
            {sewing.mode !== 'none' && (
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
            )}
          </div>
          {sewing.mode !== 'none' && (
            <div ref={sewingFieldsRef} className={studioStyles.formGrid3}>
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
                  focusSewing(sewing.mode);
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
                unit="mm"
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
                unit="mm"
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
        preview={preview}
        previewError={previewError}
        previewFresh={previewFresh}
        summary={summary}
        tab={tab}
        onTabChange={setTab}
        side={side}
        onSideChange={setSide}
        sheetPick={sheetPick}
        onSheetPickChange={setSheetPick}
        sheetsPerSig={sheetsPerSig}
        caliperMm={caliperMm}
        showGuides={showPrintGuides}
        onShowGuidesChange={setShowPrintGuides}
      />
    </div>
  );
}

/**
 * Settings the footer's Reset Defaults restores (the `ImpositionSpec::default` values). Only the
 * values this dialog shows: sheet size, format and fold/trim/collation marks live on the Impose
 * ribbon and keep their values.
 */
const IMPOSE_DIALOG_DEFAULTS: ImpositionPatch = {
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
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
  } = useStudio();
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
      footer={({ requestClose }) => (
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<RotateCcw size={13} />}
            testId="impose-options-reset"
            onClick={() => {
              setCustomSigsDirty(false);
              setPageRangeDirty(false);
              setResetNonce((n) => n + 1);
              void updateImposition(IMPOSE_DIALOG_DEFAULTS);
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
            caliperMm={volumeSettings?.paper_caliper_mm ?? 0.105}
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
          />
        )
      }
    </QDialog>
  );
}
