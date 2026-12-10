import type { AccentTargets } from '@/client/types';
import { useI18n } from '@/i18n';
import { QInput, QSectionHeading, QToggleChip } from '@/ui';
import { InkDrop } from '@/ui/icons';
import {
  ACCENT_INK_PRESETS,
  type AccentTargetLink,
  accentPresetFor,
} from './bookOptionsModel';
import { type BookOptionsSectionProps, FieldReason } from './sectionKit';
import type { TextCommitField } from './useBlurCommitField';
import optStyles from '@/features/ribbon/OptionsDialog.module.css';
import styles from './BookOptions.module.css';

export interface AccentInkSectionProps extends BookOptionsSectionProps {
  /** Typed custom `#RRGGBB`; commits on blur or Enter, and core refuses a malformed one. */
  customField: TextCommitField;
}

const TARGET_CHIPS: ReadonlyArray<{
  link: AccentTargetLink;
  key: keyof AccentTargets;
  label: 'bookOpt.accentHeadings' | 'bookOpt.accentDropCaps' | 'bookOpt.accentRules' | 'bookOpt.accentRunningHeads';
  tip: 'bookOpt.accentHeadingsTip' | 'bookOpt.accentDropCapsTip' | 'bookOpt.accentRulesTip' | 'bookOpt.accentRunningHeadsTip';
  testId: string;
}> = [
  { link: 'accentHeadings', key: 'headings', label: 'bookOpt.accentHeadings', tip: 'bookOpt.accentHeadingsTip', testId: 'chip-accent-headings' },
  { link: 'accentDropCap', key: 'drop_cap', label: 'bookOpt.accentDropCaps', tip: 'bookOpt.accentDropCapsTip', testId: 'chip-accent-drop-cap' },
  { link: 'accentRules', key: 'rules', label: 'bookOpt.accentRules', tip: 'bookOpt.accentRulesTip', testId: 'chip-accent-rules' },
  { link: 'accentRunningHead', key: 'running_head', label: 'bookOpt.accentRunningHeads', tip: 'bookOpt.accentRunningHeadsTip', testId: 'chip-accent-running-head' },
];

/** Second ink: black (off), fine-press presets, or a typed `#RRGGBB`, and what it prints on. */
export function AccentInkSection({ layout, apply, linkProps, customField }: AccentInkSectionProps) {
  const { t } = useI18n();
  const ink = layout.accent_color ?? null;
  const preset = accentPresetFor(ink);
  const inkOn = ink !== null;
  const shownCustom = customField.draft ?? (inkOn && !preset ? (ink ?? '') : '');
  const inkName = !inkOn
    ? t('bookOpt.inkBlack')
    : preset
      ? t(`bookOpt.ink.${preset}`)
      : t('bookOpt.inkCustom');

  const pick = (accent_color: string | null) => {
    customField.cancel();
    apply('accentInk', { accent_color });
  };

  // Radio group keys: one tab stop on the checked swatch (the first while a custom ink is set),
  // and arrows move focus and select, wrapping at the ends.
  const swatches: ReadonlyArray<string | null> = [null, ...ACCENT_INK_PRESETS.map((p) => p.hex)];
  const checkedIndex = !inkOn ? 0 : preset ? 1 + ACCENT_INK_PRESETS.findIndex((p) => p.id === preset) : -1;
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
      const radios = e.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
      radios?.[next]?.focus();
      pick(swatches[next] ?? null);
    },
  });

  return (
    <div className={optStyles.bookOptSection}>
      <QSectionHeading ruled icon={<InkDrop size={15} aria-hidden="true" />}>
        {t('bookOpt.sectionAccent')}
      </QSectionHeading>

      <div {...linkProps('accentInk', true)}>
        <span className={styles.inkLabel} id="book-opt-ink-label">
          {t('bookOpt.ink')}
        </span>
        <div className={styles.inkStrip}>
          <div className={styles.inkSwatches} role="radiogroup" aria-labelledby="book-opt-ink-label">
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

      <div className={styles.applyField}>
        <span className={styles.inkLabel} id="book-opt-apply-label">
          {t('bookOpt.applyTo')}
        </span>
        <div className={styles.chipGrid} role="group" aria-labelledby="book-opt-apply-label">
          {TARGET_CHIPS.map((c) => (
            <div key={c.key} {...linkProps(c.link)}>
              <QToggleChip
                label={t(c.label)}
                title={inkOn ? t(c.tip) : t('bookOpt.applyToOffTip')}
                pressed={inkOn && layout.accent_targets[c.key]}
                swatch={ink}
                disabled={!inkOn}
                testId={c.testId}
                onChange={(on) => apply(c.link, { accent_targets: { [c.key]: on } })}
              />
            </div>
          ))}
        </div>
        <div className={styles.reasonSlot}>
          {!inkOn && (
            <FieldReason
              text={t('bookOpt.applyToOff')}
              tip={t('bookOpt.applyToOffTip')}
              testId="book-opt-reason-accent-targets"
            />
          )}
        </div>
      </div>
    </div>
  );
}

