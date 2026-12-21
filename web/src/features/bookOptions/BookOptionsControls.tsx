import type { useI18n } from '@/i18n';
import { QSwatchPicker, type TextCommitField } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import {
  ACCENT_INK_PRESETS,
  accentPresetFor,
  type BookOptionsFormValues,
} from './bookOptionsModel';
import styles from './BookOptions.module.css';

export type BookOptionsTranslate = ReturnType<typeof useI18n>['t'];

export interface AccentInkControlProps {
  values: BookOptionsFormValues;
  customField: TextCommitField;
  t: BookOptionsTranslate;
  onSelectInk: (hex: string | null) => void;
}

/**
 * Fine-press second ink: the shared swatch row (black, the presets, and a custom disc that opens
 * the system colour picker) with the ink's name and hex. A picked custom ink goes through
 * `customField`, so core alone decides whether it is a valid colour.
 */
export function AccentInkControl({
  values,
  customField,
  t,
  onSelectInk,
}: AccentInkControlProps) {
  const ink = values.accent_color ?? null;
  const preset = accentPresetFor(ink);
  const inkOn = ink !== null;
  const customInk = inkOn && !preset ? ink : null;
  const inkName = !inkOn
    ? t('bookOpt.inkBlack')
    : preset
      ? t(`bookOpt.ink.${preset}`)
      : t('bookOpt.inkCustom');

  const pickPreset = (id: string) => {
    customField.cancel();
    onSelectInk(ACCENT_INK_PRESETS.find((p) => p.id === id)?.hex ?? null);
  };

  return (
    <div className={styles.inkBlock}>
      <QSwatchPicker
        ariaLabelledBy="book-opt-ink-label"
        options={[
          { id: 'none', label: t('bookOpt.inkBlack'), testId: 'accent-swatch-none' },
          ...ACCENT_INK_PRESETS.map((p) => ({
            id: p.id,
            label: t(`bookOpt.ink.${p.id}`),
            tip: `${t(`bookOpt.ink.${p.id}`)} ${p.hex}`,
            color: p.hex,
            testId: `accent-swatch-${p.id}`,
          })),
        ]}
        value={!inkOn ? 'none' : preset}
        onSelect={pickPreset}
        custom={{
          value: customInk,
          seed: ink ?? ACCENT_INK_PRESETS[0].hex,
          label: t('bookOpt.inkCustomPick'),
          testId: 'accent-custom-picker',
          onPick: (hex) => {
            customField.setDraft(hex);
            void customField.commit();
          },
        }}
        name={inkName}
        hex={ink}
        nameTestId="accent-ink-name"
      />
      <QFieldNote
        text={customField.error}
        className={styles.fieldError}
        testId="accent-custom-error"
      />
    </div>
  );
}

export function CustomPagesHint({ text }: { text: string }) {
  return <span className={styles.artworkCountHint}>{text}</span>;
}
