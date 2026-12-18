import { useRef, useState } from 'react';
import { matchedSheetPresetId, SHEET_PRESETS } from '@/client/sheetPresets';
import { sheetPresetOptions } from '@/features/imposeOptions/sheetFields';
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

type Orientation = 'portrait' | 'landscape';

export interface SheetControlsProps {
  /** Undefined on the ribbon while no book is open. */
  imp: ImpositionSpec | undefined;
  /** Core imposition bounds; falls back to core's sheet range before a book loads. */
  bounds?: ImpositionBounds;
  disabled?: boolean;
  onPatch: (patch: ImpositionPatch) => void;
}

/**
 * The Impose ribbon's sheet size, orientation, custom width and height, and fold. Impose Options
 * and Page & Paper edit the same settings through the field definitions in
 * `imposeOptions/sheetFields.ts`, which share this file's paper size list.
 */
export function SheetControls({
  imp,
  bounds,
  disabled = false,
  onPatch,
}: SheetControlsProps) {
  const { t, formatNumber } = useI18n();
  const { variant: toolbarVariant } = useToolbarContext();
  const inSheet = toolbarVariant === 'sheet';
  // Let Custom expose a preset's dimensions until the paper changes.
  const [editedPreset, setEditedPreset] = useState<string | null>(null);
  const preset = imp ? matchedSheetPresetId(imp) : 'custom';
  if (editedPreset !== null && editedPreset !== preset) setEditedPreset(null);
  const orientationWrapRef = useRef<HTMLDivElement | null>(null);
  const latestDimsRef = useRef({ w: 0, h: 0 });
  const patch = (p: ImpositionPatch) => {
    if (p.sheet_width_mm !== undefined) latestDimsRef.current.w = p.sheet_width_mm;
    if (p.sheet_height_mm !== undefined) latestDimsRef.current.h = p.sheet_height_mm;
    onPatch(p);
  };

  // A size matches either orientation; every entry shows its dimensions the way the sheet lies now.
  const portrait = imp ? imp.sheet_height_mm > imp.sheet_width_mm : false;
  const currentSheet = editedPreset === preset ? 'custom' : preset;
  const oriented = (p: (typeof SHEET_PRESETS)[number]) =>
    portrait ? { w: p.short, h: p.long } : { w: p.long, h: p.short };
  const sheetOptions = sheetPresetOptions(t, formatNumber, portrait);

  const sheetSelect = (
    <QSelect
      compact
      ariaLabel={t('impose.sheetPreset')}
      title={t('tip.sheetPreset')}
      value={currentSheet}
      disabled={disabled}
      testId="select-sheet-preset"
      fitOptions
      options={sheetOptions}
      onChange={(next) => {
        if (next === 'custom') {
          setEditedPreset(preset);
          return;
        }
        setEditedPreset(null);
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
      labels={inSheet ? 'fit' : 'hide'}
      testId="sheet-orientation-control"
      options={[
        {
          value: 'portrait',
          label: t('impose.orientationPortrait'),
          icon: <OrientPortrait size={15} />,
          testId: 'sheet-orientation-portrait',
        },
        {
          value: 'landscape',
          label: t('impose.orientationLandscape'),
          icon: <OrientLandscape size={15} />,
          testId: 'sheet-orientation-landscape',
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
        ariaLabel={t('impose.sheetWidth')}
        title={t('tip.sheetWidth')}
        value={imp?.sheet_width_mm ?? 297}
        min={sheetWidthMin}
        max={sheetWidthMax}
        step={1}
        unit={t('unit.width')}
        disabled={disabled}
        testId="input-sheet-width"
        onChange={(sheet_width_mm) => patch({ sheet_width_mm })}
      />
      <QNumberInput
        ariaLabel={t('impose.sheetHeight')}
        title={t('tip.sheetHeight')}
        value={imp?.sheet_height_mm ?? 210}
        min={sheetHeightMin}
        max={sheetHeightMax}
        step={1}
        unit={t('unit.height')}
        disabled={disabled}
        testId="input-sheet-height"
        onChange={(sheet_height_mm) => patch({ sheet_height_mm })}
      />
    </>
  );

  const foldSelect = (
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
  return (
    <div className={`${studioStyles.ribbonGrid} ${custom ? studioStyles.ribbonGridWide : ''}`}>
      {sheetSelect}
      {custom && <div className={`${studioStyles.ribbonCol} ${studioStyles.ribbonGridSpan}`}>{dimensions}</div>}
      <div ref={orientationWrapRef} className={studioStyles.ribbonRow}>{orientation}</div>
      {foldSelect}
    </div>
  );
}
