import { Download, Layers, Ruler } from '@/ui/icons';
import type { FlipEdge } from '@/client/types';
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
] as const;

export function ImpositionTab() {
  const { t } = useI18n();
  const {
    volumeSettings,
    compileState,
    imposedOutput,
    updateImposition,
    imposeActiveVolume,
    downloadCalibrationSheet,
  } = useStudio();

  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  const working = compileState === 'imposing' || compileState === 'compiling';

  const currentSheet =
    SHEET_PRESETS.find(
      (p) =>
        imp &&
        Math.abs(p.w - imp.sheet_width_mm) < 0.5 &&
        Math.abs(p.h - imp.sheet_height_mm) < 0.5,
    )?.id ?? 'custom';

  return (
    <QToolbar ariaLabel={t('ribbon.tab.impose')} testId="ribbon-panel-impose">
      <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
        <div className={styles.ribbonCol}>
          <QSelect
            compact
            ariaLabel={t('impose.sheetPreset')}
            value={currentSheet}
            disabled={disabled}
            testId="select-sheet-preset"
            minWidth={175}
            options={[
              ...SHEET_PRESETS.map((p) => ({ value: p.id, label: p.label })),
              { value: 'custom', label: 'Custom mm' },
            ]}
            onChange={(id) => {
              const p = SHEET_PRESETS.find((x) => x.id === id);
              if (p) {
                void updateImposition({ sheet_width_mm: p.w, sheet_height_mm: p.h });
              }
            }}
          />
          <div className={styles.ribbonRow}>
            <QNumberInput
              ariaLabel={t('impose.sheetsPerSig')}
              value={imp?.sheets_per_signature ?? 4}
              min={1}
              max={16}
              step={1}
              unit="sheets"
              width={40}
              disabled={disabled}
              testId="input-sheets-per-sig"
              onChange={(sheets_per_signature) => void updateImposition({ sheets_per_signature })}
            />
            <QSwitch
              label={t('impose.balanceSigs')}
              checked={imp?.balance_signatures ?? true}
              disabled={disabled}
              testId="switch-balance-sigs"
              onChange={(balance_signatures) => void updateImposition({ balance_signatures })}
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
            checked={imp?.fold_marks ?? true}
            disabled={disabled}
            testId="switch-fold-marks"
            onChange={(fold_marks) => void updateImposition({ fold_marks })}
          />
          <QSwitch
            label={t('impose.trimMarks')}
            checked={imp?.trim_marks ?? true}
            disabled={disabled}
            testId="switch-trim-marks"
            onChange={(trim_marks) => void updateImposition({ trim_marks })}
          />
          <QSwitch
            label={t('impose.collationMarks')}
            checked={imp?.collation_marks ?? true}
            disabled={disabled}
            testId="switch-collation-marks"
            onChange={(collation_marks) => void updateImposition({ collation_marks })}
          />
        </div>
      </QToolbarGroup>

      <QToolbarSeparator />

      <QToolbarGroup label={t('impose.group.output')}>
        <QButton
          variant="ribbon"
          icon={<Ruler size={17} />}
          testId="ribbon-calibration-btn"
          onClick={downloadCalibrationSheet}
        >
          {t('impose.calibrationSheet')}
        </QButton>
        <QButton
          variant="ribbon"
          icon={<Layers size={17} />}
          disabled={disabled || working}
          testId="ribbon-impose-view"
          onClick={() => void imposeActiveVolume(false)}
        >
          {t('impose.imposeAndView')}
        </QButton>
        <QButton
          // The primary next step once sheets are on the canvas.
          variant={imposedOutput ? 'ribbonPrimary' : 'ribbon'}
          icon={<Download size={17} />}
          disabled={disabled || working}
          testId="ribbon-impose-download"
          onClick={() => void imposeActiveVolume(true)}
        >
          {t('impose.downloadImposed')}
        </QButton>
      </QToolbarGroup>
    </QToolbar>
  );
}
