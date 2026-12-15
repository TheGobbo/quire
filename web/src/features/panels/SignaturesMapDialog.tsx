import { Download, Package } from '@/ui/icons';
import { type CSSProperties, useCallback, useId, useMemo, useState } from 'react';
import type {
  BlankPlacement,
  ImpositionFormat,
  ImpositionPatch,
  ImpositionSpec,
  SignaturePlan,
} from '@/client/types';
import { pageRefFormatter, useI18n, type Translate } from '@/i18n';
import { selectCurrentSheets, selectTextDraftCount } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import {
  type OptionsSectionDef,
  QBadge,
  QButton,
  QDialog,
  QOptionsSheet,
  QScrollCue,
  useVerticalScrollEdges,
} from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './SignaturesMapDialog.module.css';
import { buildSignatureRuns, type SignatureSlot } from '@/features/canvas/signatureRuns';
import { revealCurrentSignature, useActiveSignature } from '@/features/canvas/useActiveSignature';
import { gatheringMode, hasCustomSignatures } from '@/features/imposeOptions/imposeOptionsModel';
import { printMode } from '@/features/printSummary';
import {
  encodeOutputSide,
  type PageRefFormatter,
  resolveSelectedPages,
} from '@/features/canvas/spreadMath';

export { signatureOfSheet } from '@/features/canvas/signatureRuns';

type SlotKind = 'flyleaf' | 'blank' | 'text';

interface SigSlot {
  kind: SlotKind;
  tip: string;
}

interface SigRow {
  sig: number;
  sheets: number;
  firstSheet: number;
  pageLabel: string;
  leftSlots: SigSlot[];
  rightSlots: SigSlot[];
}

interface SlotLabels {
  frontFlyleaf: string;
  backFlyleaf: string;
  blank: string;
  blanksOnly: string;
  page: (page: number) => string;
  pageRef: PageRefFormatter;
}

const FORMAT_BADGE_KEY = {
  folio: 'impose.preview.formatFolio',
  quarto: 'impose.preview.formatQuarto',
  octavo: 'impose.preview.formatOctavo',
  sextodecimo: 'impose.preview.formatSextodecimo',
} as const satisfies Record<ImpositionFormat, string>;

/**
 * Property-sheet sections for the Signatures Map top settings strip: two named groups rendered
 * side by side with `QOptionsSheet`, using labelled number rows for flyleaves and core bounds.
 */
export function buildSignaturesMapSettingsSections(
  t: Translate,
): readonly [OptionsSectionDef<ImpositionSpec>, OptionsSectionDef<ImpositionSpec>] {
  const blankOptions: Array<{ value: BlankPlacement; label: string }> = [
    { value: 'all_at_back', label: t('impose.blanksBack') },
    { value: 'more_in_back', label: t('impose.blanksMoreBack') },
    { value: 'split', label: t('impose.blanksSplit') },
    { value: 'more_in_front', label: t('impose.blanksMoreFront') },
    { value: 'all_at_front', label: t('impose.blanksFront') },
  ];

  const gatheringsSection: OptionsSectionDef<ImpositionSpec> = {
    id: 'gatherings',
    label: t('sig.groupGatherings'),
    items: [
      {
        kind: 'group',
        id: 'gatherings',
        label: t('sig.groupGatherings'),
        off: (v) => (hasCustomSignatures(v) ? t('sig.customSizesActive') : false),
        fields: [
          {
            id: 'uniform_signatures',
            label: t('sig.uniform'),
            title: (v) =>
              hasCustomSignatures(v) ? t('sig.customSizesActive') : t('sig.uniformTip'),
            control: 'switch',
            testId: 'sig-dialog-uniform-sigs',
            get: (v) => gatheringMode(v) === 'uniform',
            set: (next) => ({ uniform_signatures: Boolean(next) }),
          },
          {
            id: 'balance_signatures',
            label: t('impose.balanceSigs'),
            title: (v) =>
              hasCustomSignatures(v)
                ? t('sig.customSizesActive')
                : v.uniform_signatures
                  ? t('sig.balanceOffUniform')
                  : t('sig.balanceTip'),
            control: 'switch',
            testId: 'sig-dialog-balance-sigs',
            off: (v) => (gatheringMode(v) === 'uniform' ? t('sig.balanceOffUniform') : false),
            get: (v) => gatheringMode(v) === 'balanced',
            set: (next) => ({ balance_signatures: Boolean(next) }),
          },
        ],
      },
    ],
  };

  const blanksSection: OptionsSectionDef<ImpositionSpec> = {
    id: 'blanks',
    label: t('impose.group.blanks'),
    items: [
      {
        kind: 'group',
        id: 'blanks',
        label: t('impose.group.blanks'),
        fields: [
          {
            id: 'blank_placement',
            label: t('sig.blankPlacementLabel'),
            title: t('tip.blankPlacement'),
            control: 'select',
            testId: 'sig-map-blank-placement',
            options: blankOptions,
            get: (v) => v.blank_placement ?? 'all_at_back',
            set: (next) => ({ blank_placement: next as BlankPlacement }),
          },
          {
            id: 'front_flyleaves',
            boundKey: 'front_flyleaves',
            label: t('impose.frontFlyleaves'),
            title: t('tip.frontFlyleaves'),
            control: 'number',
            step: 1,
            integer: true,
            testId: 'sig-dialog-front-flyleaves',
            get: (v) => v.front_flyleaves ?? 0,
            set: (next) => ({ front_flyleaves: Number(next) }),
          },
          {
            id: 'back_flyleaves',
            boundKey: 'back_flyleaves',
            label: t('impose.backFlyleaves'),
            title: t('tip.backFlyleaves'),
            control: 'number',
            step: 1,
            integer: true,
            testId: 'sig-dialog-back-flyleaves',
            get: (v) => v.back_flyleaves ?? 0,
            set: (next) => ({ back_flyleaves: Number(next) }),
          },
        ],
      },
    ],
  };

  return [gatheringsSection, blanksSection];
}

