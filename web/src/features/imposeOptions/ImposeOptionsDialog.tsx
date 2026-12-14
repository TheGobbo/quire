import { useCallback, useEffect, useEffectEvent, useMemo, useState } from 'react';
import {
  formatStructuredWarning,
  isInformationalWarning,
  toStructuredList,
} from '@/client/humanizeError';
import type {
  ImpositionFormat,
  SewingMarksMode,
  WarningCode,
} from '@/client/types';
import { SHEET_PRESETS } from '@/features/ribbon/SheetControls';
import { STEPS } from '@/features/tutorial/steps';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { selectCurrentSheets, suspendedModalOf } from '@/state/store/helpers';
import { useStudioSelector, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QOptionsDialog, type QDialogActions, useBlurCommitField } from '@/ui';
import { RotateCcw } from '@/ui/icons';
import {
  caliperFromStack,
  DEFAULT_PAPER_CALIPER_MM,
  DEFAULT_STACK_SHEETS,
  stackHeightForCaliper,
} from './caliperStack';
import { buildImposeOptionsSections } from './imposeOptions.options';
import {
  buildImposeDialogResetPatch,
  canStageImposition,
  type ImposeOptionsFormValues,
  type ImposePreviewLink,
  type ImposePreviewSide,
  type ImposePreviewTab,
  isImposeOptionsAtDefaults,
  leaveAfterFlush,
  parseCustomSigDraft,
  PRESET_PERFECT_SHEETS,
  PRESET_STANDARD_SHEETS,
  resolveSigPreset,
  type SigPresetId,
  validatePageRangeDraft,
  viewForImposeLink,
} from './imposeOptionsModel';
import { type CreepView, renderImposeOptionsPreview } from './ImposePreview';
import { useImpositionPreview } from './useImpositionPreview';
import styles from './ImposeOptions.module.css';

// A newly empty preview clears geometry warnings from the previously saved settings.
const previewWarningCodes = new Set<WarningCode>([
  'creep_excessive',
  'sewing_tape_ignored',
  'page_sides_swapped',
  'creep_limited',
  'creep_clips_page',
  'back_page_clipped',

  'sheet_orientation_mismatch',
  'trim_marks_suppressed',
  'spine_bounds_suppressed',
  'back_marks_clipped',
  'collation_marks_dense',
  'sewing_marks_suppressed',
]);

// `preview_imposition` clamps `sheet_in_sig` to `sheets_in_sig - 1`, so any large index
// always selects the exact innermost sheet of the newly planned signature.
const INNER_SHEET_IN_SIG = 1024;

/**
 * Reports the view the shell drew. The shell calls `onViewChange` only for tab clicks; it sets the
 * view without calling it on open, on a reveal and when a focused field follows its section, so
 * this effect catches those, one render late.
 */
function PreviewViewSync({
  view,
  onView,
  inspectingMarks,
  onEnterMarks,
}: {
  view: ImposePreviewTab;
  onView: (v: ImposePreviewTab) => void;
  inspectingMarks: boolean;
  onEnterMarks: () => void;
}) {
  useEffect(() => {
    onView(view);
  }, [view, onView]);
  // Restore the sewn sheet on entry, including a direct command-palette jump.
  // Once inside, a manual flip must stay put.
  const enterMarks = useEffectEvent(onEnterMarks);
  useEffect(() => {
    if (inspectingMarks) enterMarks();
  }, [inspectingMarks]);
  return null;
}

/**
 * Impose & Sewing Options modal dialog built on the shared `QOptionsDialog` shell (`Sections`
 * pattern, `In the row, cut` long values, `Diagram` schematic 2D previews with `Linked part`
 * dimensions, 3D Signatures diagram, and blur/Enter commit text fields).
 */
