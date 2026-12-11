import { Tree, TreeGroup, TreeItem, TreeItemIndicator, TreeItemLabel } from '@ui-sdk/react/tree';
import { ChevronRight } from './icons';
import React from 'react';
import styles from './navigation.module.css';

export interface QTreeProps {
  value: string | null;
  onChange: (value: string | null) => void;
  /** Fires on every click/Enter, even when clicking the already-selected item. */
  onActivate?: (value: string) => void;
  expanded?: string[];
  onExpandedChange?: (expanded: string[]) => void;
  ariaLabel: string;
  testId?: string;
  children: React.ReactNode;
}

export function QTree({
  value,
  onChange,
  onActivate,
  expanded,
  onExpandedChange,
  ariaLabel,
  testId,
  children,
}: QTreeProps) {
  return (
    <Tree
      mode="single"
      value={value}
      onValueChange={(next) => onChange(typeof next === 'string' ? next : null)}
      onAction={onActivate ? (key) => onActivate(key) : undefined}
      expanded={expanded}
      onExpandedChange={onExpandedChange ? (next) => onExpandedChange(next) : undefined}
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="tree"
      className={styles.treeRoot}
    >
      {children}
    </Tree>
  );
}

export interface QTreeItemProps {
  value: string;
  label: string;
  leading?: React.ReactNode;
  trailing?: React.ReactNode;
  active?: boolean;
  testId?: string;
  children?: React.ReactNode;
}

export function QTreeItem({
  value,
  label,
  leading,
  trailing,
  active = false,
  testId,
  children,
}: QTreeItemProps) {
  const hasChildren = React.Children.count(children) > 0;
  return (
    <TreeItem
      value={value}
      label={label}
      data-testid={testId}
      data-q-slot="tree-item"
      className={styles.treeItem}
    >
      <div className={`${styles.treeRow} ${active ? styles.treeRowActive : ''}`}>
        {hasChildren ? (
          <TreeItemIndicator className={styles.treeIndicator}>
            <ChevronRight size={13} aria-hidden="true" />
          </TreeItemIndicator>
        ) : (
          <span className={styles.treeIndicator} aria-hidden="true" />
        )}
        {leading}
        <TreeItemLabel className={styles.treeLabel} title={label}>
          {label}
        </TreeItemLabel>
        {trailing}
      </div>
      {hasChildren && <TreeGroup className={styles.treeGroup}>{children}</TreeGroup>}
    </TreeItem>
  );
}