function formatSlot(slot: SignatureSlot, labels: SlotLabels): SigSlot {
  if (slot.kind === 'front_flyleaf') return { kind: 'flyleaf', tip: labels.frontFlyleaf };
  if (slot.kind === 'back_flyleaf') return { kind: 'flyleaf', tip: labels.backFlyleaf };
  if (slot.kind === 'text' && slot.sourcePage !== null) {
    return { kind: 'text', tip: labels.page(slot.sourcePage) };
  }
  return { kind: 'blank', tip: labels.blank };
}

function buildSigRows(plan: SignaturePlan, labels: SlotLabels, sourcePages?: number[]): SigRow[] {
  return buildSignatureRuns(plan, {
    sourcePages,
    emptyLabel: labels.blanksOnly,
    pageRef: labels.pageRef,
  }).map((run) => ({
    sig: run.sig,
    sheets: run.sheets,
    firstSheet: run.firstSheet,
    pageLabel: run.rangeLabel,
    leftSlots: run.leftSlots.map((slot) => formatSlot(slot, labels)),
    rightSlots: run.rightSlots.map((slot) => formatSlot(slot, labels)),
  }));
}

function slotClass(kind: SlotKind): string {
  return `${styles.sigSq} ${
    kind === 'flyleaf' ? styles.sigSqFlyleaf : kind === 'blank' ? styles.sigSqBlank : styles.sigSqText
  }`;
}

function SlotHalf({ slots }: { slots: SigSlot[] }) {
  return (
    <span className={styles.sigMapHalf}>
      {slots.map((slot, i) => (
        <span key={i} data-q-tip={slot.tip} className={slotClass(slot.kind)} />
      ))}
    </span>
  );
}

/**
 * The one home for the signature plan: Uniform / Balance, blank placement, flyleaves, and the
 * per-signature PDF and all-signatures ZIP downloads. Mounted once at app level so it opens from
 * any canvas view; it shows the live estimate while settings change.
 */
