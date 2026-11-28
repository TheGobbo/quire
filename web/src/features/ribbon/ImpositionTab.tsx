import { Download, Layers, Play, RotateSheet, Ruler, SlidersHorizontal } from '@/ui/icons';
import { useRef, useState } from 'react';
import type { ImpositionFormat } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QNumberInput, QSelect, QSwitch, QToolbar, QToolbarGroup, QToolbarSeparator } from '@/ui';
import styles from '@/components/studio.module.css';
import { ImposeOptionsDialog } from './ImposeOptionsDialog';
import { buildSheetModel, TRIM_MIN_MARGIN_MM } from './imposeModel';

/** One entry per paper size, stored landscape; the rotate button is the only orientation control. */
const SHEET_PRESETS = [
  { id: 'a4', name: 'A4', long: 297, short: 210 },
  { id: 'letter', name: 'Letter', long: 279.4, short: 215.9 },
  { id: 'legal', name: 'Legal', long: 355.6, short: 215.9 },
  { id: 'a3', name: 'A3', long: 420, short: 297 },
  { id: 'tabloid', name: 'Tabloid', long: 431.8, short: 279.4 },
] as const;

/**
 * Impose ribbon: Sheet (paper size, rotate, fold), Marks & Signatures (mark switches and the two
 * dialogs), Print Output. Every other imposition setting has one home: gatherings in the
 * Signatures Map, the rest (sheets per signature among them) in Impose & Sewing Options.
 */
