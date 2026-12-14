import { useRef, useState } from 'react';
import type {
  ImpositionBounds,
  ImpositionFormat,
  ImpositionPatch,
  ImpositionSpec,
} from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { flushFocusedNumberInput, QNumberInput, QSegmentedControl, QSelect, useToolbarContext } from '@/ui';
import { OrientLandscape, OrientPortrait } from '@/ui/icons';
import styles from '@/ui/options/options.module.css';

/**
 * One entry per paper size, stored landscape in mm; the orientation pair picks how the sheet
 * lies. US sizes are whole or half inches and are labelled in the unit they are sold in.
 */
export const SHEET_PRESETS = [
  { id: 'a4', name: 'A4', long: 297, short: 210, inches: false },
  { id: 'letter', name: 'Letter', long: 279.4, short: 215.9, inches: true },
  { id: 'legal', name: 'Legal', long: 355.6, short: 215.9, inches: true },
  { id: 'a3', name: 'A3', long: 420, short: 297, inches: false },
  { id: 'tabloid', name: 'Tabloid', long: 431.8, short: 279.4, inches: true },
] as const;

const MM_PER_INCH = 25.4;

type Orientation = 'portrait' | 'landscape';

export interface SheetControlsProps {
  /** `ribbon`: compact fields named by tips; `form`: labelled fields for Impose & Sewing Options. */
  variant: 'ribbon' | 'form';
  /** Undefined on the ribbon while no book is open. */
  imp: ImpositionSpec | undefined;
  /** Core imposition bounds; falls back to core's sheet range before a book loads. */
  bounds?: ImpositionBounds;
  disabled?: boolean;
  onPatch: (patch: ImpositionPatch) => void;
  /** Called before every patch (the dialog brings its preview forward). */
  onEdit?: () => void;
  /** Extra attributes for the `form` fold field (the dialog's figure link). */
  foldFieldProps?: Record<`data-${string}`, string | undefined>;
}

/**
 * Sheet size, orientation, custom width and height, and fold. The ribbon and Impose & Sewing
 * Options show the same controls; the dialog's copies carry a `-dialog` test id because the
 * ribbon stays mounted behind the modal.
 */
