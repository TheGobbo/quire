import { useCallback, useEffect, useId, useMemo, useState } from 'react';
import type { ImpositionPatch, ImpositionPreviewQuery, ImpositionSpec } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useActiveSignature } from '@/features/canvas/useActiveSignature';
import { renderSignatureFolding } from '@/features/imposeFigures/ImposePreview';
import {
  ImposePlanNotice,
  imposePlanWarnings,
  pageRangeEstimated,
} from '@/features/imposeFigures/ImposePlanNotice';
import { useImpositionPreview } from '@/features/imposeFigures/useImpositionPreview';
import { printPass } from '@/features/printSummary';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useOptionDrafts } from '@/features/useOptionDrafts';
import { useSectionReset } from '@/features/useSectionReset';
import { useI18n } from '@/i18n';
import { holdsOutputButtons, selectCurrentSheets, selectTextDraftCount } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import {
  type QDialogActions,
  QButton,
  QOptionsDialog,
  useBlurCommitField,
  useOptionsDialogActions,
  usePhoneLayout,
} from '@/ui';
import { Package, RotateCcw } from '@/ui/icons';
import { buildSignaturesSections } from './signatures.options';
import {
  type MapPart,
  mapPartPointer,
  SignatureMapLegend,
  SignatureMapRows,
  type SignatureMapRowsProps,
} from './SignatureMap';
import {
  parseCustomSigDraft,
  PRESET_PERFECT_SHEETS,
  PRESET_STANDARD_SHEETS,
  resolveSigPreset,
  SIGNATURE_ROW_TESTID,
  SIGNATURES_RESET_FIELDS,
  type SignaturesPart,
  type SignaturesView,
  type SigPresetId,
  viewForSignaturesPart,
} from './signaturesModel';

/** The rows' View Sheet leaves the dialog through its guard, like Close. */
function GuardedSignatureRows({
  onJump,
  onDownload,
  ...props
}: Omit<SignatureMapRowsProps, 'onJump' | 'onDownload'> & {
  onJump: (sig: number, dialog: QDialogActions) => void;
  onDownload: (sig: number, dialog: QDialogActions) => void;
}) {
  const dialog = useOptionsDialogActions();
  return (
    <SignatureMapRows
      {...props}
      onJump={(sig) => onJump(sig, dialog)}
      onDownload={(sig) => onDownload(sig, dialog)}
    />
  );
}

/**
 * The one home of the signature plan: how sheets gather into signatures, the pages they print,
 * blank placement and flyleaves, beside the folded gathering and the map of every signature with
 * its own PDF and the ZIP of all of them. Mounted once at app level so it opens from any view.
 */
