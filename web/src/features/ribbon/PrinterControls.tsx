import type { DuplexMode, FlipEdge, ImpositionPatch, ImpositionSpec } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import { DUPLEX_MODES, FLIP_EDGES } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { QSegmentedControl, QSelect, useToolbarContext } from '@/ui';
import { BOOKLESS_IMPOSITION } from './booklessImposition';

export interface PrinterControlsProps {
  /** Undefined while no book is open. */
  imp: ImpositionSpec | undefined;
  disabled?: boolean;
  onPatch: (patch: ImpositionPatch) => void;
}

/**
 * The Impose ribbon's printer mode over its flip edge. Impose & Sewing Options edits the same two
 * settings with the same words; its copies carry a `-dialog` test id because the ribbon stays
 * mounted behind the modal.
 */
export function PrinterControls({ imp, disabled = false, onPatch }: PrinterControlsProps) {
  const { t } = useI18n();
  const { variant } = useToolbarContext();
  const inSheet = variant === 'sheet';
  return (
    <div className={inSheet ? studioStyles.ribbonSheetFields : studioStyles.ribbonCol}>
      <QSelect<DuplexMode>
        compact
        ariaLabel={t('impose.duplexMode')}
        title={t('impose.duplexModeHint')}
        value={(imp ?? BOOKLESS_IMPOSITION).duplex_mode}
        disabled={disabled}
        testId="select-duplex-mode"
        fitOptions
        options={DUPLEX_MODES.map(({ value, label }) => ({ value, label: t(label) }))}
        onChange={(duplex_mode) => onPatch({ duplex_mode })}
      />
      <QSegmentedControl<FlipEdge>
        label={inSheet ? t('impose.flipEdge') : undefined}
        ariaLabel={t('impose.flipEdge')}
        title={t('tip.flipEdge')}
        value={(imp ?? BOOKLESS_IMPOSITION).flip_edge}
        disabled={disabled}
        labels="show"
        testId="select-flip-edge"
        options={FLIP_EDGES.map(({ value, label }) => ({ value, label: t(label) }))}
        onChange={(flip_edge) => onPatch({ flip_edge })}
      />
    </div>
  );
}
