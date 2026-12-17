import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react';
import {
  formatStructuredWarningAtPage,
  isInformationalWarning,
  toStructuredList,
} from '@/client/humanizeError';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import type {
  ImpositionFormat,
  ImpositionPreviewQuery,
  SewingMarksMode,
} from '@/client/types';
import { isSheetImpositionOnlyWarning } from '@/features/panels/inspectorWarnings';
import { STEPS } from '@/features/tutorial/steps';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useOptionDrafts } from '@/features/useOptionDrafts';
import { useI18n } from '@/i18n';
import { selectCurrentSheets, suspendedModalOf } from '@/state/store/helpers';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QOptionsDialog, type QDialogActions, useBlurCommitField } from '@/ui';
import { RotateCcw } from '@/ui/icons';
import {
  caliperFromStack,
  caliperStackNote,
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
  type ImposeSheetFace,
  faceForImposeLink,
  isImposeOptionsAtDefaults,
  markLinkOfField,
  parseCustomSigDraft,
  PRESET_PERFECT_SHEETS,
  PRESET_STANDARD_SHEETS,
  resolveSigPreset,
  sheetFaceQuery,
  singleFaceMarks,
  type SigPresetId,
  viewForImposeLink,
} from './imposeOptionsModel';
import { type CreepView, renderImposeOptionsPreview, sheetPickerCandidate } from './ImposePreview';
import { useImpositionPreview } from './useImpositionPreview';
import styles from './ImposeOptions.module.css';

/**
 * Reports the view the shell drew. The shell calls `onViewChange` only for tab clicks; it sets the
 * view without calling it on open, on a reveal and when a focused field follows its section, so
 * this effect catches those, one render late.
 */