export function ImposeOptionsDialog() {
  const i18n = useI18n();
  const { t, formatNumber } = i18n;
  const storeApi = useStudioStoreApi();
  const {
    structure,
    capabilities,
    activeVolumeId,
    volumeSettings,
    diagnostics,
    imposedOutput,
    spotlight,
    tutorialStep,
    imposeOptionsOpen,
    imposeOptionsSuspended,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
    stageImposition,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    capabilities: s.capabilities,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: selectCurrentSheets(s),
    spotlight: s.spotlight,
    tutorialStep: s.tutorialStep,
    imposeOptionsOpen: s.activeModal?.kind === 'imposeOptions',
    imposeOptionsSuspended: suspendedModalOf(s) === 'imposeOptions',
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    updateImposition: s.updateImposition,
    stageImposition: s.stageImposition,
  }));

  const showPrintGuides = useStudioSelector((s) => s.showPrintGuides);
  const setShowPrintGuides = useStudioSelector((s) => s.setShowPrintGuides);

  const imp = volumeSettings?.imposition;
  const bounds = volumeSettings?.bounds.imposition;
  const defaultCaliperMm = bounds?.paper_caliper_mm.default ?? DEFAULT_PAPER_CALIPER_MM;
  const caliperMm = volumeSettings?.paper_caliper_mm ?? defaultCaliperMm;

  // View-only preview state (never stored in core).
  const [side, setSide] = useState<ImposePreviewSide>('front');
  const [innerSheet, setInnerSheet] = useState(false);
  const [rotateView, setRotateView] = useState(false);
  const [markGuides, setMarkGuides] = useState(false);
  const [creepPick, setCreepPick] = useState<{ format: ImpositionFormat; view: CreepView } | null>(
    null,
  );
  const [forcedCustomAtDims, setForcedCustomAtDims] = useState<{ w: number; h: number } | null>(
    null,
  );
  const [resetNonce, setResetNonce] = useState(0);

  // Ruler calculator state for Paper caliper sub-settings (linked both ways to `caliperMm`).
  const [stackSheets, setStackSheets] = useState(DEFAULT_STACK_SHEETS);
  const [stackMm, setStackMm] = useState(() =>
    stackHeightForCaliper(caliperMm, DEFAULT_STACK_SHEETS, defaultCaliperMm),
  );
  const [syncedCaliper, setSyncedCaliper] = useState(caliperMm);
  const [lastResetNonce, setLastResetNonce] = useState(resetNonce);
  const [syncedVolumeId, setSyncedVolumeId] = useState(activeVolumeId);

  if (
    bounds &&
    (resetNonce !== lastResetNonce ||
      caliperMm !== syncedCaliper ||
      activeVolumeId !== syncedVolumeId)
  ) {
    const reset = resetNonce !== lastResetNonce || activeVolumeId !== syncedVolumeId;
    const sheets = reset ? DEFAULT_STACK_SHEETS : stackSheets;
    setLastResetNonce(resetNonce);
    setSyncedCaliper(caliperMm);
    setSyncedVolumeId(activeVolumeId);
    if (reset) {
      setStackSheets(sheets);
      setForcedCustomAtDims(null);
    }
    if (
      reset ||
      caliperFromStack(stackMm, sheets, bounds.paper_caliper_mm)?.caliperMm !== caliperMm
    ) {
      setStackMm(stackHeightForCaliper(caliperMm, sheets, defaultCaliperMm));
    }
  }

  // Dirty guard intercepts close/Escape when either blur-commit field holds an invalid or refused
  // draft (valid drafts commit automatically on blur, Enter, section switch, and close).
  const [customSigsInvalid, setCustomSigsInvalid, isCustomSigsInvalid] = useDirtyState();
  const [pageRangeInvalid, setPageRangeInvalid, isPageRangeInvalid] = useDirtyState();

  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const layout = volumeSettings?.layout;
  const sourcePage = pdf
    ? { w: pdf.page_width_mm, h: pdf.page_height_mm }
    : layout
      ? { w: layout.trim_width_mm, h: layout.trim_height_mm }
      : null;
  const uprightSource = !pdf;
  const marginInnerMm = capabilities.can_typeset && layout ? layout.margin_inner_mm : null;
  const compiledTotalPages = diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? null;

  const vol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const estimate = vol?.estimated_signature_plan;
  const activePlan =
    volumeSettings?.compiled_signature_plan ??
    diagnostics?.signature_plan ??
    imposedOutput?.plan ??
    estimate ??
    null;
  const fallbackSheetsPerSig = activePlan?.sheets_per_sig.length
    ? activePlan.sheets_per_sig
    : [Math.max(1, imp?.sheets_per_signature ?? 4)];
  // Pass the unfiltered document page count so `preview_imposition` never applies `page_range` twice.
  const logicalPages =
    diagnostics?.total_pages ?? pdf?.page_count ?? vol?.estimated_pages ?? null;

  const studioCommitOpts = {
    captureScope: () => {
      const { projectGen, activeVolumeId: vid } = storeApi.getState();
      return { projectGen, activeVolumeId: vid };
    },
    isScopeCurrent: (cap: { projectGen: number; activeVolumeId: number }) => {
      const cur = storeApi.getState();
      return cur.projectGen === cap.projectGen && cur.activeVolumeId === cap.activeVolumeId;
    },
    readError: () => {
      const cur = storeApi.getState();
      return (cur.lastError && cur.problemLog[0]?.message) || null;
    },
  };

  const fallbackFieldError = t('errors.invalidSettings');
  const customSigsError = (raw: string) =>
    bounds ? parseCustomSigDraft(raw, bounds.sheets_per_signature, t).error : null;

  const customSigsField = useBlurCommitField(
    imp?.custom_signatures?.join(', ') ?? '',
    // `validate` has already refused a malformed draft before `save` runs.
    async (raw, scope) => {
      if (!bounds) return false;
      const { list } = parseCustomSigDraft(raw, bounds.sheets_per_signature, t);
      const ok = await updateImposition({ custom_signatures: list });
      // A reply for another book or volume must not mark this dialog dirty.
      if (studioCommitOpts.isScopeCurrent(scope)) setCustomSigsInvalid(!ok);
      return ok;
    },
    fallbackFieldError,
    {
      ...studioCommitOpts,
      validate: (raw) => {
        const err = customSigsError(raw);
        setCustomSigsInvalid(Boolean(err));
        return err;
      },
    },
  );

  const pageRangeField = useBlurCommitField(
    imp?.page_range ?? '',
    async (raw, scope) => {
      const { normalized } = validatePageRangeDraft(raw, compiledTotalPages, t);
      const ok = await updateImposition({ page_range: normalized });
      if (studioCommitOpts.isScopeCurrent(scope)) setPageRangeInvalid(!ok);
      return ok;
    },
    fallbackFieldError,
    {
      ...studioCommitOpts,
      validate: (raw) => {
        const err = validatePageRangeDraft(raw, compiledTotalPages, t).error;
        setPageRangeInvalid(Boolean(err));
        return err;
      },
    },
  );

  // The field objects are new each render; their callbacks are stable, so the effect below runs
  // only when the volume changes.
  const { cancel: cancelCustomSigs, commit: commitCustomSigs } = customSigsField;
  const { cancel: cancelPageRange, commit: commitPageRange } = pageRangeField;
  const cancelPendingTextDrafts = useCallback(() => {
    cancelCustomSigs();
    cancelPageRange();
    setCustomSigsInvalid(false);
    setPageRangeInvalid(false);
  }, [cancelCustomSigs, cancelPageRange, setCustomSigsInvalid, setPageRangeInvalid]);

  // Clear pending text drafts whenever the user switches to a different volume.
  useEffect(() => {
    cancelPendingTextDrafts();
  }, [activeVolumeId, cancelPendingTextDrafts]);

  const flushAllTextDrafts = useCallback(async (): Promise<boolean> => {
    const results = await Promise.all([commitCustomSigs(), commitPageRange()]);
    return results.every(Boolean);
  }, [commitCustomSigs, commitPageRange]);

  const dirtyGuard = useDirtyGuard(
    customSigsInvalid || pageRangeInvalid || Boolean(customSigsField.error || pageRangeField.error),
    cancelPendingTextDrafts,
    () =>
      isCustomSigsInvalid() ||
      isPageRangeInvalid() ||
      Boolean(customSigsField.error || pageRangeField.error),
  );

  // Track which view is currently rendered so the creep preview query activates only when needed.
  const [renderedView, setRenderedView] = useState<ImposePreviewTab>('signatures');

  const isCreep = renderedView === 'creep';
  const livePreview = useImpositionPreview(
    imposeOptionsOpen ? imp ?? null : null,
    {
      logical_pages: logicalPages,
      source_page_w_mm: sourcePage?.w ?? null,
      source_page_h_mm: sourcePage?.h ?? null,
      upright_source: uprightSource,
      caliper_mm: caliperMm,
      margin_inner_mm: marginInnerMm,
      margin_outer_mm: capabilities.can_typeset && layout ? layout.margin_outer_mm : null,
      is_back: !isCreep && side === 'back',
      sheet_in_sig: isCreep || innerSheet ? INNER_SHEET_IN_SIG : 0,
      include_light_table: renderedView === 'duplex',
    },
    isCreep,
  );

  const sheetsPerSig = livePreview.preview?.plan.sheets_per_sig.length
    ? livePreview.preview.plan.sheets_per_sig
    : fallbackSheetsPerSig;
  // A shortcut for one gathering must not inherit blanks from the old binding
  // or turn a word-count estimate into a permanent sheet count.
  const minimumSheets = compiledTotalPages ? livePreview.preview?.plan.minimum_sheets ?? 0 : 0;
  const summary = livePreview.preview?.summary ?? volumeSettings?.imposition_summary ?? null;

  const focusSewing = useCallback(
    (mode: SewingMarksMode) => {
      if (mode === 'signature_center') {
        setSide(summary?.centerfold_is_back ? 'back' : 'front');
        setInnerSheet(true);
      } else {
        setSide('front');
        setInnerSheet(false);
      }
    },
    [summary?.centerfold_is_back],
  );

  const handlePatch = useCallback(
    (patch: Partial<ImposeOptionsFormValues>) => {
      if (Object.keys(patch).length === 0) return;
      if (patch.sewing_marks) {
        focusSewing(patch.sewing_marks.mode);
      } else if (patch.mark_tone !== undefined && imp?.sewing_marks?.mode === 'signature_center') {
        focusSewing('signature_center');
      } else if (
        patch.fold_marks !== undefined ||
        patch.trim_marks !== undefined ||
        patch.collation_marks !== undefined ||
        patch.spine_bounds_marks !== undefined ||
        patch.mark_tone !== undefined ||
        patch.mark_line_style !== undefined
      ) {
        setSide('front');
        setInnerSheet(false);
      } else if (
        patch.format !== undefined ||
        patch.sheet_width_mm !== undefined ||
        patch.sheet_height_mm !== undefined ||
        patch.sheet_margin_mm !== undefined ||
        patch.page_direction !== undefined ||
        patch.scaling_mode !== undefined ||
        patch.page_positioning !== undefined ||
        patch.source_rotation !== undefined
      ) {
        setInnerSheet(false);
      }
      if (canStageImposition(patch)) stageImposition(patch);
      else void updateImposition(patch);
    },
    [focusSewing, imp?.sewing_marks?.mode, stageImposition, updateImposition],
  );

  const handleSelectPreset = useCallback(
    (preset: SigPresetId) => {
      if (!imp || !bounds) return;
      const { bookletDisabled } = resolveSigPreset(
        imp,
        minimumSheets,
        livePreview.fresh,
        bounds.sheets_per_signature.max,
      );
      const sheetsPerSignature =
        preset === 'standard'
          ? PRESET_STANDARD_SHEETS
          : preset === 'booklet' && !bookletDisabled
            ? minimumSheets
            : preset === 'perfect'
              ? PRESET_PERFECT_SHEETS
              : null;
      if (sheetsPerSignature === null) return;
      cancelCustomSigs();
      setCustomSigsInvalid(false);
      void updateImposition({
        custom_signatures: null,
        sheets_per_signature: sheetsPerSignature,
      });
    },
    [imp, bounds, minimumSheets, livePreview.fresh, cancelCustomSigs, setCustomSigsInvalid, updateImposition],
  );

  const handleSelectSheetPreset = useCallback(
    (presetId: string, values: ImposeOptionsFormValues) => {
      if (presetId === 'custom') {
        setForcedCustomAtDims({ w: values.sheet_width_mm, h: values.sheet_height_mm });
        return;
      }
      setForcedCustomAtDims(null);
      const preset = SHEET_PRESETS.find((p) => p.id === presetId);
      if (!preset) return;
      const portrait = values.sheet_height_mm > values.sheet_width_mm;
      const w = portrait ? preset.short : preset.long;
      const h = portrait ? preset.long : preset.short;
      setInnerSheet(false);
      void updateImposition({ sheet_width_mm: w, sheet_height_mm: h });
    },
    [updateImposition],
  );

  const handleSelectOrientation = useCallback(
    (orientation: 'portrait' | 'landscape', values: ImposeOptionsFormValues) => {
      const short = Math.min(values.sheet_width_mm, values.sheet_height_mm);
      const long = Math.max(values.sheet_width_mm, values.sheet_height_mm);
      const nextW = orientation === 'portrait' ? short : long;
      const nextH = orientation === 'portrait' ? long : short;
      if (forcedCustomAtDims) {
        setForcedCustomAtDims({ w: nextW, h: nextH });
      }
      setInnerSheet(false);
      void updateImposition({ sheet_width_mm: nextW, sheet_height_mm: nextH });
    },
    [forcedCustomAtDims, updateImposition],
  );

  const handleEditStack = useCallback(
    (mm: number, sheets: number) => {
      setStackMm(mm);
      setStackSheets(sheets);
      if (!bounds) return;
      const calc = caliperFromStack(mm, sheets, bounds.paper_caliper_mm);
      if (calc?.inRange && calc.caliperMm !== caliperMm) {
        stageImposition({ paper_caliper_mm: calc.caliperMm });
      }
    },
    [bounds, caliperMm, stageImposition],
  );

  const handleCaliperChange = useCallback(
    (nextCaliper: number) => {
      setStackMm(stackHeightForCaliper(nextCaliper, stackSheets, defaultCaliperMm));
      stageImposition({ paper_caliper_mm: nextCaliper });
    },
    [stackSheets, defaultCaliperMm, stageImposition],
  );

  // Valid entries apply on the way out; a refused one asks first (Discard / Keep editing), as Close
  // does, so the Map and a jump from it never drop it without a word.
  const handleOpenSignaturesMap = useCallback(
    (dialog: QDialogActions) =>
      leaveAfterFlush(
        flushAllTextDrafts,
        () => storeApi.getState().activeModal?.kind === 'imposeOptions',
        () =>
          dialog.requestGuard(() => {
            setSignaturesDialogOpen(true, { returnToImposeOptions: true });
            setImposeOptionsOpen(false);
          }),
      ),
    [flushAllTextDrafts, storeApi, setSignaturesDialogOpen, setImposeOptionsOpen],
  );

  const liveWarnings = livePreview.preview?.structured_warnings;
  const planWarnings = useMemo(() => {
    const saved = toStructuredList(volumeSettings?.structured_warnings, volumeSettings?.warnings);
    // The schematic knows a single trim size. For mixed PDFs keep the
    // engine's checks against every selected source page.
    const fromPreview = (code: WarningCode) => {
      if (code === 'back_page_clipped' || code === 'creep_clips_page' || code === 'pages_scaled_down') {
        return Boolean(pdf && !pdf.mixed_page_sizes);
      }
      return previewWarningCodes.has(code);
    };
    const warnings = liveWarnings
      ? [...saved.filter((w) => !fromPreview(w.code)), ...liveWarnings.filter((w) => fromPreview(w.code))]
      : saved;
    return warnings.filter((w) => !isInformationalWarning(w));
  }, [volumeSettings?.structured_warnings, volumeSettings?.warnings, liveWarnings, pdf]);

  if (!imp || !bounds || !volumeSettings) return null;

  const customSheetForced =
    forcedCustomAtDims !== null &&
    Math.abs(imp.sheet_width_mm - forcedCustomAtDims.w) < 0.01 &&
    Math.abs(imp.sheet_height_mm - forcedCustomAtDims.h) < 0.01;

  const stackCalc = caliperFromStack(stackMm, stackSheets, bounds.paper_caliper_mm);
  const stackRangeError =
    stackCalc && !stackCalc.inRange
      ? t('impose.caliperStackRange', {
          mm: formatNumber(stackCalc.caliperMm, 3, 3),
          min: formatNumber(bounds.paper_caliper_mm.min, 2, 2),
          max: formatNumber(bounds.paper_caliper_mm.max, 2, 2),
        })
      : null;

  const maxSewingStations = summary?.max_sewing_stations ?? bounds.sewing_stations.max;
  const effectiveBounds = {
    ...bounds,
    sewing_stations: {
      ...bounds.sewing_stations,
      max: Math.min(bounds.sewing_stations.max, maxSewingStations),
    },
  };

  const sections = buildImposeOptionsSections({
    bounds: effectiveBounds,
    summary,
    minimumSheets,
    previewFresh: livePreview.fresh,
    uprightSource,
    customSheetForced,
    stackSheets,
    stackMm,
    stackRangeError,
    customSigsField,
    pageRangeField,
    t,
    formatNumber,
    onSelectPreset: handleSelectPreset,
    onSelectSheetPreset: handleSelectSheetPreset,
    onSelectOrientation: handleSelectOrientation,
    onEditStack: handleEditStack,
    onCaliperChange: handleCaliperChange,
    onCustomSigsDraftChange: (next) => {
      setCustomSigsInvalid(Boolean(customSigsError(next)));
    },
    onPageRangeDraftChange: (next) => {
      const err = validatePageRangeDraft(next, compiledTotalPages, t).error;
      setPageRangeInvalid(Boolean(err));
    },
    onOpenSignaturesMap: handleOpenSignaturesMap,
  });

  const formValues: ImposeOptionsFormValues = {
    ...imp,
    paper_caliper_mm: caliperMm,
  };

  const hasTextDraft = customSigsField.draft !== null || pageRangeField.draft !== null;
  const atDefaults = !hasTextDraft && isImposeOptionsAtDefaults(imp, caliperMm, bounds);

  const format = imp.format ?? 'folio';
  const defaultCreepView: CreepView = format === 'folio' ? 'stacked' : 'sheet';
  const creepView = creepPick && creepPick.format === format ? creepPick.view : defaultCreepView;

  // When the guided tutorial asks the user to configure Sewing Marks inside Impose Options,
  // open directly on the Printed Marks section so the target control is immediately visible.
  const tutorialWantsMarks =
    tutorialStep !== null && STEPS[tutorialStep]?.id === 'impose';

  const stale = renderedView !== 'signatures' && !livePreview.fresh && !livePreview.error;

  return (
    <QOptionsDialog<ImposeOptionsFormValues, ImposePreviewLink, ImposePreviewTab>
      open={imposeOptionsOpen}
      suspended={imposeOptionsSuspended}
      onOpenChange={setImposeOptionsOpen}
      title={t('impose.optionsTitle')}
      size="xl"
      testId="impose-options-dialog"
      sections={sections}
      values={formValues}
      bounds={effectiveBounds}
      onChange={handlePatch}
      dirtyGuard={dirtyGuard}
      initialSectionId={tutorialWantsMarks ? 'marks' : 'signatures'}
      revealSelector={spotlight?.selector ?? null}
      onFlushDrafts={flushAllTextDrafts}
      sideTop={
        planWarnings.length > 0 ? (
          <div role="status" className={styles.warningsBanner} data-testid="impose-options-warnings">
            {planWarnings.map((w, idx) => (
              <span key={idx}>{formatStructuredWarning(w, i18n)}</span>
            ))}
          </div>
        ) : undefined
      }
      labels={{
        showPreview: t('bookOpt.showPreview'),
        hidePreview: t('bookOpt.hidePreview'),
        previewToggleTestId: 'btn-toggle-options-preview',
      }}
      preview={{
        ariaLabel: t('impose.preview.tabsLabel'),
        viewSwitchAriaLabel: t('impose.preview.tabsLabel'),
        viewSwitchTestId: 'impose-preview-mode',
        testId: 'impose-options-preview',
        stageTestId: 'impose-preview-stage',
        pending: stale,
        onViewChange: setRenderedView,
        pendingLabel: t('status.updating'),
        offViewForPart: (part, currentView) => viewForImposeLink(part, currentView),
        views: [
          {
            id: 'signatures',
            label: t('impose.preview.tabSignatures'),
            testId: 'impose-preview-folding',
          },
          {
            id: 'sheet',
            label: t('impose.preview.tabSheet'),
            testId: 'impose-preview-sheet',
          },
          {
            id: 'duplex',
            label: t('impose.preview.tabDuplex'),
            testId: 'impose-preview-duplex',
          },
          {
            id: 'creep',
            label: t('impose.preview.tabCreep'),
            testId: 'impose-preview-creep-tab',
          },
        ],
        render: (ctx) => {
          // Isolate printed ink without changing the user's guide preference on the canvas.
          const inspectingMarks = ctx.sectionId === 'marks' && ctx.view === 'sheet';
          const rendered = renderImposeOptionsPreview({
            ctx,
            imp,
            bounds: effectiveBounds,
            preview: livePreview.preview,
            previewError: livePreview.error,
            onRetry: livePreview.retry,
            summary,
            sheetsPerSig,
            caliperMm,
            side,
            onSideChange: setSide,
            innerSheet,
            rotated: rotateView,
            onToggleRotated: () => setRotateView((v) => !v),
            showGuides: inspectingMarks ? markGuides : showPrintGuides,
            onToggleGuides: inspectingMarks
              ? () => setMarkGuides((shown) => !shown)
              : () => setShowPrintGuides(!showPrintGuides),
            creepView,
            onCreepViewChange: (view) => setCreepPick({ format, view }),
            t,
            formatNumber,
          });
          return {
            ...rendered,
            figure: (
              <>
                <PreviewViewSync
                  view={ctx.view}
                  onView={setRenderedView}
                  inspectingMarks={inspectingMarks}
                  onEnterMarks={() => {
                    if (imp.sewing_marks?.mode === 'signature_center' && (!ctx.activePart || ctx.isLinked('sewing'))) {
                      focusSewing('signature_center');
                    }
                  }}
                />
                {rendered.figure}
              </>
            ),
          };
        },
      }}
      footer={{
        reset: {
          label: t('impose.resetDefaults'),
          icon: <RotateCcw size={13} />,
          atDefaults,
          testId: 'impose-options-reset',
          onReset: () => {
            cancelPendingTextDrafts();
            setResetNonce((n) => n + 1);
            void updateImposition(buildImposeDialogResetPatch(bounds));
          },
        },
        closeLabel: t('common.close'),
        closeTestId: 'impose-options-close',
      }}
    />
  );
}
