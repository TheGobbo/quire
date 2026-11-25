import { Button } from '@ui-sdk/react/button';
import React from 'react';
import styles from './ui.module.css';

export type QButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger' | 'ribbon';
export type QButtonSize = 'xs' | 'sm' | 'md';

export interface QButtonProps {
  children?: React.ReactNode;
  icon?: React.ReactNode;
  variant?: QButtonVariant;
  size?: QButtonSize;
  active?: boolean;
  disabled?: boolean;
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
  type = 'button',
  title,
  ariaLabel,
  testId,
  agentConfirm,
  className,
  onClick,
}: QButtonProps) {
  const isIconOnly = !children && Boolean(icon);
  const cls = [
    styles.btn,
    variant === 'ribbon' ? styles['btn-ribbon'] : styles[`btn-${size}`],
    styles[`btn-${variant}`],
    active ? styles['btn-active'] : '',
    isIconOnly ? styles['btn-iconOnly'] : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <Button
      type={type}
      disabled={disabled}
      title={title}
      aria-label={ariaLabel}
      aria-pressed={active ? true : undefined}
      data-testid={testId}
      data-q-slot="button"
      data-agent-confirm={agentConfirm}
      className={cls}
      onClick={onClick ? () => onClick() : undefined}
    >
      {icon}
      {children}
    </Button>
  );
}
