import { Download, Layers, Ruler } from '@/ui/icons';
import { useState } from 'react';
import type { BlankPlacement, FlipEdge } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QButton,
  QNumberInput,
  QSelect,
  QSwitch,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

const SHEET_PRESETS = [
  { id: 'a4', label: 'A4 Landscape (297 × 210 mm)', w: 297, h: 210 },
  { id: 'letter', label: 'US Letter (279.4 × 215.9 mm)', w: 279.4, h: 215.9 },
  { id: 'legal', label: 'US Legal (355.6 × 215.9 mm)', w: 355.6, h: 215.9 },
  { id: 'a3', label: 'A3 Landscape (420 × 297 mm)', w: 420, h: 297 },
  { id: 'tabloid', label: 'Tabloid (431.8 × 279.4 mm)', w: 431.8, h: 279.4 },
] as const;

export function ImpositionTab() {
  const { t } = useI18n();
  const {
    volumeSettings,
    compileState,
    imposedOutput,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
  } = useStudio();
  const [customSheetForced, setCustomSheetForced] = useState(false);

  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  const working = compileState === 'imposing' || compileState === 'compiling';

  const matchedSheet =
    SHEET_PRESETS.find(
      (p) =>
        imp &&
        Math.abs(p.w - imp.sheet_width_mm) < 0.5 &&
        Math.abs(p.h - imp.sheet_height_mm) < 0.5,
    )?.id ?? 'custom';
  const currentSheet = customSheetForced ? 'custom' : matchedSheet;

  return (
    <QToolbar ariaLabel={t('ribbon.tab.impose')} testId="ribbon-panel-impose">
      <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
        <div className={styles.ribbonCol}>
          <div className={styles.ribbonRow}>
            <QSelect
              compact
              ariaLabel={t('impose.sheetPreset')}
              title={t('tip.sheetPreset')}
              value={currentSheet}
              disabled={disabled}
              testId="select-sheet-preset"
              minWidth={150}
              options={[
                ...SHEET_PRESETS.map((p) => ({ value: p.id, label: p.label })),
                { value: 'custom', label: 'Custom mm' },
              ]}
              onChange={(id) => {
                if (id === 'custom') {
                  setCustomSheetForced(true);
                  return;
                }
                setCustomSheetForced(false);
                const p = SHEET_PRESETS.find((x) => x.id === id);
                if (p) {
                  void updateImposition({ sheet_width_mm: p.w, sheet_height_mm: p.h });
                }
              }}
            />
            {currentSheet === 'custom' && (
              <>
                <QNumberInput
                  ariaLabel={t('impose.sheetWidth')}
                  title="Printer sheet width in mm"
                  value={imp?.sheet_width_mm ?? 297}
                  min={100}
                  max={1000}
                  step={1}
                  unit="W"
                  width={42}
                  disabled={disabled}
                  testId="input-sheet-width"
                  onChange={(sheet_width_mm) => void updateImposition({ sheet_width_mm })}
                />
                <QNumberInput
                  ariaLabel={t('impose.sheetHeight')}
                  title="Printer sheet height in mm"
                  value={imp?.sheet_height_mm ?? 210}
                  min={100}
                  max={1000}
                  step={1}
                  unit="H"
                  width={42}
                  disabled={disabled}
                  testId="input-sheet-height"
                  onChange={(sheet_height_mm) => void updateImposition({ sheet_height_mm })}
                />
              </>
            )}
          </div>
          <div className={styles.ribbonRow}>
            <QNumberInput
              ariaLabel={t('impose.sheetsPerSig')}
              title={t('tip.sheetsPerSig')}
              value={imp?.sheets_per_signature ?? 4}
              min={1}
              max={64}
              step={1}
              unit="sheets"
              width={40}
              disabled={disabled}
              testId="input-sheets-per-sig"
              onChange={(sheets_per_signature) => void updateImposition({ sheets_per_signature })}
            />
            <QSwitch
              label={t('impose.balanceSigs')}
              title={t('tip.balanceSigs')}
              checked={imp?.balance_signatures ?? true}
              disabled={disabled}
              testId="switch-balance-sigs"
              onChange={(balance_signatures) => void updateImposition({ balance_signatures })}
            />
          </div>
        </div>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.blanks')} disabled={disabled}>
        <div className={styles.ribbonCol}>
          <QSelect<BlankPlacement>
            compact
            ariaLabel="Impose blank pages"
            title={t('tip.blankPlacement')}
            value={imp?.blank_placement ?? 'all_at_back'}
            disabled={disabled}
            testId="select-blank-placement"
            minWidth={122}
            options={[
              { value: 'all_at_back', label: t('impose.blanksBack') },
              { value: 'more_in_back', label: t('impose.blanksMoreBack') },
              { value: 'split', label: t('impose.blanksSplit') },
              { value: 'more_in_front', label: t('impose.blanksMoreFront') },
              { value: 'all_at_front', label: t('impose.blanksFront') },
            ]}
            onChange={(blank_placement) => void updateImposition({ blank_placement })}
          />
          <div className={styles.ribbonRow}>
            <QNumberInput
              ariaLabel={t('impose.frontFlyleaves')}
              title={t('tip.frontFlyleaves')}
              value={imp?.front_flyleaves ?? 0}
              min={0}
              max={8}
              step={1}
              unit="front"
              width={38}
              disabled={disabled}
              testId="input-front-flyleaves"
              onChange={(front_flyleaves) => void updateImposition({ front_flyleaves })}
            />
            <QNumberInput
              ariaLabel={t('impose.backFlyleaves')}
              title={t('tip.backFlyleaves')}
              value={imp?.back_flyleaves ?? 0}
              min={0}
              max={8}
              step={1}
              unit="back"
              width={38}
              disabled={disabled}
              testId="input-back-flyleaves"
              onChange={(back_flyleaves) => void updateImposition({ back_flyleaves })}
            />
          </div>
        </div>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.duplex')} disabled={disabled}>
        <div className={styles.ribbonCol}>
          <div className={styles.ribbonRow}>
            <QSelect<FlipEdge>
              compact
              ariaLabel={t('impose.flipEdge')}
              title={t('tip.flipEdge')}
              value={imp?.flip_edge ?? 'short_edge'}
              disabled={disabled}
              testId="select-flip-edge"
              minWidth={102}
              options={[
                { value: 'short_edge', label: t('impose.flipShort') },
                { value: 'long_edge', label: t('impose.flipLong') },
              ]}
              onChange={(flip_edge) => void updateImposition({ flip_edge })}
            />
            <QNumberInput
              ariaLabel={t('impose.creep')}
              title={t('tip.creep')}
              value={imp?.creep_mm ?? 0}
              min={0}
              max={15}
              step={0.1}
              unit="creep"
              width={42}
              disabled={disabled}
              testId="input-creep-mm"
              onChange={(creep_mm) => void updateImposition({ creep_mm })}
            />
          </div>
          <div className={styles.ribbonRow}>
            <QNumberInput
              ariaLabel={t('impose.offsetX')}
              title={t('tip.offsetX')}
              value={imp?.back_offset_x_mm ?? 0}
              min={-25}
              max={25}
              step={0.25}
              unit="back X"
              width={42}
              disabled={disabled}
              testId="input-offset-x"
              onChange={(back_offset_x_mm) => void updateImposition({ back_offset_x_mm })}
            />
            <QNumberInput
              ariaLabel={t('impose.offsetY')}
              title={t('tip.offsetY')}
              value={imp?.back_offset_y_mm ?? 0}
              min={-25}
              max={25}
              step={0.25}
              unit="back Y"
              width={42}
              disabled={disabled}
              testId="input-offset-y"
              onChange={(back_offset_y_mm) => void updateImposition({ back_offset_y_mm })}
            />
            <QNumberInput
              ariaLabel={t('impose.caliper')}
              title={t('tip.caliper')}
              value={volumeSettings?.paper_caliper_mm ?? 0.105}
              min={0.04}
              max={0.4}
              step={0.005}
              unit="mm"
              width={54}
              disabled={disabled}
              testId="input-caliper"
              onChange={(paper_caliper_mm) => void updateImposition({ paper_caliper_mm })}
            />
          </div>
        </div>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.marks')} disabled={disabled}>
        <div className={styles.ribbonStack}>
          <QSwitch
            label={t('impose.foldMarks')}
            title={t('tip.foldMarks')}
            checked={imp?.fold_marks ?? true}
            disabled={disabled}
            testId="switch-fold-marks"
            onChange={(fold_marks) => void updateImposition({ fold_marks })}
          />
          <QSwitch
            label={t('impose.trimMarks')}
            title={t('tip.trimMarks')}
            checked={imp?.trim_marks ?? true}
            disabled={disabled}
            testId="switch-trim-marks"
            onChange={(trim_marks) => void updateImposition({ trim_marks })}
          />
          <QSwitch
            label={t('impose.collationMarks')}
            title={t('tip.collationMarks')}
            checked={imp?.collation_marks ?? true}
            disabled={disabled}
            testId="switch-collation-marks"
            onChange={(collation_marks) => void updateImposition({ collation_marks })}
          />
        </div>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.output')} pinned>
        <QButton
          variant="ribbon"
          icon={<Ruler size={17} />}
          title={t('tip.calibrationSheet')}
          testId="ribbon-calibration-btn"
          onClick={downloadCalibrationSheet}
        >
          {t('impose.calibrationSheet')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Layers size={17} />}
          title={t('tip.imposeView')}
          disabled={disabled || working}
          testId="ribbon-impose-view"
          onClick={() => void imposeActiveVolume(false)}
        >
          {t('impose.imposeAndView')}
        </QButton>
        <QButton
          variant={imposedOutput ? 'ribbonPrimary' : 'ribbon'}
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
  );
}
