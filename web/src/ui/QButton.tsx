import { Button } from '@ui-sdk/react/button';
import React from 'react';
import styles from './ui.module.css';

/** `ribbonPrimary` is reserved for a tab's single output action (Compile Book, Download PDF). */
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
  /**
   * Temporarily held while another mutation runs: disabled (`aria-disabled`), focusable for its
   * reason tip, and stays at full contrast (never dims).
   */
  held?: boolean;
  /** Reserve the spinner slot width while idle so going busy never shifts neighboring controls. */
  reserveBusyWidth?: boolean;
  type?: 'button' | 'submit' | 'reset';
  href?: string;
  title?: string;
  ariaLabel?: string;
  ariaDescribedBy?: string;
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
  held = false,
  reserveBusyWidth = false,
  type = 'button',
  href,
  title,
  ariaLabel,
  ariaDescribedBy,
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

  const isDisabled = disabled || busy || held;

  // One root in every state: a button that turns busy or disabled under the pointer stays the
  // same node, so it keeps keyboard focus and its tip suppression (aria-disabled, still hoverable).
  return (
    <Button
      type={href ? undefined : type}
      render={href ? <a href={href} /> : undefined}
      disabled={isDisabled}
      focusableWhenDisabled
      aria-busy={busy ? true : undefined}
      data-q-held={held && !busy ? '' : undefined}
      data-q-tip={title || undefined}
      aria-label={ariaLabel}
      aria-describedby={ariaDescribedBy}
      aria-pressed={pressed}
      data-testid={testId}
      data-q-slot="button"
      data-q-variant={variant}
      data-agent-confirm={agentConfirm}
      className={cls}
      onClick={onClick ? () => onClick() : undefined}
    >
      {busy ? (
        <span className={styles.btnSpinner} aria-hidden="true" />
      ) : icon ? (
        icon
      ) : reserveBusyWidth ? (
        <span className={styles.btnSpinnerReserve} aria-hidden="true" />
      ) : null}
      {isRibbon && children !== undefined ? (
        <span className={styles.ribbonLabel} data-q-slot="ribbon-label">
          {children}
        </span>
      ) : (
        children
      )}
    </Button>
  );
}
