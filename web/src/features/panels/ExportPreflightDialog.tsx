import { type ReactNode, useId } from 'react';
import { formatStructuredWarningAtPage } from '@/client/humanizeError';
import { exportFileLine, printFold, printPaper, printPrinter, printSides, printSize } from '@/features/printSummary';
import { useImposeOptionsSpotlight, usePagePaperSpotlight } from '@/features/ribbon/useRibbonSpotlight';
import { useI18n } from '@/i18n';
import { preflightSources, printPreflight } from './printPreflight';
import type { SignaturesDelivery } from '@/state/store/types';
import { type InspectorTabId, useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QDialog } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './ExportPreflightDialog.module.css';
import { blocksPrint, imageWarningHint, isOversizedImage } from './inspectorWarnings';

/**
 * The last check before a PDF download. Print Sheets PDF always opens it, to confirm the print
 * choices the sheets were made with. The Reading PDF and the Signatures downloads open it
 * when Craft Inspector has findings, a finding blocks the print, or Text view has unsaved drafts
 * the PDF leaves out.
 */
export function ExportPreflightDialog() {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const rowId = useId();
  const showImposeControl = useImposeOptionsSpotlight();
  const showPagePaperControl = usePagePaperSpotlight();
  const sources = useStudioShallow((s) => ({
    ...preflightSources(s),
    exportPreflight: s.exportPreflight,
    confirmExportPreflight: s.confirmExportPreflight,
    cancelExportPreflight: s.cancelExportPreflight,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    openInspector: s.openInspector,
    setProofingTool: s.setProofingTool,
    canEdit: s.capabilities.can_edit_text,
  }));
  const {
    exportPreflight, diagnostics, structure, volumeSettings, textDraftCount,
    confirmExportPreflight, cancelExportPreflight, setSignaturesDialogOpen, openInspector,
  } = sources;
  if (!exportPreflight) return null;
  const {
    shortItems, widowItems, imageItems, engineWarnings, oversized, blocker, blocked, count,
  } = printPreflight(exportPreflight, sources, i18n);
  const { kind, delivery } = exportPreflight;
  // The download asked for, without the file rendered for this check.
  const requested: SignaturesDelivery | undefined = delivery && (
    delivery.type === 'signature'
      ? { type: 'signature', signatureIndex: delivery.signatureIndex }
      : { type: 'all_signatures_zip' }
  );

  const listedSections: InspectorTabId[] = [];
  if (engineWarnings.length > 0) listedSections.push('warnings');
  if (imageItems.length > 0) listedSections.push('images');
  if (shortItems.length > 0) listedSections.push('trailing');
  if (widowItems.length > 0) listedSections.push('widows');
  const firstTab: InspectorTabId = oversized.length ? 'images' : listedSections[0] ?? 'warnings';
  const title = oversized.length
    ? 'preflight.titleOversized'
    : blocker?.code === 'text_outside_trim' ? 'preflight.titleClipped'
    : blocker ? 'preflight.titleHidden'
    : kind === 'reading' ? 'preflight.titleReading' : 'preflight.title';

  const imposition = kind === 'imposed' ? volumeSettings?.imposition : undefined;
  const showChoices = !blocked && !!imposition;
  // What stops the print is named in full. Every other finding is counted once, by kind. While
  // the print choices show, their Printer row is the one mention of an unchecked printer.
  const stopping = engineWarnings.filter((w) => blocksPrint(w, delivery));
  const printerRowWarnings = showChoices
    ? engineWarnings.filter((w) => w.code === 'printer_not_checked').length
    : 0;
  const problems = [
    ...oversized.map((img) => t('common.colonPair', {
      a: img.export_name || img.asset_id.split('/').pop() || img.asset_id,
      b: imageWarningHint(img, t) ?? t('images.statusTooLarge'),
    })),
    ...stopping.map((w) => formatStructuredWarningAtPage(w, i18n)),
  ];
  const gist = ([
    [engineWarnings.length - stopping.length - printerRowWarnings, 'preflight.gistLayout'],
    [imageItems.filter((img) => !isOversizedImage(img)).length, 'preflight.gistImages'],
    [shortItems.length, 'preflight.gistShortEnds'],
    [widowItems.length, 'preflight.gistLoneLines'],
  ] as const).filter(([n]) => n > 0);

  const mode = imposition?.duplex_mode;
  const reversed = imposition?.reverse_manual_backs && (mode === 'manual_duplex' || mode === 'backs_only');
  const highlight = [
    mode === 'fronts_only' && t('preflight.frontsOnlyNote'),
    mode === 'backs_only' && t('preflight.backsOnlyNote'),
    mode === 'manual_duplex' && t('preflight.manualDuplexNote'),
    reversed && t('preflight.reversedBacksNote'),
  ].filter(Boolean).join(' ');

  // A single signature's findings come from that file and from the whole book.
  const scope = delivery?.type === 'signature' && (
    <span className={studioStyles.optLabel}>{t('preflight.bookScope')}</span>
  );
  const head = (heading: string, aside?: ReactNode) => (
    <div className={styles.head}>
      <h3>{heading}</h3>
      {aside}
    </div>
  );
  // Each Change opens Impose Options or Page & Paper on the section that holds its setting, and
  // closing the dialog asks for the same file again. A Signatures download offers no Change, except to check
  // a printer that was never checked: that closes the Signatures dialog first.
  const choice = (
    row: string, label: string, value: string, selector: string,
    { action = t('preflight.change'), beacon = label, always = false, paper = false } = {},
  ) => (
    <>
      <dt id={`${rowId}-${row}`}>{label}</dt>
      <dd>
        <span>{value}</span>
        {(!delivery || always) && (
          <QButton
            variant="secondary"
            size="xs"
            testId={`preflight-change-${row}`}
            ariaDescribedBy={`${rowId}-${row}`}
            onClick={() => {
              cancelExportPreflight();
              if (delivery) setSignaturesDialogOpen(false);
              const back = { returnToPrintCheck: true, delivery: requested };
              if (paper) showPagePaperControl({ selector, label: beacon }, back);
              else showImposeControl(selector, beacon, back);
            }}
          >
            {action}
          </QButton>
        )}
      </dd>
    </>
  );
  const printerRow = imposition && choice(
    'printer',
    t('preflight.printer'),
    imposition.printer_checked ? printPrinter(i18n, imposition) : t('preflight.printerUnchecked'),
    '[data-testid="input-print-offset-x"]',
    imposition.printer_checked
      ? { beacon: t('impose.printOffsetX') }
      : { action: t('impose.checkPrinter'), beacon: t('impose.printOffsetX'), always: true },
  );

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) cancelExportPreflight();
      }}
      title={t(title)}
      description={exportFileLine(i18n, exportPreflight, diagnostics, volumeSettings, structure?.volumes.length ?? 0)}
      size="md"
      bodyLayout="document"
      testId="export-preflight-dialog"
      dismissTutorialTarget="preflight-dismiss"
      confirm
      footer={
        <>
          {count > 0 && (
            <QButton
              variant={blocked ? 'primary' : 'secondary'}
              size="sm"
              testId="preflight-inspect"
              onClick={() => {
                cancelExportPreflight();
                if (delivery) {
                  setSignaturesDialogOpen(false);
                }
                openInspector({
                  sections: listedSections,
                  reveal: firstTab,
                  printReport: delivery?.file && {
                    target: delivery.type === 'signature' ? delivery.signatureIndex : 'zip',
                    warnings: delivery.file.structured_warnings,
                  },
                });
              }}
            >
              {t('preflight.inspect')}
            </QButton>
          )}
          {!blocked && (
            <QButton
              variant="primary"
              size="sm"
              testId="preflight-download-anyway"
              onClick={() => void confirmExportPreflight()}
            >
              {t('common.download')}
            </QButton>
          )}
        </>
      }
    >
      <div className={styles.body}>
        {blocked && (
          <section className={styles.section} data-testid="preflight-problems">
            {head(t('preflight.fixFirst'), gist.length === 0 && scope)}
            <ul className={styles.problems}>
              {problems.map((line, i) => <li key={i}>{line}</li>)}
            </ul>
          </section>
        )}
        {textDraftCount > 0 && (
          <p
            role="note"
            data-testid="export-preflight-drafts-note"
            className={`${studioStyles.optHint} ${studioStyles.optHintWarn}`}
          >
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </p>
        )}
        {!blocked && highlight && (
          <p
            role="note"
            data-testid="preflight-highlight"
            className={`${studioStyles.optHint} ${studioStyles.optHintWarn}`}
          >
            {highlight}
          </p>
        )}
        {showChoices && (
          <section className={styles.section} data-testid="preflight-choices">
            {head(t('preflight.choices'))}
            <dl className={styles.rows}>
              {choice('sides', t('preflight.sides'), printSides(t, imposition), '[data-testid="select-duplex-mode-dialog"]')}
              {choice('paper', t('preflight.paper'), printPaper(i18n, imposition), '[data-testid="select-sheet-preset-dialog"]', { paper: true })}
              {choice('fold', t('impose.format'), printFold(t, imposition), '[data-testid="select-impose-format-dialog"]', { paper: true })}
              {printerRow}
            </dl>
            <p className={styles.quiet}>{t('preflight.printerNote')}</p>
          </section>
        )}
        {!blocked && kind === 'reading' && volumeSettings && (
          <section className={styles.section} data-testid="preflight-choices">
            <dl className={styles.rows}>
              <dt>{t('preflight.pageSize')}</dt><dd><span>{printSize(i18n, volumeSettings.layout)}</span></dd>
            </dl>
          </section>
        )}
        {gist.length > 0 && (
          <section className={styles.section} data-testid="preflight-findings">
            {head(t('preflight.inspectorShows'), scope)}
            <ul className={styles.counts}>
              {gist.map(([n, key]) => (
                <li key={key}>
                  <QBadge tone="warn">{formatNumber(n, 0)}</QBadge>
                  <span>{tp(key, n)}</span>
                </li>
              ))}
            </ul>
          </section>
        )}
        {sources.canEdit && (
          <div className={styles.head}>
            <p className={styles.quiet}>{t('words.hint')}</p>
            <QButton variant="secondary" size="xs" testId="preflight-review-words" onClick={() => {
              cancelExportPreflight();
              if (delivery) setSignaturesDialogOpen(false);
              sources.setProofingTool('words');
            }}>
              {t('words.title')}
            </QButton>
          </div>
        )}
      </div>
    </QDialog>
  );
}
