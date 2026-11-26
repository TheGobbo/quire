import { Toolbar, ToolbarGroup, ToolbarSeparator } from '@ui-sdk/react/toolbar';
import React from 'react';
import styles from './ui.module.css';

export function QToolbar({
  children,
  ariaLabel,
  testId,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
}) {
  return (
    <Toolbar
      orientation="horizontal"
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="ribbon-toolbar"
      className={styles.toolbar}
    >
      {children}
    </Toolbar>
  );
}

export function QToolbarGroup({
  label,
  children,
  disabled,
  pinned = false,
}: {
  label: string;
  children: React.ReactNode;
  disabled?: boolean;
  /** Keep this group visible at the trailing edge when the ribbon must scroll. */
  pinned?: boolean;
}) {
  return (
    <ToolbarGroup
      disabled={disabled}
      data-q-slot="ribbon-group"
      className={`${styles.toolbarGroup} ${pinned ? styles.toolbarGroupPinned : ''}`}
    >
      <div className={styles.toolbarGroupBody}>{children}</div>
      <div className={styles.toolbarGroupLabel}>{label}</div>
    </ToolbarGroup>
  );
}

export function QToolbarSeparator() {
  return <ToolbarSeparator data-q-slot="ribbon-separator" className={styles.toolbarSeparator} />;
}