export function SignaturesMapDialog() {
  const { t, tp } = useI18n();
  const passId = useId();
  const {
    structure,
    isPdfProject,
    activeVolumeId,
    volumeSettings,
    imposedOutput,
    impositionPending,
    diagnostics,
    compileState,
    canvasView,
    setActiveSheetIndex,
    switchCanvasView,
    imposeActiveVolume,
    downloadSignaturePdf,
    downloadAllSignaturesZip,
    updateImposition,
    signaturesDialogOpen,
    setSignaturesDialogOpen,
    textDraftCount,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    isPdfProject: s.isPdfProject,
    activeVolumeId: s.activeVolumeId,
    volumeSettings: s.volumeSettings,
    imposedOutput: selectCurrentSheets(s),
    impositionPending: s.impositionPending,
    diagnostics: s.diagnostics,
    compileState: s.compileState,
    canvasView: s.canvasView,
    setActiveSheetIndex: s.setActiveSheetIndex,
    switchCanvasView: s.switchCanvasView,
    imposeActiveVolume: s.imposeActiveVolume,
    downloadSignaturePdf: s.downloadSignaturePdf,
    downloadAllSignaturesZip: s.downloadAllSignaturesZip,
    updateImposition: s.updateImposition,
    signaturesDialogOpen: s.activeModal?.kind === 'signatures',
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    textDraftCount: selectTextDraftCount(s),
  }));
  const [zipExporting, setZipExporting] = useState(false);
  const [listEl, setListEl] = useState<HTMLDivElement | null>(null);
  const { canScrollBottom: hasMoreSigs } = useVerticalScrollEdges(listEl);

  const activeVolEst = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  // While the dialog is open the imposed PDF is deliberately not refreshed, so prefer the
  // live estimate (synced into diagnostics on every imposition patch).
  const plan =
    diagnostics?.signature_plan ??
    activeVolEst?.estimated_signature_plan ??
    imposedOutput?.plan ??
    null;
  const activeSig = useActiveSignature(plan);
  // An uncompiled EPUB volume's plan comes from the core page estimate.
  const isEstimated = !isPdfProject && !diagnostics && !imposedOutput;
  // Resolve the range against the full volume. The plan counts only selected pages.
  const totalSourcePages =
    diagnostics?.total_pages ?? structure?.pdf_source?.page_count ?? activeVolEst?.estimated_pages ?? 0;
  const pageRange = volumeSettings?.imposition?.page_range;
  const sourcePages = useMemo(
    () => (totalSourcePages > 0 ? resolveSelectedPages(pageRange, totalSourcePages) : undefined),
    [pageRange, totalSourcePages],
  );
  const labels = useMemo<SlotLabels>(
    () => ({
      frontFlyleaf: t('sig.slotFrontFlyleaf'),
      backFlyleaf: t('sig.slotBackFlyleaf'),
      blank: t('sig.slotBlank'),
      blanksOnly: t('sig.rowBlanksOnly'),
      page: (page) => t('sig.slotPage', { page }),
      pageRef: pageRefFormatter(t),
    }),
    [t],
  );
  const sigRows = useMemo(
    () => (plan ? buildSigRows(plan, labels, sourcePages) : []),
    [plan, labels, sourcePages],
  );
  const settingsSections = useMemo(() => buildSignaturesMapSettingsSections(t), [t]);
  const handleSettingsChange = useCallback(
    (patch: Partial<ImpositionSpec>) => {
      void updateImposition(patch as ImpositionPatch);
    },
    [updateImposition],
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

  if (!structure || !plan) return null;

  const imp = volumeSettings?.imposition;
  const impBounds = volumeSettings?.bounds.imposition;
  const format = imp?.format ?? 'folio';
  const duplexMode = imp?.duplex_mode ?? 'duplex';
  const pass = imp && duplexMode !== 'duplex' ? printMode(t, imp) : null;
  const reverseManualBacks = imp?.reverse_manual_backs ?? true;
  const totalSheets = plan.total_sheets;
  const busy = impositionPending || compileState === 'imposing' || compileState === 'compiling';
  const flyleafPages = (plan.front_flyleaf_pages ?? 0) + (plan.back_flyleaf_pages ?? 0);

  const jumpToSignature = async (row: SigRow) => {
    setSignaturesDialogOpen(false, { returnToImposeOptions: false });
    if (canvasView !== 'imposed') switchCanvasView('imposed');
    let outputPages = imposedOutput?.outputPdfPages;
    let firstSheet = row.firstSheet;
    let sheetsTotal = totalSheets;
    if (!imposedOutput) {
      const imposed = await imposeActiveVolume(false);
      if (!imposed) return;
      outputPages = imposed.outputPdfPages;
      // A new plan or duplex mode can change the sheet indices and output length.
      if (imposed.plan) {
        const perSig = imposed.plan.sheets_per_sig;
        const sigIdx = Math.min(row.sig, perSig.length) - 1;
        firstSheet = perSig.slice(0, Math.max(sigIdx, 0)).reduce((sum, n) => sum + n, 0);
        sheetsTotal = imposed.plan.total_sheets;
      }
    }
    const idx = encodeOutputSide(
      firstSheet + 1,
      duplexMode === 'backs_only' ? 'back' : 'front',
      sheetsTotal,
      duplexMode,
      reverseManualBacks,
    );
    setActiveSheetIndex(outputPages ? Math.min(outputPages - 1, idx) : idx);
  };

  return (
    <QDialog
      open={signaturesDialogOpen}
      onOpenChange={setSignaturesDialogOpen}
      title={tp('sig.dialogTitle', sigRows.length, { sheets: tp('sig.sheetCount', totalSheets) })}
      size="xl"
      testId="signatures-dialog"
      footer={({ requestClose }) => (
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="secondary"
            size="sm"
            icon={<Package size={13} />}
            title={t('sig.downloadAllZipTip')}
            ariaDescribedBy={pass ? passId : undefined}
            disabled={zipExporting || busy}
            testId="btn-download-all-sigs-zip"
            onClick={() => void handleDownloadAllZip()}
          >
            {zipExporting
              ? t('busy.allSignaturesZip')
              : t('sig.downloadAllZip')}
          </QButton>
          <QButton variant="secondary" size="sm" dialogDismiss onClick={requestClose}>
            {t('common.close')}
          </QButton>
        </div>
      )}
    >
      <div className={styles.sigDialogLayout}>
        {textDraftCount > 0 && (
          <p
            role="note"
            data-testid="signatures-map-drafts-note"
            className={`${studioStyles.optHint} ${studioStyles.optHintWarn}`}
          >
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </p>
        )}
        {imp && (
          <div className={styles.sigDialogToolbar}>
            {settingsSections.map((section) => (
              <QOptionsSheet<ImpositionSpec>
                key={section.id}
                section={section}
                values={imp}
                bounds={impBounds}
                onChange={handleSettingsChange}
                hideHeading
                className={styles.sigDialogSheet}
              />
            ))}
          </div>
        )}

        <div className={styles.sigLegend} aria-label={t('sig.mapLabel')} data-testid="sig-dialog-legend">
          <span className={styles.sigLegendItem}>
            <span className={`${styles.sigSq} ${styles.sigSqText}`} aria-hidden="true" />
            {t('sig.legendText')} ({plan.logical_pages})
          </span>
          <span className={styles.sigLegendItem}>
            <span className={`${styles.sigSq} ${styles.sigSqBlank}`} aria-hidden="true" />
            {t('sig.legendBlank')} ({plan.blank_pages})
          </span>
          <span className={styles.sigLegendItem}>
            <span className={`${styles.sigSq} ${styles.sigSqFlyleaf}`} aria-hidden="true" />
            {t('sig.legendFlyleaf')} ({flyleafPages})
          </span>
          <QBadge tone="accent">{t(FORMAT_BADGE_KEY[format])}</QBadge>
          {pass && (
            <QBadge tone={duplexMode === 'manual_duplex' ? 'neutral' : 'warn'} testId="sig-dialog-pass">
              <Download size={12} aria-hidden="true" />
              <span id={passId}>{pass}</span>
            </QBadge>
          )}
          {isEstimated && (
            <QBadge tone="neutral" testId="sig-dialog-estimated-badge" title={t('sig.estimatedTip')}>
              {t('sig.estimated')}
            </QBadge>
          )}
        </div>

        <div className={styles.sigDialogListWrap} data-agent-watch="">
        <div ref={setListEl} className={styles.sigDialogList} role="list" aria-label={t('sig.mapLabel')}>
          {sigRows.map((row) => (
            <div
              key={row.sig}
              role="listitem"
              ref={row.sig === activeSig ? revealCurrentSignature : undefined}
              aria-current={row.sig === activeSig || undefined}
              className={`${styles.sigDialogRow} ${row.sig === activeSig ? styles.sigDialogRowActive : ''}`}
              data-testid={`sig-dialog-row-${row.sig}`}
            >
              <div className={styles.sigDialogRowMain}>
                <span className={styles.sigDialogRange}>
                  <QBadge
                    tone={row.sig === activeSig ? 'accent' : 'neutral'}
                    className={styles.sigDialogSigBadge}
                  >
                    {t('sig.badge', { sig: row.sig })}
                  </QBadge>
                  <span className={styles.sigDialogPages}>{row.pageLabel}</span>
                </span>
                <span className={styles.sigDialogPlan}>
                  <span
                    className={styles.sigMapStrip}
                    style={{ '--half-slots': row.leftSlots.length } as CSSProperties}
                  >
                    <SlotHalf slots={row.leftSlots} />
                    <SlotHalf slots={row.rightSlots} />
                  </span>
                  <span className={styles.sigMapSheets}>{tp('sig.sheetCount', row.sheets)}</span>
                </span>
              </div>

              <div className={styles.sigDialogRowActions}>
                <QButton
                  variant="ghost"
                  size="xs"
                  disabled={busy}
                  testId={`sig-dialog-jump-${row.sig}`}
                  onClick={() => void jumpToSignature(row)}
                >
                  {t('sig.jumpToSheet')}
                </QButton>
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Download size={12} />}
                  title={t('sig.downloadSingle', { sig: row.sig })}
                  ariaLabel={t('sig.downloadSingle', { sig: row.sig })}
                  ariaDescribedBy={pass ? passId : undefined}
                  disabled={busy}
                  testId={`sig-dialog-download-${row.sig}`}
                  onClick={() => void downloadSignaturePdf(row.sig)}
                >
                  {t('sig.pdf')}
                </QButton>
              </div>
            </div>
          ))}
        </div>
        <QScrollCue visible={hasMoreSigs} />
        </div>
      </div>
    </QDialog>
  );
}
