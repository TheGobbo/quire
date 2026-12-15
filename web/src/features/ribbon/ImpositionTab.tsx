import { Download, Layers, Play, Ruler, SlidersHorizontal } from '@/ui/icons';
import { printPass } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { isImposedViewCurrent } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator, useToolbarContext } from '@/ui';
import styles from '@/components/studio.module.css';
import { MarkSwitches } from './MarkSwitches';
import { ribbonCmdProps } from './ribbonLabels';
import { SheetControls } from './SheetControls';

/**
 * Impose ribbon: Sheet (paper size, orientation, fold), Marks & Signatures (mark switches and the
 * two dialogs), Print Output. The Sheet controls and the mark switches also appear in Impose &
 * Sewing Options through the shared `SheetControls` and `MarkSwitches`. Every other imposition setting has one home: gatherings in the
 * Signatures Map, the rest (sheets per signature among them) in Impose & Sewing Options.
 */
export function ImpositionTab() {
  const { locale, t } = useI18n();
  const { variant } = useToolbarContext();
  const cmdLabel = (label: string, ariaLabel?: string) => ribbonCmdProps(label, locale, ariaLabel);
  const {
    volumeSettings,
    compileState,
    sheetsCurrent,
    busyLabel,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
  } = useStudioShallow((s) => ({
    volumeSettings: s.volumeSettings,
    compileState: s.compileState,
    sheetsCurrent: isImposedViewCurrent(s),
    busyLabel: s.busyLabel,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    updateImposition: s.updateImposition,
    imposeActiveVolume: s.imposeActiveVolume,
    requestExportPdf: s.requestExportPdf,
    downloadCalibrationSheet: s.downloadCalibrationSheet,
  }));
  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  const pass = printPass(t, imp?.duplex_mode);
  const download = t('impose.downloadImposed');
  const sheet = t('impose.group.sheet');
  // Busy covers structural work (an auto-split, a regroup) whose end discards compiled output, so
  // an output command clicked meanwhile would be lost.
  const working = compileState === 'imposing' || compileState === 'compiling' || busyLabel !== null;

  return (
    <QToolbar
      ariaLabel={t('ribbon.tab.impose')}
      testId="ribbon-panel-impose"
      scrollLeftLabel={t('ribbon.scrollLeft')}
      scrollRightLabel={t('ribbon.scrollRight')}
    >
        <QToolbarGroup label={variant === 'sheet' && pass ? `${sheet} · ${pass}` : sheet} disabled={disabled}>
          <SheetControls
            variant="ribbon"
            imp={imp}
            bounds={volumeSettings?.bounds.imposition}
            disabled={disabled}
            onPatch={(p) => void updateImposition(p)}
          />
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.marks')} disabled={disabled}>
          <div className={styles.ribbonStack}>
            <MarkSwitches
              variant="ribbon"
              imp={imp}
              summary={volumeSettings?.imposition_summary}
              disabled={disabled}
              onPatch={(p) => void updateImposition(p)}
            />
          </div>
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
            icon={<Ruler />}
            title={t('tip.calibrationSheet')}
            disabled={busyLabel !== null}
            testId="ribbon-calibration-btn"
            onClick={downloadCalibrationSheet}
            {...cmdLabel(t('impose.calibrationSheet'))}
          />
          <QButton
            variant="ribbon"
            sheetFooter
            icon={<Play />}
            title={sheetsCurrent ? t('common.upToDate') : t('tip.imposeView')}
            disabled={disabled || working || sheetsCurrent}
            testId="ribbon-impose-view"
            onClick={() => void imposeActiveVolume()}
            {...cmdLabel(t('impose.imposeAndView'))}
          />
          {/* Print Sheets PDF never disables for being current: it is the one-click export. */}
          <QButton
            variant="ribbonPrimary"
            sheetFooter
            icon={<Download />}
            title={pass ?? t('tip.imposeDownload')}
            disabled={disabled || working}
            testId="ribbon-impose-download"
            onClick={() => void requestExportPdf('imposed')}
            {...cmdLabel(download, pass ? `${download} · ${pass}` : undefined)}
          />
        </QToolbarGroup>
      </QToolbar>
  );
}
