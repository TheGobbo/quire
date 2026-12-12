import type React from 'react';
import type { ContractBounds, ImageDiagnostic } from '@/client/types';
import { dpiSeverityLabel, imageWarningHint } from '@/features/panels/inspectorWarnings';
import type { useI18n } from '@/i18n';
import { QBadge, QButton, QInput, QNumberInput, type TextCommitField } from '@/ui';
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

/** Fine-press second ink radio swatch strip + commit-on-blur custom hex input + ink name. */
export function AccentInkControl({
  values,
  customField,
  t,
  onSelectInk,
}: AccentInkControlProps) {
  const ink = values.accent_color ?? null;
  const preset = accentPresetFor(ink);
  const inkOn = ink !== null;
  const shownCustom = customField.draft ?? (inkOn && !preset ? (ink ?? '') : '');
  const inkName = !inkOn
    ? t('bookOpt.inkBlack')
    : preset
      ? t(`bookOpt.ink.${preset}`)
      : t('bookOpt.inkCustom');

  const pick = (accentColor: string | null) => {
    customField.cancel();
    onSelectInk(accentColor);
  };

  const swatches: ReadonlyArray<string | null> = [null, ...ACCENT_INK_PRESETS.map((p) => p.hex)];
  const checkedIndex = !inkOn
    ? 0
    : preset
      ? 1 + ACCENT_INK_PRESETS.findIndex((p) => p.id === preset)
      : -1;
  const tabStop = Math.max(0, checkedIndex);

  const swatchKeys = (index: number) => ({
    tabIndex: index === tabStop ? 0 : -1,
    onKeyDown: (e: React.KeyboardEvent<HTMLButtonElement>) => {
      const step =
        e.key === 'ArrowRight' || e.key === 'ArrowDown'
          ? 1
          : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
            ? -1
            : 0;
      if (step === 0) return;
      e.preventDefault();
      const next = (index + step + swatches.length) % swatches.length;
      const radios =
        e.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
      radios?.[next]?.focus();
      pick(swatches[next] ?? null);
    },
  });

  return (
    <div className={styles.inkBlock}>
      <div className={styles.inkStrip}>
        <div
          className={styles.inkSwatches}
          role="radiogroup"
          aria-labelledby="book-opt-ink-label"
        >
          <button
            type="button"
            role="radio"
            aria-checked={!inkOn}
            aria-label={t('bookOpt.inkBlack')}
            data-q-tip={t('bookOpt.inkBlack')}
            data-off=""
            className={styles.swatch}
            data-testid="accent-swatch-none"
            onClick={() => pick(null)}
            {...swatchKeys(0)}
          />
          {ACCENT_INK_PRESETS.map((p, i) => (
            <button
              key={p.id}
              {...swatchKeys(i + 1)}
              type="button"
              role="radio"
              aria-checked={preset === p.id}
              aria-label={t(`bookOpt.ink.${p.id}`)}
              data-q-tip={`${t(`bookOpt.ink.${p.id}`)} ${p.hex}`}
              className={styles.swatch}
              style={{ '--q-swatch': p.hex } as React.CSSProperties}
              data-testid={`accent-swatch-${p.id}`}
              onClick={() => pick(p.hex)}
            />
          ))}
        </div>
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
        <span className={styles.inkName} data-testid="accent-ink-name">
          {inkName}
        </span>
      </div>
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
