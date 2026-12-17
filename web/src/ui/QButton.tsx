import { Button } from '@ui-sdk/react/button';
import React from 'react';
import { useToolbarContext } from './QToolbar';
import styles from './buttons.module.css';

/** `ribbonPrimary` is reserved for a tab's single output action (Typeset Full Book, Print Sheets PDF). */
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
  /**
   * Reserve the spinner slot while idle so going busy never shifts neighboring controls; an equal
   * slot after the label keeps the label centred.
   */
  reserveBusyWidth?: boolean;
  /** In `QToolbar variant="sheet"`, lift this command into the pinned sheet footer. */
  sheetFooter?: boolean;
  type?: 'button' | 'submit' | 'reset';
  href?: string;
  /** Open an external reference without navigating away from the current book. */
  newTab?: boolean;
  title?: string;
  /** Show the `title` tip above the button, clear of the controls below it. */
  tipAbove?: boolean;
  ariaLabel?: string;
  ariaDescribedBy?: string;
  ariaExpanded?: boolean;
  ariaControls?: string;
  testId?: string;
  tutorialTarget?: string;
  agentConfirm?: string;
  /** Marks a pure dialog close or cancel control (eligible for tutorial/guidance exit ringing). */
  dialogDismiss?: boolean;
  className?: string;
  /** `false` inside a grid or other composite whose arrow keys reach the button instead of Tab. */
  tabStop?: boolean;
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
  sheetFooter = false,
  type = 'button',
  href,
  newTab,
  title,
  tipAbove = false,
  ariaLabel,
  ariaDescribedBy,
  ariaExpanded,
  ariaControls,
  testId,
  tutorialTarget,
  agentConfirm,
  dialogDismiss = false,
  className,
  tabStop = true,
  onClick,
}: QButtonProps) {
  const { variant: toolbarVariant, onSheetAction } = useToolbarContext();
  const isRibbon = variant === 'ribbon' || variant === 'ribbonPrimary';
  const inSheet = toolbarVariant === 'sheet' && isRibbon;
  const isIconOnly = !children && Boolean(icon);

  let cls: string;
  let effectiveVariant: QButtonVariant = variant;
  if (inSheet && sheetFooter) {
    // The footer keeps the ribbon's accent: phone and desktop agree on the primary command.
    const tone = variant === 'ribbonPrimary' ? 'primary' : 'secondary';
    effectiveVariant = tone;
    cls = [
      styles.btn,
      styles['btn-md'],
      styles[`btn-${tone}`],
      styles.sheetFooterBtn,
      className ?? '',
    ]
      .filter(Boolean)
      .join(' ');
  } else if (inSheet) {
    const tone = variant === 'ribbonPrimary' ? 'primary' : 'secondary';
    effectiveVariant = tone;
    cls = [
      styles.btn,
      styles['btn-md'],
      styles[`btn-${tone}`],
      styles.sheetCmdBtn,
      active ? styles['btn-active'] : '',
      className ?? '',
    ]
      .filter(Boolean)
      .join(' ');
  } else {
    cls = [
      styles.btn,
      isRibbon ? styles['btn-ribbon'] : styles[`btn-${size}`],
      styles[`btn-${variant === 'ribbonPrimary' ? 'primary' : variant}`],
      active ? styles['btn-active'] : '',
      isIconOnly ? styles['btn-iconOnly'] : '',
      className ?? '',
    ]
      .filter(Boolean)
      .join(' ');
  }

  const isDisabled = disabled || busy || held;

  const handleClick = onClick
    ? () => {
        if (inSheet && onSheetAction) {
          onSheetAction();
        }
        onClick();
      }
    : undefined;

  // One root in every state: a button that turns busy or disabled under the pointer stays the
  // same node, so it keeps keyboard focus and its tip suppression (aria-disabled, still hoverable).
  return (
    <Button
      type={href ? undefined : type}
      render={
        href ? (
          <a href={href} target={newTab ? '_blank' : undefined} rel={newTab ? 'noopener noreferrer' : undefined} />
        ) : undefined
      }
      disabled={isDisabled}
      focusableWhenDisabled
      tabIndex={tabStop ? undefined : -1}
      aria-busy={busy ? true : undefined}
      data-q-held={held && !busy ? '' : undefined}
      data-q-tip={title || undefined}
      data-q-tip-place={title && tipAbove ? 'above' : undefined}
      aria-label={ariaLabel}
      aria-describedby={ariaDescribedBy}
      aria-expanded={ariaExpanded}
      aria-controls={ariaControls}
      aria-pressed={pressed}
      data-testid={testId}
      data-tutorial-target={tutorialTarget}
      data-q-slot="button"
      data-q-variant={effectiveVariant}
      data-q-dialog-exit={dialogDismiss ? '' : undefined}
      data-agent-confirm={agentConfirm}
      className={cls}
      onClick={handleClick}
    >
      {busy ? (
        <span className={styles.btnSpinner} aria-hidden="true" />
      ) : icon ? (
        icon
      ) : reserveBusyWidth ? (
        <span className={styles.btnSpinnerReserve} aria-hidden="true" />
      ) : null}
      {isRibbon && !inSheet && children !== undefined ? (
        <span className={styles.ribbonLabel} data-q-slot="ribbon-label">
          {children}
        </span>
      ) : inSheet && children !== undefined ? (
        <span className={styles.sheetCmdLabel}>{children}</span>
      ) : (
        children
      )}
      {/* The busy slot before the label is balanced after it, so the label stays centred idle and busy. */}
      {reserveBusyWidth && !icon ? <span className={styles.btnSpinnerReserve} aria-hidden="true" /> : null}
    </Button>
  );
}

QButton.displayName = 'QButton';
