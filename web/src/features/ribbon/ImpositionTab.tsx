import { Download, Layers, Play, SlidersHorizontal } from '@/ui/icons';
import { printPass } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { holdsOutputButtons, isImposedViewCurrent } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import { PrinterControls } from './PrinterControls';
import { ribbonCmdProps } from './ribbonLabels';
import { SheetControls } from './SheetControls';

/**
 * Impose ribbon: Sheet (paper size, orientation, fold), Printer (printer mode, flip edge),
 * Signatures (Impose Options and the Signatures Map), Print Output. Sheet and Printer edit the
 * same settings as their fields in Impose & Sewing Options. Every other imposition setting has one
 * home: gatherings in the Signatures Map, the rest (marks and calibration among them) in Impose &
 * Sewing Options.
 */
export function ImpositionTab() {
  const { locale, t } = useI18n();
  const cmdLabel = (label: string, ariaLabel?: string) => ribbonCmdProps(label, locale, ariaLabel);
  const {
    volumeSettings,
    sheetsCurrent,
    refreshingView,
    held,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
  } = useStudioShallow((s) => ({
    volumeSettings: s.volumeSettings,
    sheetsCurrent: isImposedViewCurrent(s),
    refreshingView: s.compileState === 'imposing' && s.canvasView === 'imposed',
    held: holdsOutputButtons(s),
    setImposeOptionsOpen: s.setImposeOptionsOpen,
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
      ariaLabel={t('ribbon.tab.impose')}
      testId="ribbon-panel-impose"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
        <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
          <SheetControls
            variant="ribbon"
            imp={imp}
            bounds={volumeSettings?.bounds.imposition}
            disabled={disabled}
            onPatch={(p) => void updateImposition(p)}
          />
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.printer')} disabled={disabled}>
          <PrinterControls imp={imp} disabled={disabled} onPatch={(p) => void updateImposition(p)} />
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.section.signatures')} disabled={disabled}>
          <QButton
            variant="ribbon"
            icon={<SlidersHorizontal />}
            title={t('tip.imposeOptions')}
            disabled={disabled}
            testId="ribbon-impose-options"
            onClick={() => setImposeOptionsOpen(true)}
            {...cmdLabel(t('impose.optionsButton'))}
          />
          <QButton
            variant="ribbon"
            icon={<Layers />}
            title={t('tip.signaturesMap')}
            disabled={disabled}
            testId="ribbon-signatures-map"
            onClick={() => setSignaturesDialogOpen(true)}
            {...cmdLabel(t('impose.signaturesMap'))}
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