function PreviewViewSync({
  view,
  onView,
  sectionId,
  onSection,
  inspectingMarks,
  onEnterMarks,
}: {
  view: ImposePreviewTab;
  onView: (v: ImposePreviewTab) => void;
  sectionId: string;
  onSection: (id: string) => void;
  inspectingMarks: boolean;
  onEnterMarks: () => void;
}) {
  useEffect(() => {
    onView(view);
  }, [view, onView]);
  const enterSection = useEffectEvent(onSection);
  useEffect(() => {
    enterSection(sectionId);
  }, [sectionId]);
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
  const showFace = useCallback((face: ImposeSheetFace) => {
    setSide(face.side);
    setInnerSheet(face.inner);
  }, []);
  // The section the figure last followed, so leaving Printed marks can bring back the outer front.
  const shownSection = useRef<string | null>(null);
  const [wasOpen, setWasOpen] = useState(imposeOptionsOpen);
  if (wasOpen !== imposeOptionsOpen) {
    setWasOpen(imposeOptionsOpen);
    // Each opening starts on the face its section is about, not where the last one left off.
    if (imposeOptionsOpen && sheetPickerCandidate()) {
      setSide('front');
      setInnerSheet(false);
    }
  }
  const [rotateView, setRotateView] = useState(false);
  const [markGuides, setMarkGuides] = useState(false);
  const [creepPick, setCreepPick] = useState<{ format: ImpositionFormat; view: CreepView } | null>(
    null,
  );
  const [editedPreset, setEditedPreset] = useState<string | null>(null);
  const sheetPreset = imp ? matchedSheetPresetId(imp) : null;
  if (editedPreset !== null && editedPreset !== sheetPreset) setEditedPreset(null);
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
      setEditedPreset(null);
    }
    if (
      reset ||
      caliperFromStack(stackMm, sheets, bounds)?.caliperMm !== caliperMm
    ) {
      setStackMm(stackHeightForCaliper(caliperMm, sheets, defaultCaliperMm));
    }
  }

  // The creep figure can try out stock that a book cannot save. Every other view keeps the saved one.
  const stackCalc = bounds ? caliperFromStack(stackMm, stackSheets, bounds) : null;
  const trialCaliperMm = stackCalc?.range === 'preview' ? stackCalc.caliperMm : null;

  // Dirty guard intercepts close/Escape when either blur-commit field holds an invalid or refused
  // draft (valid drafts commit automatically on blur, Enter, section switch, and close).
  const [customSigsInvalid, setCustomSigsInvalid, isCustomSigsInvalid] = useDirtyState();
  const [pageRangeInvalid, setPageRangeInvalid, isPageRangeInvalid] = useDirtyState();

  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const layout = volumeSettings?.layout;
  const sourcePage = pdf ? null : layout;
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
  // PDF counts and page boxes come from the session. For manuscripts send the count before filtering.
  const logicalPages = pdf ? null : diagnostics?.total_pages ?? vol?.estimated_pages ?? null;

  const { flush, fieldOptions, invalidate } = useOptionDrafts('imposeOptions');
  const fallbackFieldError = t('errors.invalidSettings');
  const customSigsError = (raw: string) =>
    bounds ? parseCustomSigDraft(raw, bounds.sheets_per_signature, t).error : null;

  const customSigsField = useBlurCommitField(
    imp?.custom_signatures?.join(', ') ?? '',
    // `validate` has already refused a malformed draft before `save` runs.
    async (raw) => {
      if (!bounds) return false;
      const { list } = parseCustomSigDraft(raw, bounds.sheets_per_signature, t);
      return updateImposition({ custom_signatures: list });
    },
    fallbackFieldError,
    {
      ...fieldOptions,
      validate: customSigsError,
      onInvalidChange: setCustomSigsInvalid,
    },
  );

  const pageRangeField = useBlurCommitField(
    imp?.page_range ?? '',
    (raw, _scope, onInvalid) => updateImposition({ page_range: raw }, onInvalid),
    fallbackFieldError,
    { ...fieldOptions, onInvalidChange: setPageRangeInvalid },
  );

  // The field objects are new each render; their callbacks are stable, so the effect below runs
  // only when the volume changes.
  const { cancel: cancelCustomSigs, commit: commitCustomSigs } = customSigsField;
  const { cancel: cancelPageRange, commit: commitPageRange } = pageRangeField;
  const cancelPendingTextDrafts = useCallback(() => {
    cancelCustomSigs();
    cancelPageRange();
  }, [cancelCustomSigs, cancelPageRange]);

  // Clear pending text drafts whenever the user switches to a different volume.
  useEffect(() => {
    cancelPendingTextDrafts();
  }, [activeVolumeId, cancelPendingTextDrafts]);

  const flushAllTextDrafts = useCallback(async (dialog?: QDialogActions): Promise<boolean> => {
    const { current, failed } = await flush([commitCustomSigs, commitPageRange]);
    if (!current()) return false;
    // A refused Map request must offer Keep editing or Discard, just like Close.
    dialog?.requestGuard(() => {
      setSignaturesDialogOpen(true, { returnToImposeOptions: true });
      setImposeOptionsOpen(false);
    });
    return failed < 0;
  }, [flush, commitCustomSigs, commitPageRange, setSignaturesDialogOpen, setImposeOptionsOpen]);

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
  const previewQuery: ImpositionPreviewQuery = {
    logical_pages: logicalPages,
    source_page_w_mm: sourcePage?.trim_width_mm ?? null,
    source_page_h_mm: sourcePage?.trim_height_mm ?? null,
    upright_source: uprightSource,
    caliper_mm: caliperMm,
    margin_inner_mm: marginInnerMm,
    margin_outer_mm: capabilities.can_typeset && layout ? layout.margin_outer_mm : null,
    ...(isCreep
      ? { is_back: false, sheet_target: 'innermost_of_largest' }
      : sheetFaceQuery({
          side,
          // With the sheet picker, only Sheet layout says which sheet it draws.
          inner: innerSheet && (renderedView === 'sheet' || !sheetPickerCandidate()),
        })),
    include_light_table: renderedView === 'duplex',
  };
  // Only the compiled book knows which versos and inserted leaves are blank.
  const previewSource = pdf || compiledTotalPages ? activeVolumeId : undefined;
  const livePreview = useImpositionPreview(imposeOptionsOpen ? imp ?? null : null, previewQuery, previewSource);
  // Paper on trial changes only the Creep figure. Settings and warnings keep describing the book.
  const onTrial = isCreep && trialCaliperMm !== null;
  const trialPreview = useImpositionPreview(
    imposeOptionsOpen && onTrial ? imp ?? null : null,
    { ...previewQuery, caliper_mm: trialCaliperMm ?? caliperMm },
    previewSource,
  );
  const figurePreview = onTrial
    ? { ...trialPreview, preview: trialPreview.preview ?? livePreview.preview }
    : livePreview;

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

  const centerfoldIsBack = summary?.centerfold_is_back ?? false;

  /**
   * With the sheet picker, a change to a setting whose marks print on one face brings up that
   * face. Marks that print on every sheet keep the face in view.
   */
  const followMarkFace = useCallback(
    (patch: Partial<ImposeOptionsFormValues>) => {
      const next = imp ? { ...imp, ...patch } : null;
      for (const field of Object.keys(patch)) {
        const link = markLinkOfField(field);
        const face = link && next ? faceForImposeLink(link, next, centerfoldIsBack) : null;
        if (face) {
          showFace(face);
          return;
        }
      }
      if (patch.sewing_marks?.mode === 'all_folios') setSide('front');
    },
    [imp, centerfoldIsBack, showFace],
  );

  const handlePatch = useCallback(
    (patch: Partial<ImposeOptionsFormValues>) => {
      if (Object.keys(patch).length === 0) return;
      invalidate();
      if (sheetPickerCandidate()) {
        followMarkFace(patch);
      } else if (patch.sewing_marks) {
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
      }
      if (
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
    [invalidate, followMarkFace, focusSewing, imp?.sewing_marks?.mode, stageImposition, updateImposition],
  );

  // A picked sheet opens on the side that carries its own marks, if one does.
  const pickSheet = useCallback(
    (inner: boolean) => {
      setInnerSheet(inner);
      const face = imp ? singleFaceMarks(imp, centerfoldIsBack).find((f) => f.inner === inner) : undefined;
      if (face) setSide(face.side);
    },
    [imp, centerfoldIsBack],
  );

  // With the sheet picker, a press in a setting whose marks print on one face brings up that face.
  // Keys only point at a setting: they bring it up by changing it.
  const pressSetting = useEffectEvent((target: EventTarget | null) => {
    if (!sheetPickerCandidate() || !imp || !(target instanceof Element)) return;
    const field = target.closest('[data-field]')?.getAttribute('data-field');
    const link = field ? markLinkOfField(field) : null;
    const face = link ? faceForImposeLink(link, imp, centerfoldIsBack) : null;
    if (face) showFace(face);
  });
  useEffect(() => {
    if (!imposeOptionsOpen || imposeOptionsSuspended) return;
    const onPointerDown = (ev: PointerEvent) => pressSetting(ev.target);
    document.addEventListener('pointerdown', onPointerDown, true);
    return () => document.removeEventListener('pointerdown', onPointerDown, true);
  }, [imposeOptionsOpen, imposeOptionsSuspended]);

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
        setEditedPreset(matchedSheetPresetId(values));
        return;
      }
      setEditedPreset(null);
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
      setInnerSheet(false);
      void updateImposition({ sheet_width_mm: nextW, sheet_height_mm: nextH });
    },
    [updateImposition],
  );

  const handleEditStack = useCallback(
    (mm: number, sheets: number) => {
      setStackMm(mm);
      setStackSheets(sheets);
      if (!bounds) return;
      const calc = caliperFromStack(mm, sheets, bounds);
      if (calc?.range === 'saved' && calc.caliperMm !== caliperMm) {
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

  const liveWarnings = livePreview.preview?.structured_warnings;
  const planWarnings = useMemo(() => {
    const saved = toStructuredList(volumeSettings?.structured_warnings, volumeSettings?.warnings);
    const warnings = liveWarnings
      ? [...saved.filter((w) => !isSheetImpositionOnlyWarning(w)), ...liveWarnings.filter(isSheetImpositionOnlyWarning)]
      : saved;
    return warnings.filter((w) => !isInformationalWarning(w));
  }, [volumeSettings?.structured_warnings, volumeSettings?.warnings, liveWarnings]);

  if (!imp || !bounds || !volumeSettings) return null;

  const customSheetForced = editedPreset !== null && editedPreset === sheetPreset;

  const stackNote = stackCalc && stackCalc.range !== 'saved' ? caliperStackNote(stackCalc, bounds, i18n) : null;

  const maxSewingStations = summary?.max_sewing_stations ?? bounds.sewing_stations.max;
  const effectiveBounds = {
    ...bounds,
    sewing_stations: {
      ...bounds.sewing_stations,
      max: Math.min(bounds.sewing_stations.max, maxSewingStations),
    },
  };

  const cut = planWarnings.find((w) => w.detail?.kind === 'mixed_size_marks_suppressed');
  const estimatedRange = compiledTotalPages === null && planWarnings.some(
    (w) => w.code === 'page_range_applied' || w.code === 'page_range_invalid',
  );
  const sections = buildImposeOptionsSections({
    bounds: effectiveBounds,
    summary,
    unsafeCut: cut?.detail?.kind === 'mixed_size_marks_suppressed'
      ? { ...cut.detail, reason: formatStructuredWarningAtPage(cut, i18n) }
      : undefined,
    minimumSheets,
    previewFresh: livePreview.fresh,
    uprightSource,
    customSheetForced,
    stackSheets,
    stackMm,
    stackNote,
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
    onOpenSignaturesMap: flushAllTextDrafts,
  });

  const formValues: ImposeOptionsFormValues = {
    ...imp,
    paper_caliper_mm: caliperMm,
  };

  const hasTextDraft = customSigsField.draft !== null || pageRangeField.draft !== null;
  const atDefaults = !hasTextDraft && isImposeOptionsAtDefaults(imp, caliperMm, bounds);

  const format = imp.format ?? 'folio';
  const defaultCreepView: CreepView = format === 'folio' ? 'edge' : 'sheet';
  const creepView = creepPick && creepPick.format === format ? creepPick.view : defaultCreepView;

  // When the guided tutorial asks the user to configure Sewing Marks inside Impose Options,
  // open directly on the Printed Marks section so the target control is immediately visible.
  const tutorialWantsMarks =
    tutorialStep !== null && STEPS[tutorialStep]?.id === 'impose';

  const stale = renderedView !== 'signatures' && !figurePreview.fresh && !figurePreview.error;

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
      sideNotice={
        planWarnings.length > 0 ? (
          <div role="status" className={styles.warningsBanner} data-testid="impose-options-warnings">
            {estimatedRange && <span>{t('bookOpt.previewEstimatedTip')}</span>}
            {planWarnings.map((w, idx) => (
              <span key={idx}>{formatStructuredWarningAtPage(w, i18n)}</span>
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
        onViewChange: (view, reason) => {
          if (reason === 'manual') invalidate();
          setRenderedView(view);
        },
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
            preview: figurePreview.preview,
            previewError: figurePreview.error,
            onRetry: figurePreview.retry,
            summary,
            sheetsPerSig,
            caliperMm,
            trialCaliper: trialCaliperMm !== null && stackNote
              ? { mm: trialCaliperMm, tip: stackNote.text }
              : null,
            side,
            onSideChange: setSide,
            innerSheet,
            onInnerSheetChange: pickSheet,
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
                  sectionId={ctx.sectionId}
                  onSection={(id) => {
                    const left = shownSection.current;
                    shownSection.current = id;
                    // Other sections are about the outer sheet. Printed marks may have turned it over.
                    if (!sheetPickerCandidate() || id === 'marks') return;
                    setInnerSheet(false);
                    if (left === 'marks') setSide('front');
                  }}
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
