import type { ContractBounds, ImageDiagnostic } from '@/client/types';
import { dpiSeverityLabel, imageWarningHint } from '@/features/panels/inspectorWarnings';
import type { useI18n } from '@/i18n';
import { QBadge, QButton, QInput, QNumberInput, QSwatchPicker, type TextCommitField } from '@/ui';
import { Palette } from '@/ui/icons';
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
 * the system colour picker), the ink's name, and a commit-on-blur hex field. A picked or typed
 * custom ink goes through `customField`, so core alone decides whether it is a valid colour.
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
  const shownCustom = customField.draft ?? customInk ?? '';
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
        hex={preset ? ink : null}
        nameTestId="accent-ink-name"
        after={
          <QInput
            className={styles.inkHex}
            ariaLabel={t('bookOpt.inkCustomAria')}
            title={t('bookOpt.inkCustomHint')}
            placeholder={t('bookOpt.inkCustom')}
            value={shownCustom}
            invalid={Boolean(customField.error)}
            testId="input-accent-custom"
            onChange={(val) => customField.setDraft(val)}
            onBlur={() => void customField.commit()}
            onEnter={() => void customField.commit()}
          />
        }
      />
      {customField.error && (
        <span className={styles.fieldError} role="alert" data-testid="accent-custom-error">
          {customField.error}
        </span>
      )}
    </div>
  );
}

export interface BlurCommitTextControlProps {
  field: TextCommitField;
  committedValue: string;
  ariaLabel: string;
  title?: string;
  placeholder?: string;
  maxLength?: number;
  disabled?: boolean;
  testId: string;
  errorTestId: string;
}

/** Single-line text input backed by `useBlurCommitField` (commits on blur/Enter, shows alert on error). */
export function BlurCommitTextControl({
  field,
  committedValue,
  ariaLabel,
  title,
  placeholder,
  maxLength,
  disabled = false,
  testId,
  errorTestId,
}: BlurCommitTextControlProps) {
  return (
    <div className={styles.textCommitWrap}>
      <QInput
        ariaLabel={ariaLabel}
        title={title}
        placeholder={placeholder}
        maxLength={maxLength}
        value={field.draft ?? committedValue}
        disabled={disabled}
        invalid={Boolean(field.error)}
        testId={testId}
        onChange={(val) => field.setDraft(val)}
        onBlur={() => void field.commit()}
        onEnter={() => void field.commit()}
      />
      {field.error && (
        <span className={styles.fieldError} role="alert" data-testid={errorTestId}>
          {field.error}
        </span>
      )}
    </div>
  );
}

export interface HeadingOrnamentAccessoryProps {
  canPickArt: boolean;
  artDpi: ImageDiagnostic | null;
  t: BookOptionsTranslate;
  onOpenAssets: () => void;
}

/** Inline accessory under the Heading ornament select: Add in Assets shortcut or DPI badge. */
export function HeadingOrnamentAccessory({
  canPickArt,
  artDpi,
  t,
  onOpenAssets,
}: HeadingOrnamentAccessoryProps) {
  if (!canPickArt) {
    return (
      <div className={styles.inlineAccessory}>
        <QButton
          variant="secondary"
          size="xs"
          icon={<Palette size={13} aria-hidden="true" />}
          title={t('bookOpt.addOrnamentInAssetsTip')}
          testId="book-options-add-heading-ornament"
          onClick={onOpenAssets}
        >
          {t('bookOpt.addOrnamentInAssets')}
        </QButton>
      </div>
    );
  }
  if (artDpi) {
    return (
      <div className={styles.inlineAccessory}>
        <QBadge
          tone={artDpi.severity === 'critical' ? 'danger' : 'warn'}
          focusable
          title={imageWarningHint(artDpi, t) ?? dpiSeverityLabel(artDpi.severity, t)}
          testId="book-opt-heading-ornament-dpi"
        >
          {artDpi.effective_dpi != null
            ? t('images.dpiValue', { dpi: Math.floor(artDpi.effective_dpi) })
            : dpiSeverityLabel(artDpi.severity, t)}
        </QBadge>
      </div>
    );
  }
  return null;
}

export interface OpacityPercentInputProps {
  opacity: number;
  bounds: ContractBounds['layout'];
  disabled: boolean;
  ariaLabel: string;
  title: string;
  unit: string;
  onChange: (nextOpacity: number) => void;
}

/** Percent view (10..100%) of core's 0.1..1.0 `chapter_heading_ornament_opacity` bound. */
export function OpacityPercentInput({
  opacity,
  bounds,
  disabled,
  ariaLabel,
  title,
  unit,
  onChange,
}: OpacityPercentInputProps) {
  return (
    <QNumberInput
      ariaLabel={ariaLabel}
      title={title}
      value={Math.round(opacity * 100)}
      min={Math.round(bounds.chapter_heading_ornament_opacity.min * 100)}
      max={Math.round(bounds.chapter_heading_ornament_opacity.max * 100)}
      step={5}
      integer
      disabled={disabled}
      unit={unit}
      testId="input-heading-ornament-opacity"
      onChange={(pct) => onChange(pct / 100)}
    />
  );
}

export function CustomPagesHint({ text }: { text: string }) {
  return <span className={styles.artworkCountHint}>{text}</span>;
}
