import { Download, Layers, Play, Ruler, SlidersHorizontal } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import styles from '@/components/studio.module.css';
import { ImposeOptionsDialog } from './ImposeOptionsDialog';
import { MarkSwitches } from './MarkSwitches';
import { SheetControls } from './SheetControls';

/**
 * Impose ribbon: Sheet (paper size, orientation, fold), Marks & Signatures (mark switches and the
 * two dialogs), Print Output. The Sheet controls and the mark switches also appear in Impose &
 * Sewing Options through the shared `SheetControls` and `MarkSwitches`. Every other imposition setting has one home: gatherings in the
 * Signatures Map, the rest (sheets per signature among them) in Impose & Sewing Options.
 */
export function ImpositionTab() {
  const { t } = useI18n();
  const {
    volumeSettings,
    compileState,
    busyLabel,
    imposeOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
  } = useStudioShallow((s) => ({
    volumeSettings: s.volumeSettings,
    compileState: s.compileState,
    busyLabel: s.busyLabel,
    imposeOptionsOpen: s.imposeOptionsOpen,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    updateImposition: s.updateImposition,
    imposeActiveVolume: s.imposeActiveVolume,
    requestExportPdf: s.requestExportPdf,
    downloadCalibrationSheet: s.downloadCalibrationSheet,
  }));
  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  // Busy covers structural work (an auto-split, a regroup) whose end discards compiled output, so
  // an output command clicked meanwhile would be lost.
  const working = compileState === 'imposing' || compileState === 'compiling' || busyLabel !== null;

  return (
    <>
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
            icon={<SlidersHorizontal size={17} />}
            title={t('tip.imposeOptions')}
            disabled={disabled}
            testId="ribbon-impose-options"
            onClick={() => setImposeOptionsOpen(true)}
          >
            {t('impose.optionsButton')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Layers size={17} />}
            title={t('tip.signaturesMap')}
            disabled={disabled}
            testId="ribbon-signatures-map"
            onClick={() => setSignaturesDialogOpen(true)}
          >
            {t('impose.signaturesMap')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.output')} pinned>
          <QButton
            variant="ribbon"
            icon={<Ruler size={17} />}
            title={t('tip.calibrationSheet')}
            disabled={busyLabel !== null}
            testId="ribbon-calibration-btn"
            onClick={downloadCalibrationSheet}
          >
            {t('impose.calibrationSheet')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Play size={17} />}
            title={t('tip.imposeView')}
            disabled={disabled || working}
            testId="ribbon-impose-view"
            onClick={() => void imposeActiveVolume(false)}
          >
            {t('impose.imposeAndView')}
          </QButton>
          <QButton
            variant="ribbonPrimary"
            icon={<Download size={17} />}
            title={t('tip.imposeDownload')}
            disabled={disabled || working}
            testId="ribbon-impose-download"
            onClick={() => requestExportPdf('imposed')}
          >
            {t('impose.downloadImposed')}
          </QButton>
        </QToolbarGroup>
      </QToolbar>

      {imposeOptionsOpen && <ImposeOptionsDialog />}
    </>
  );
}
