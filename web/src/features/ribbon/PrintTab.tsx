import { Download, FileText, Layers, Play, Printer, SlidersHorizontal } from '@/ui/icons';
import { pagePaperTip, printPass } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { holdsOutputButtons, isImposedViewCurrent } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { PrinterControls } from './PrinterControls';
import { ribbonCmdProps } from './ribbonLabels';
import { SheetControls } from './SheetControls';
import { useImposeOptionsSpotlight } from './useRibbonSpotlight';

/**
 * Print ribbon, the Sheets view's tab: Sheet (Page & Paper, then paper size, orientation, fold),
 * Printer (printer mode, flip edge; its label-row launcher opens Impose Options on Printer &
 * duplex), Binding (Signatures and Impose Options), Print Output. Page & Paper is a full command
 * here as it is on Design, because an imported PDF has no Design tab to open it from. Sheet edits
 * the same settings as their fields in Page & Paper, which also holds how pages fit the sheet and
 * the binding direction; Printer edits the same settings as theirs in Impose & Sewing Options. Every
 * other imposition setting has one home: gatherings, page range, blanks and flyleaves in the
 * Signatures dialog, the rest (marks and calibration among them) in Impose & Sewing Options.
 */
export function PrintTab() {
  const { locale, t, formatNumber } = useI18n();
  const cmdLabel = (label: string, ariaLabel?: string) => ribbonCmdProps(label, locale, ariaLabel);
  const showImposeControl = useImposeOptionsSpotlight();
  const {
    volumeSettings,
    canTypeset,
    sheetsCurrent,
    refreshingView,
    held,
    setImposeOptionsOpen,
    setPagePaperOpen,
    setSignaturesDialogOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
  } = useStudioShallow((s) => ({
    volumeSettings: s.volumeSettings,
    canTypeset: s.capabilities.can_typeset,
    sheetsCurrent: isImposedViewCurrent(s),
    refreshingView: s.compileState === 'imposing' && s.canvasView === 'imposed',
    held: holdsOutputButtons(s),
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setPagePaperOpen: s.setPagePaperOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    updateImposition: s.updateImposition,
    imposeActiveVolume: s.imposeActiveVolume,
    requestExportPdf: s.requestExportPdf,
  }));
  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  const pass = printPass(t, imp?.duplex_mode);
  const download = t('impose.downloadImposed');

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.print')}
      testId="ribbon-panel-print"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
      <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
        {/* Design has the same command, under its own test id. */}
        <QButton
          variant="ribbon"
          icon={<FileText />}
          title={pagePaperTip({ t, formatNumber }, canTypeset ? volumeSettings?.layout : undefined)}
          disabled={disabled}
          testId="ribbon-impose-page-paper"
          onClick={() => setPagePaperOpen(true)}
          {...cmdLabel(t('typeset.pagePaper'))}
        />
        <SheetControls
          imp={imp}
          bounds={volumeSettings?.bounds.imposition}
          disabled={disabled}
          onPatch={(p) => void updateImposition(p)}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup
        label={t('impose.group.printer')}
        disabled={disabled}
        launcher={{
          // Named for the section it opens: Binding's Impose Options is on this tab too.
          label: t('impose.section.duplex'),
          title: `${t('impose.optionsButton')} · ${t('impose.section.duplex')}`,
          icon: <Printer />,
          testId: 'ribbon-printer-options',
          onClick: () => showImposeControl('[data-testid="select-duplex-mode-dialog"]', t('impose.duplexMode')),
        }}
      >
        <PrinterControls imp={imp} disabled={disabled} onPatch={(p) => void updateImposition(p)} />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.binding')} disabled={disabled}>
        <QButton
          variant="ribbon"
          icon={<Layers />}
          title={t('tip.signaturesMap')}
          disabled={disabled}
          testId="ribbon-signatures-map"
          onClick={() => setSignaturesDialogOpen(true)}
          {...cmdLabel(t('impose.signaturesMap'))}
        />
        <QButton
          variant="ribbon"
          icon={<SlidersHorizontal />}
          title={t('tip.imposeOptions')}
          disabled={disabled}
          testId="ribbon-impose-options"
          onClick={() => setImposeOptionsOpen(true)}
          {...cmdLabel(t('impose.optionsButton'))}
        />
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.output')} pinned>
        <QButton
          variant="ribbon"
          sheetFooter
          icon={<Play />}
          title={sheetsCurrent ? t('common.upToDate') : t('tip.imposeView')}
          disabled={disabled || held || sheetsCurrent || refreshingView}
          testId="ribbon-impose-view"
          onClick={() => void imposeActiveVolume()}
          {...cmdLabel(t('impose.imposeAndView'))}
        />
        {/* Print Sheets PDF is the one-click export: current or refreshing sheets never disable it. */}
        <QButton
          variant="ribbonPrimary"
          sheetFooter
          icon={<Download />}
          title={pass ?? t('tip.imposeDownload')}
          disabled={disabled || held}
          testId="ribbon-impose-download"
          onClick={() => void requestExportPdf('imposed')}
          {...cmdLabel(download, pass ? `${download} · ${pass}` : undefined)}
        />
      </QToolbarGroup>
    </QToolbar>
  );
}