export function SheetControls({
  variant,
  imp,
  bounds,
  disabled = false,
  onPatch,
  onEdit,
  foldFieldProps,
}: SheetControlsProps) {
  const { t, formatNumber } = useI18n();
  const { variant: toolbarVariant } = useToolbarContext();
  const inSheet = variant === 'ribbon' && toolbarVariant === 'sheet';
  // Scope forced "Custom (mm)" to the sheet dimensions active when picked, so changing to a preset
  // in the sibling Ribbon/Dialog copy or switching books resets it automatically.
  const [forcedAtDims, setForcedAtDims] = useState<{ w: number; h: number } | null>(null);
  const orientationWrapRef = useRef<HTMLDivElement | null>(null);
  const latestDimsRef = useRef({ w: 0, h: 0 });
  const customSheetForced =
    forcedAtDims !== null &&
    imp !== undefined &&
    Math.abs(imp.sheet_width_mm - forcedAtDims.w) < 0.01 &&
    Math.abs(imp.sheet_height_mm - forcedAtDims.h) < 0.01;
  const form = variant === 'form';
  const id = (base: string) => (form ? `${base}-dialog` : base);
  const patch = (p: ImpositionPatch) => {
    if (p.sheet_width_mm !== undefined) latestDimsRef.current.w = p.sheet_width_mm;
    if (p.sheet_height_mm !== undefined) latestDimsRef.current.h = p.sheet_height_mm;
    onEdit?.();
    onPatch(p);
  };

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
      const inch = (mm: number) => formatNumber(mm / MM_PER_INCH, 2);
      const size = p.inches
        ? t('impose.sheetSizeIn', { w: inch(w), h: inch(h) })
        : t('pane.pdfSize', { w: Math.round(w), h: Math.round(h) });
      return { value: p.id as string, label: `${p.name} (${size})` };
    }),
    { value: 'custom', label: t('common.customMm') },
  ];

  const sheetSelect = (
    <QSelect
      compact={!form}
      label={form ? t('impose.sheetPreset') : undefined}
      ariaLabel={t('impose.sheetPreset')}
      title={t('tip.sheetPreset')}
      value={currentSheet}
      disabled={disabled}
      testId={id('select-sheet-preset')}
      fitOptions
      options={sheetOptions}
      onChange={(next) => {
        if (next === 'custom') {
          if (imp) setForcedAtDims({ w: imp.sheet_width_mm, h: imp.sheet_height_mm });
          return;
        }
        setForcedAtDims(null);
        const p = SHEET_PRESETS.find((x) => x.id === next);
        if (p) {
          const { w, h } = oriented(p);
          patch({ sheet_width_mm: w, sheet_height_mm: h });
        }
      }}
    />
  );

  // Absolute dimensions, so clicks in quick succession settle on the last one picked.
  const orientation = (
    <QSegmentedControl<Orientation>
      label={inSheet ? t('impose.orientation') : undefined}
      ariaLabel={t('impose.orientation')}
      value={portrait ? 'portrait' : 'landscape'}
      disabled={disabled}
      labels={form || inSheet ? 'fit' : 'hide'}
      testId={id('sheet-orientation-control')}
      options={[
        {
          value: 'portrait',
          label: t('impose.orientationPortrait'),
          icon: <OrientPortrait size={15} />,
          testId: id('sheet-orientation-portrait'),
        },
        {
          value: 'landscape',
          label: t('impose.orientationLandscape'),
          icon: <OrientLandscape size={15} />,
          testId: id('sheet-orientation-landscape'),
        },
      ]}
      onChange={(next) => {
        if (!imp) return;
        latestDimsRef.current = { w: imp.sheet_width_mm, h: imp.sheet_height_mm };
        flushFocusedNumberInput(orientationWrapRef.current?.parentElement ?? null);
        const { w, h } = latestDimsRef.current;
        const short = Math.min(w, h);
        const long = Math.max(w, h);
        const nextW = next === 'portrait' ? short : long;
        const nextH = next === 'portrait' ? long : short;
        if (customSheetForced) setForcedAtDims({ w: nextW, h: nextH });
        patch({ sheet_width_mm: nextW, sheet_height_mm: nextH });
      }}
    />
  );

  const custom = currentSheet === 'custom';
  const sheetWidthMin = bounds?.sheet_width_mm.min ?? 100;
  const sheetWidthMax = bounds?.sheet_width_mm.max ?? 1000;
  const sheetHeightMin = bounds?.sheet_height_mm.min ?? 100;
  const sheetHeightMax = bounds?.sheet_height_mm.max ?? 1000;
  const dimensions = custom && (
    <>
      <QNumberInput
        label={form ? t('impose.sheetWidth') : undefined}
        ariaLabel={t('impose.sheetWidth')}
        title={t('tip.sheetWidth')}
        value={imp?.sheet_width_mm ?? 297}
        min={sheetWidthMin}
        max={sheetWidthMax}
        step={1}
        unit={form ? t('unit.mm') : t('unit.width')}
        disabled={disabled}
        testId={id('input-sheet-width')}
        onChange={(sheet_width_mm) => patch({ sheet_width_mm })}
      />
      <QNumberInput
        label={form ? t('impose.sheetHeight') : undefined}
        ariaLabel={t('impose.sheetHeight')}
        title={t('tip.sheetHeight')}
        value={imp?.sheet_height_mm ?? 210}
        min={sheetHeightMin}
        max={sheetHeightMax}
        step={1}
        unit={form ? t('unit.mm') : t('unit.height')}
        disabled={disabled}
        testId={id('input-sheet-height')}
        onChange={(sheet_height_mm) => patch({ sheet_height_mm })}
      />
    </>
  );

  const foldSelect = (
    <QSelect<ImpositionFormat>
      compact={!form}
      label={form ? t('impose.format') : undefined}
      ariaLabel={t('impose.format')}
      title={t('tip.imposeFormat')}
      value={imp?.format ?? 'folio'}
      disabled={disabled}
      testId={id('select-impose-format')}
      options={[
        { value: 'folio', label: t('impose.formatFolioShort') },
        { value: 'quarto', label: t('impose.formatQuartoShort') },
        { value: 'octavo', label: t('impose.formatOctavoShort') },
        { value: 'sextodecimo', label: t('impose.formatSextodecimoShort') },
      ]}
      onChange={(format) => patch({ format })}
    />
  );

  // Phone ribbon sheet: full-width vertical stack with visible labels (same test ids as ribbon).
  if (inSheet) {
    return (
      <div className={studioStyles.ribbonSheetFields}>
        {sheetSelect}
        <div ref={orientationWrapRef}>{orientation}</div>
        {custom && <div className={studioStyles.ribbonRow}>{dimensions}</div>}
        {foldSelect}
      </div>
    );
  }

  // Ribbon: selects in the first column; a custom sheet puts W over H in the second, the
  // orientation pair beside W. DOM order is the tab order: size, W, H, orientation, fold.
  if (!form) {
    return (
      <div className={`${studioStyles.ribbonGrid} ${custom ? studioStyles.ribbonGridWide : ''}`}>
        {sheetSelect}
        {custom && <div className={`${studioStyles.ribbonCol} ${studioStyles.ribbonGridSpan}`}>{dimensions}</div>}
        <div ref={orientationWrapRef} className={studioStyles.ribbonRow}>{orientation}</div>
        {foldSelect}
      </div>
    );
  }

  return (
    <>
      {sheetSelect}
      <div ref={orientationWrapRef} className={styles.optField}>
        <span className={studioStyles.optLabel}>{t('impose.orientation')}</span>
        {orientation}
      </div>
      {dimensions}
      <div className={styles.linkField} {...foldFieldProps}>
        {foldSelect}
      </div>
    </>
  );
}
