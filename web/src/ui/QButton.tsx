import { Button } from '@ui-sdk/react/button';
import React from 'react';
import styles from './ui.module.css';

/** `ribbon` is a large stacked ribbon command; `ribbonPrimary` is the same shape in accent fill. */
export type QButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'ribbon' | 'ribbonPrimary';
export type QButtonSize = 'xs' | 'sm' | 'md';

export interface QButtonProps {
  children?: React.ReactNode;
  icon?: React.ReactNode;
  variant?: QButtonVariant;
  size?: QButtonSize;
  active?: boolean;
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

  const btn = (
    <Button
      type={type}
      disabled={isDisabled}
      aria-busy={busy ? true : undefined}
      data-q-tip={!isDisabled && title ? title : undefined}
      aria-label={ariaLabel}
      aria-pressed={active ? true : undefined}
      data-testid={testId}
      data-q-slot="button"
      data-agent-confirm={agentConfirm}
      className={cls}
      onClick={onClick ? () => onClick() : undefined}
    >
      {busy ? <span className={styles.btnSpinner} aria-hidden="true" /> : icon}
      {isRibbon && children !== undefined ? (
        <span className={styles.ribbonLabel}>{children}</span>
      ) : collapseLabel && children !== undefined ? (
        <span className={styles.collapsibleLabel}>{children}</span>
      ) : (
        children
      )}
    </Button>
  );

  if (isDisabled && title) {
    return (
      <span style={{ display: 'inline-flex' }} data-q-tip={title}>
        {btn}
      </span>
    );
  }
  return btn;
}