export function SignaturesDialog() {
  const i18n = useI18n();
  const { t, tp } = i18n;
  const passId = useId();
  const phone = usePhoneLayout();
  const {
    structure,
    isPdfProject,
    activeVolumeId,
    volumeSettings,
    imposedOutput,
    impositionPending,
    diagnostics,
    held,
    canvasView,
    spotlight,
    opensOnMap,
    open,
    setOpen,
    jumpToSignature,
    switchCanvasView,
    downloadSignaturePdf,
    downloadAllSignaturesZip,
    updateImposition,
    textDraftCount,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    imposedOutput: selectCurrentSheets(s),
    impositionPending: s.impositionPending,
    diagnostics: s.diagnostics,
    held: holdsOutputButtons(s),
    canvasView: s.canvasView,
    spotlight: s.spotlight,
    open: s.activeModal?.kind === 'signatures',
    // The map holds the signature rows, so a way in that promises it or names a row opens there.
    opensOnMap:
      (s.activeModal?.kind === 'signatures' && s.activeModal.view === 'map') ||
      Boolean(s.spotlight?.selector.includes(SIGNATURE_ROW_TESTID)),
    setOpen: s.setSignaturesDialogOpen,
    jumpToSignature: s.jumpToSignature,
    switchCanvasView: s.switchCanvasView,
    downloadSignaturePdf: s.downloadSignaturePdf,
    downloadAllSignaturesZip: s.downloadAllSignaturesZip,
    updateImposition: s.updateImposition,
    textDraftCount: selectTextDraftCount(s),
  }));
  const [zipExporting, setZipExporting] = useState(false);
  const [mapHover, setMapHover] = useState<MapPart | null>(null);
  // A pointer that left with the map or the dialog leaves nothing lit for the next look.
  const [hoverOpen, setHoverOpen] = useState(open);
  if (hoverOpen !== open) {
    setHoverOpen(open);
    setMapHover(null);
  }
  const { flush, fieldOptions, invalidate } = useOptionDrafts('signatures');
  const sectionReset = useSectionReset();

  const imp = volumeSettings?.imposition;
  const bounds = volumeSettings?.bounds.imposition;
  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const layout = volumeSettings?.layout;
  const compiledTotalPages = diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? null;
  const activeVolEst = structure?.volumes.find((v) => v.volume_id === activeVolumeId);

  // The dirty guard holds Close and Escape while a text field keeps an invalid or refused draft;
  // a valid draft commits on blur, Enter, section switch and Close.
  const [customSigsInvalid, setCustomSigsInvalid, isCustomSigsInvalid] = useDirtyState();
  const [pageRangeInvalid, setPageRangeInvalid, isPageRangeInvalid] = useDirtyState();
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
    { ...fieldOptions, validate: customSigsError, onInvalidChange: setCustomSigsInvalid },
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
  useEffect(() => {
    cancelPendingTextDrafts();
  }, [activeVolumeId, cancelPendingTextDrafts]);

  const flushAllTextDrafts = useCallback(async (): Promise<boolean> => {
    const { current, failed } = await flush([commitCustomSigs, commitPageRange]);
    return current() && failed < 0;
  }, [flush, commitCustomSigs, commitPageRange]);

  const dirtyGuard = useDirtyGuard(
    customSigsInvalid || pageRangeInvalid || Boolean(customSigsField.error || pageRangeField.error),
    cancelPendingTextDrafts,
    () =>
      isCustomSigsInvalid() ||
      isPageRangeInvalid() ||
      Boolean(customSigsField.error || pageRangeField.error),
  );

  // The core's live plan knows the sheets of a one-gathering booklet, and says when it is current.
  const previewQuery: ImpositionPreviewQuery = {
    logical_pages: pdf ? null : diagnostics?.total_pages ?? activeVolEst?.estimated_pages ?? null,
    source_page_w_mm: pdf ? null : layout?.trim_width_mm ?? null,
    source_page_h_mm: pdf ? null : layout?.trim_height_mm ?? null,
    upright_source: !pdf,
    caliper_mm: volumeSettings?.paper_caliper_mm ?? bounds?.paper_caliper_mm.default ?? null,
  };
  const previewSource = pdf || compiledTotalPages ? activeVolumeId : undefined;
  const livePreview = useImpositionPreview(open ? imp ?? null : null, previewQuery, previewSource);
  // Keep bar spacing, sewing positions and signature sizes on the same plan during edits.
  const currentPreview = livePreview.fresh ? livePreview.preview : null;
  const minimumSheets = compiledTotalPages ? currentPreview?.plan.minimum_sheets ?? 0 : 0;
  const summary = currentPreview?.summary ?? volumeSettings?.imposition_summary ?? null;

  // While the dialog is open the imposed PDF is deliberately not refreshed, so prefer the
  // live estimate (synced into diagnostics on every imposition patch).
  const plan =
    currentPreview?.plan ??
    diagnostics?.signature_plan ??
    activeVolEst?.estimated_signature_plan ??
    imposedOutput?.plan ??
    null;
  const activeSig = useActiveSignature(plan);
  // An uncompiled manuscript's plan comes from the core page estimate.
  const isEstimated = !isPdfProject && !diagnostics && !imposedOutput;

  const handlePatch = useCallback(
    (patch: Partial<ImpositionSpec>) => {
      if (Object.keys(patch).length === 0) return;
      invalidate();
      void updateImposition(patch as ImpositionPatch);
    },
    [invalidate, updateImposition],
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
      invalidate();
      cancelCustomSigs();
      setCustomSigsInvalid(false);
      void updateImposition({ custom_signatures: null, sheets_per_signature: sheetsPerSignature });
    },
    [imp, bounds, minimumSheets, livePreview.fresh, invalidate, cancelCustomSigs, setCustomSigsInvalid, updateImposition],
  );

  const handleDownloadAllZip = useCallback(async () => {
    if (zipExporting) return;
    setZipExporting(true);
    try {
      await downloadAllSignaturesZip();
    } finally {
      setZipExporting(false);
    }
  }, [zipExporting, downloadAllSignaturesZip]);

  const liveWarnings = currentPreview?.structured_warnings;
  const planWarnings = useMemo(
    () => imposePlanWarnings(volumeSettings ?? null, liveWarnings),
    [volumeSettings, liveWarnings],
  );

  if (!structure || !plan || !imp || !bounds || !volumeSettings) return null;

  const duplexMode = imp.duplex_mode ?? 'duplex';
  const passLabel = printPass(t, duplexMode);
  const pass = passLabel ? { label: passLabel, warn: duplexMode !== 'manual_duplex' } : null;
  // A settings change still on its way may renumber the rows. A redraw of the sheets does not.
  const busy = impositionPending || held;

  // A row's sheet opens, and a download leaves, once every draft has been saved or deliberately
  // discarded: a refused Gatherings draft asks first, so no output silently uses the saved plan.
  const afterDrafts = async (go: () => void) => {
    const { current } = await flush([commitCustomSigs, commitPageRange]);
    if (current()) go();
  };
  const viewSignature = (signature: number, dialog: QDialogActions) =>
    afterDrafts(() => dialog.requestCloseAnd(() => {
      if (canvasView !== 'imposed') switchCanvasView('imposed');
      void jumpToSignature(signature);
    }));
  const downloadSignature = (signature: number, dialog: QDialogActions) =>
    afterDrafts(() => dialog.requestGuard(() => void downloadSignaturePdf(signature)));

  const sections = buildSignaturesSections({
    bounds,
    minimumSheets,
    previewFresh: livePreview.fresh,
    customSigsField,
    pageRangeField,
    t,
    onSelectPreset: handleSelectPreset,
    onCustomSigsDraftChange: (next) => setCustomSigsInvalid(Boolean(customSigsError(next))),
  }).map((section) => ({
    ...section,
    // Gatherings drops its text drafts only once core confirms the reset.
    reset: section.id === 'gatherings'
      ? sectionReset(SIGNATURES_RESET_FIELDS.gatherings, {
        drafts: [customSigsField, pageRangeField],
        onBeforeReset: invalidate,
      })
      : sectionReset(SIGNATURES_RESET_FIELDS.blanks, { onBeforeReset: invalidate }),
  }));

  const sideNotice = textDraftCount > 0 || planWarnings.length > 0 ? (
    <>
      {textDraftCount > 0 && (
        <p
          role="note"
          data-testid="signatures-map-drafts-note"
          className={`${studioStyles.optHint} ${studioStyles.optHintWarn}`}
        >
          {tp('edit.unsavedDraftsExcluded', textDraftCount)}
        </p>
      )}
      <ImposePlanNotice
        warnings={planWarnings}
        estimatedRange={pageRangeEstimated(planWarnings, compiledTotalPages !== null)}
        testId="signatures-warnings"
      />
    </>
  ) : undefined;

  return (
    <QOptionsDialog<ImpositionSpec, SignaturesPart, SignaturesView>
      open={open}
      onOpenChange={setOpen}
      title={tp('sig.dialogTitle', plan.sheets_per_sig.length, { sheets: tp('sig.sheetCount', plan.total_sheets) })}
      size="xl"
      testId="signatures-dialog"
      sections={sections}
      values={imp}
      bounds={bounds}
      onChange={handlePatch}
      dirtyGuard={dirtyGuard}
      initialSectionId="gatherings"
      initialView={opensOnMap ? 'map' : undefined}
      revealSelector={spotlight?.selector ?? null}
      onFlushDrafts={flushAllTextDrafts}
      sideNotice={sideNotice}
      labels={{
        showPreview: t('bookOpt.showPreview'),
        hidePreview: t('bookOpt.hidePreview'),
        previewToggleTestId: 'btn-toggle-options-preview',
      }}
      preview={{
        ariaLabel: t('impose.preview.tabsLabel'),
        viewSwitchAriaLabel: t('impose.preview.tabsLabel'),
        viewSwitchTestId: 'signatures-preview-mode',
        testId: 'signatures-preview',
        stageTestId: 'signatures-preview-stage',
        pending: impositionPending || (!livePreview.fresh && !livePreview.error),
        onViewChange: () => setMapHover(null),
        pendingLabel: t('status.updating'),
        offViewForPart: (part, currentView) => viewForSignaturesPart(part, currentView),
        views: [
          { id: 'folding', label: t('impose.preview.tabFolding'), testId: 'signatures-view-folding' },
          { id: 'map', label: t('sig.viewMap'), testId: 'signatures-view-map' },
        ],
        render: (ctx) => {
          if (ctx.view === 'folding') {
            return renderSignatureFolding({
              box: ctx.box,
              phone: ctx.phone,
              activePart: ctx.activePart === 'gathering' ? 'gathering' : null,
              links: ['gathering'],
              onPartClick: (link) => {
                if (link === 'gathering') ctx.onPartClick('gathering');
              },
              imp,
              summary,
              warnings: planWarnings,
              sheetsPerSig: plan.sheets_per_sig,
              t,
            });
          }
          const pointer = mapPartPointer(ctx.activePart, mapHover, setMapHover, ctx.onPartClick);
          return {
            scroll: true,
            head: (
              <SignatureMapLegend
                plan={plan}
                format={imp.format ?? 'folio'}
                pass={pass}
                estimated={isEstimated}
                pointer={pointer}
              />
            ),
            figure: (
              <GuardedSignatureRows
                plan={plan}
                passId={pass ? passId : undefined}
                busy={busy}
                activeSig={activeSig}
                pointer={pointer}
                onJump={(sig, dialog) => void viewSignature(sig, dialog)}
                onDownload={(sig, dialog) => void downloadSignature(sig, dialog)}
              />
            ),
          };
        },
      }}
      footer={{
        reset: {
          label: (section) => t('common.resetSection', { section }),
          compactLabel: t('common.reset'),
          icon: <RotateCcw size={13} />,
          testId: 'signatures-reset',
        },
        end: (dialog) => (
          <>
            {pass && <span id={passId} hidden>{pass.label}</span>}
            {/* A phone footer keeps Reset, the ZIP and Close on one line: the ZIP shows only that
                word, and its accessible name keeps the word it shows. */}
            <QButton
              variant="secondary"
              size="sm"
              icon={<Package size={13} />}
              title={t('sig.downloadAllZipTip')}
              ariaLabel={phone ? `${t('sig.downloadAllZip')} (${t('sig.downloadAllZipShort')})` : undefined}
              ariaDescribedBy={pass ? passId : undefined}
              busy={phone && zipExporting}
              disabled={zipExporting || busy}
              testId="btn-download-all-sigs-zip"
              onClick={() => void afterDrafts(() => dialog.requestGuard(() => void handleDownloadAllZip()))}
            >
              {phone ? t('sig.downloadAllZipShort') : zipExporting ? t('busy.allSignaturesZip') : t('sig.downloadAllZip')}
            </QButton>
            <QButton
              variant="secondary"
              size="sm"
              dialogDismiss
              testId="signatures-close"
              onClick={dialog.requestClose}
            >
              {t('common.close')}
            </QButton>
          </>
        ),
      }}
    />
  );
}
