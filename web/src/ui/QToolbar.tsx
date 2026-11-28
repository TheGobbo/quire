import { Toolbar, ToolbarGroup, ToolbarSeparator } from '@ui-sdk/react/toolbar';
import React from 'react';
import styles from './ui.module.css';

/**
 * The ribbon body shared by every tab. One grammar for all of them (e2e/13-ribbon-layout.spec.ts
 * measures it): every group has the same height, so large commands share one icon row and one
 * label baseline and group labels share one baseline; command labels stay on one line; a group
 * holds at least two controls (only a tab's output command stands alone); separators keep the
 * same clear space on both sides; ribbon fields carry no title above them.
 */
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
      data-q-pinned={pinned ? '' : undefined}
      className={`${styles.toolbarGroup} ${pinned ? styles.toolbarGroupPinned : ''}`}
    >
      <div className={styles.toolbarGroupBody} data-q-slot="ribbon-group-body">
        {children}
      </div>
      <div className={styles.toolbarGroupLabel} data-q-slot="ribbon-group-label">
        {label}
      </div>
    </ToolbarGroup>
  );
}

export function QToolbarSeparator() {
  return <ToolbarSeparator data-q-slot="ribbon-separator" className={styles.toolbarSeparator} />;
}