export function ImpositionTab() {
  const { t } = useI18n();
  const {
    structure,
    volumeSettings,
    compileState,
    busyLabel,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    updateImposition,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
  } = useStudio();
  const [customSheetForced, setCustomSheetForced] = useState(false);
  const pendingDimsRef = useRef<{ w: number; h: number } | null>(null);
  const rotateGenRef = useRef(0);

  const imp = volumeSettings?.imposition;
  const disabled = !imp;
  // Busy covers structural work (an auto-split, a regroup) whose end discards compiled output, so
  // an output command clicked meanwhile would be lost.
  const working = compileState === 'imposing' || compileState === 'compiling' || busyLabel !== null;

  // A size matches either orientation; every entry shows its dimensions the way the sheet lies now.
  const portrait = imp ? imp.sheet_height_mm > imp.sheet_width_mm : false;
  const near = (a: number, b: number) => Math.abs(a - b) < 0.5;
  const matchedSheet =
    SHEET_PRESETS.find(
      (p) =>
        imp &&
        ((near(p.long, imp.sheet_width_mm) && near(p.short, imp.sheet_height_mm)) ||
          (near(p.short, imp.sheet_width_mm) && near(p.long, imp.sheet_height_mm))),
    )?.id ?? 'custom';
  const currentSheet = customSheetForced ? 'custom' : matchedSheet;
  const oriented = (p: (typeof SHEET_PRESETS)[number]) =>
    portrait ? { w: p.short, h: p.long } : { w: p.long, h: p.short };
  const sheetOptions = [
    ...SHEET_PRESETS.map((p) => {
      const { w, h } = oriented(p);
      return { value: p.id as string, label: `${p.name} (${Math.round(w)} × ${Math.round(h)} mm)` };
    }),
    { value: 'custom', label: t('common.customMm') },
  ];

  // Same rule the engine uses to drop trim marks, so the quick toggle can say why nothing prints.
  const pdf = structure?.source_kind === 'pdf' ? structure.pdf_source : null;
  const layout = volumeSettings?.layout;
  const trimModel =
    imp && imp.trim_marks
      ? buildSheetModel(imp, {
          isBack: false,
          sheetInSig: 0,
          sheetsInSig: 1,
          maxSheetsInSig: 1,
          sigIndex: 0,
          numSigs: 1,
          sourcePage: pdf
            ? { w: pdf.page_width_mm, h: pdf.page_height_mm }
            : layout
              ? { w: layout.trim_width_mm, h: layout.trim_height_mm }
              : null,
          uprightSource: !pdf,
        })
      : null;
  const trimTip = trimModel?.trimSuppressed
    ? t('impose.trimSuppressed', { gap: trimModel.trimClearanceMm.toFixed(1), min: TRIM_MIN_MARGIN_MM })
    : t('tip.trimMarks');

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.impose')} testId="ribbon-panel-impose">
        <QToolbarGroup label={t('impose.group.sheet')} disabled={disabled}>
          <div className={styles.ribbonGrid}>
            <QSelect
              compact
              ariaLabel={t('impose.sheetPreset')}
              title={t('tip.sheetPreset')}
              value={currentSheet}
              disabled={disabled}
              testId="select-sheet-preset"
              fitOptions
              options={sheetOptions}
              onChange={(id) => {
                pendingDimsRef.current = null;
                if (id === 'custom') {
                  setCustomSheetForced(true);
                  return;
                }
                setCustomSheetForced(false);
                const p = SHEET_PRESETS.find((x) => x.id === id);
                if (p) {
                  const { w, h } = oriented(p);
                  void updateImposition({ sheet_width_mm: w, sheet_height_mm: h });
                }
              }}
            />
            <div className={styles.ribbonRow}>
              <QButton
                variant="ghost"
                size="xs"
                icon={<RotateSheet size={16} />}
                ariaLabel={t('impose.rotateSheet')}
                title={t('tip.rotateSheet')}
                disabled={disabled}
                testId="btn-rotate-sheet"
                onClick={() => {
                  if (!imp) return;
                  const cur = pendingDimsRef.current ?? { w: imp.sheet_width_mm, h: imp.sheet_height_mm };
                  const next = { w: cur.h, h: cur.w };
                  pendingDimsRef.current = next;
                  const gen = ++rotateGenRef.current;
                  void updateImposition({ sheet_width_mm: next.w, sheet_height_mm: next.h }).finally(() => {
                    if (rotateGenRef.current === gen) {
                      pendingDimsRef.current = null;
                    }
                  });
                }}
              />
              {currentSheet === 'custom' && (
                <>
                  <QNumberInput
                    ariaLabel={t('impose.sheetWidth')}
                    title={t('tip.sheetWidth')}
                    value={imp?.sheet_width_mm ?? 297}
                    min={100}
                    max={1000}
                    step={1}
                    unit="W"
                    disabled={disabled}
                    testId="input-sheet-width"
                    onChange={(sheet_width_mm) => {
                      pendingDimsRef.current = null;
                      void updateImposition({ sheet_width_mm });
                    }}
                  />
                  <QNumberInput
                    ariaLabel={t('impose.sheetHeight')}
                    title={t('tip.sheetHeight')}
                    value={imp?.sheet_height_mm ?? 210}
                    min={100}
                    max={1000}
                    step={1}
                    unit="H"
                    disabled={disabled}
                    testId="input-sheet-height"
                    onChange={(sheet_height_mm) => {
                      pendingDimsRef.current = null;
                      void updateImposition({ sheet_height_mm });
                    }}
                  />
                </>
              )}
            </div>
            <QSelect<ImpositionFormat>
              compact
              ariaLabel={t('impose.format')}
              title={t('tip.imposeFormat')}
              value={imp?.format ?? 'folio'}
              disabled={disabled}
              testId="select-impose-format"
              options={[
                { value: 'folio', label: t('impose.formatFolioShort') },
                { value: 'quarto', label: t('impose.formatQuartoShort') },
                { value: 'octavo', label: t('impose.formatOctavoShort') },
              ]}
              onChange={(format) => void updateImposition({ format })}
            />
          </div>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('impose.group.marks')} disabled={disabled}>
          <div className={styles.ribbonStack}>
            <QSwitch
              label={t('impose.foldMarks')}
              title={t('tip.foldMarks')}
              checked={imp?.fold_marks ?? false}
              disabled={disabled}
              testId="switch-fold-marks"
              onChange={(fold_marks) => void updateImposition({ fold_marks })}
            />
            <QSwitch
              label={t('impose.trimMarks')}
              title={trimTip}
              checked={imp?.trim_marks ?? false}
              disabled={disabled}
              warn={Boolean(trimModel?.trimSuppressed)}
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

      <ImposeOptionsDialog />
    </>
  );
}
