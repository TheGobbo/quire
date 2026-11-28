import { Button } from '@ui-sdk/react/button';
import React from 'react';
import styles from './ui.module.css';

/**
 * `ribbon` is a large stacked ribbon command (icon over a one-line label, centred in the ribbon
 * body; the button is as wide as its label); `ribbonPrimary` is the same shape in accent fill.
 *
 * Accent rule: `ribbonPrimary` marks the one action that produces a tab's output (Compile Book,
 * Download PDF). It is always on, whatever the book state; when the action cannot run it is
 * disabled and dims like any other button. Steps on the way (Impose Sheets) stay `ribbon`.
 */
export type QButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'ribbon' | 'ribbonPrimary';
export type QButtonSize = 'xs' | 'sm' | 'md';

export interface QButtonProps {
  children?: React.ReactNode;
  icon?: React.ReactNode;
  variant?: QButtonVariant;
  size?: QButtonSize;
  /** Visual "on" styling only; pass `pressed` too when the button is a toggle. */
  active?: boolean;
  /** Opt-in toggle semantics: renders `aria-pressed` as true or false. */
  pressed?: boolean;
  disabled?: boolean;
  /** Long-running command in flight: shows a spinner and stays legible while disabled. */
  busy?: boolean;
  /** Hide the text label below 1366px wide; pass `ariaLabel` so the name survives. */
  collapseLabel?: boolean;
  type?: 'button' | 'submit' | 'reset';
  title?: string;
  ariaLabel?: string;
  testId?: string;
  agentConfirm?: string;
  className?: string;
  onClick?: () => unknown;
}

export function QButton({
  children,
  icon,
  variant = 'secondary',
  size = 'sm',
  active = false,
  pressed,
  disabled = false,
  busy = false,
  collapseLabel = false,
  type = 'button',
  title,
  ariaLabel,
  testId,
  agentConfirm,
  className,
  onClick,
}: QButtonProps) {
  const isIconOnly = !children && Boolean(icon);
  const isRibbon = variant === 'ribbon' || variant === 'ribbonPrimary';
  const cls = [
    styles.btn,
    isRibbon ? styles['btn-ribbon'] : styles[`btn-${size}`],
    styles[`btn-${variant === 'ribbonPrimary' ? 'primary' : variant}`],
    active ? styles['btn-active'] : '',
    isIconOnly ? styles['btn-iconOnly'] : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');

  const isDisabled = disabled || busy;

  // One root in every state: a button that turns busy or disabled under the pointer stays the
  // same node, so it keeps keyboard focus and its tip suppression (aria-disabled, still hoverable).
  return (
    <Button
      type={type}
      disabled={isDisabled}
      focusableWhenDisabled
      aria-busy={busy ? true : undefined}
      data-q-tip={title || undefined}
      aria-label={ariaLabel}
      aria-pressed={pressed}
      data-testid={testId}
      data-q-slot="button"
      data-q-variant={variant}
      data-agent-confirm={agentConfirm}
      className={cls}
      onClick={onClick ? () => onClick() : undefined}
    >
      {busy ? <span className={styles.btnSpinner} aria-hidden="true" /> : icon}
      {isRibbon && children !== undefined ? (
        <span className={styles.ribbonLabel} data-q-slot="ribbon-label">
          {children}
        </span>
      ) : collapseLabel && children !== undefined ? (
        <span className={styles.collapsibleLabel}>{children}</span>
      ) : (
        children
      )}
    </Button>
  );
}
