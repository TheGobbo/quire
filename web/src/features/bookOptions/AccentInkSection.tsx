import type { AccentTargets, LayoutSpec } from '@/client/types';
import { useI18n } from '@/i18n';
import {
  type OptionsSectionDef,
  QInput,
  QOptionsSheet,
  type TextCommitField,
} from '@/ui';
import { InkDrop } from '@/ui/icons';
import {
  ACCENT_INK_PRESETS,
  type AccentTargetLink,
  accentPresetFor,
  type BookPreviewLink,
} from './bookOptionsModel';
import type { BookOptionsSectionProps } from './sectionKit';
import styles from './BookOptions.module.css';

export interface AccentInkSectionProps extends BookOptionsSectionProps {
  /** Typed custom `#RRGGBB`; commits on blur or Enter, and core refuses a malformed one. */
  customField: TextCommitField;
}

type AccentInkValues = Pick<LayoutSpec, 'accent_color' | 'accent_targets'>;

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

  const section: OptionsSectionDef<AccentInkValues> = {
    id: 'accent-ink',
    label: t('bookOpt.sectionAccent'),
    icon: <InkDrop size={15} aria-hidden="true" />,
    layout: 'stack',
    items: [
      {
        id: 'accent_color',
        control: 'custom',
        part: 'accentInk',
        partTarget: true,
        render: () => (
          <>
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
          </>
        ),
      },
      {
        id: 'accent_targets',
        label: t('bookOpt.applyTo'),
        labelId: 'book-opt-apply-label',
        control: 'chips',
        reserveNoteSlot: true,
        off: (v) =>
          v.accent_color === null
            ? {
                text: t('bookOpt.applyToOff'),
                tip: t('bookOpt.applyToOffTip'),
                testId: 'book-opt-reason-accent-targets',
              }
            : false,
        chips: TARGET_CHIPS.map((c) => ({
          id: c.key,
          label: t(c.label),
          title: (_v, disabled) => (disabled ? t('bookOpt.applyToOffTip') : t(c.tip)),
          pressed: (v) => v.accent_targets[c.key],
          swatch: (v) => v.accent_color,
          part: c.link,
          testId: c.testId,
          onToggle: (on) => apply(c.link, { accent_targets: { [c.key]: on } }),
        })),
      },
    ],
  };

  return (
    <QOptionsSheet
      section={section}
      values={{ accent_color: ink, accent_targets: layout.accent_targets }}
      onChange={(patch) => apply('accentInk', patch)}
      linkProps={(part, target) => linkProps(part as BookPreviewLink, target)}
    />
  );
}
