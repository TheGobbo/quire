import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/react/tabs';
import React from 'react';
import styles from './ui.module.css';

export interface QTabsProps<T extends string = string> {
  value: T;
  onChange: (value: T) => void;
  children: React.ReactNode;
  className?: string;
  testId?: string;
}

export function QTabs<T extends string = string>({
  value,
  onChange,
  children,
  className,
  testId,
}: QTabsProps<T>) {
  return (
    <Tabs
      value={value}
      onValueChange={(next) => {
        if (next && next !== value) {
          onChange(next as T);
        }
      }}
      data-testid={testId}
      data-q-slot="tabs"
      className={`${styles.tabsRoot} ${className ?? ''}`}
    >
      {children}
    </Tabs>
  );
}

export function QTabsList({
  children,
  compact = false,
  ariaLabel,
}: {
  children: React.ReactNode;
  compact?: boolean;
  ariaLabel?: string;
}) {
  return (
    <TabsList
      aria-label={ariaLabel}
      data-q-slot="tabs-list"
      className={`${styles.tabsList} ${compact ? styles.tabsListCompact : ''}`}
    >
      {children}
    </TabsList>
  );
}

export function QTabsTab({
  value,
  children,
  disabled,
  testId,
  title,
  onClick,
  onDoubleClick,
}: {
  value: string;
  children: React.ReactNode;
  disabled?: boolean;
  testId?: string;
  title?: string;
  /** Receives the click count (`event.detail`): 1 for a single click, 2 within a double-click. */
  onClick?: (clickCount: number) => void;
  onDoubleClick?: () => void;
}) {
  const parts = React.Children.toArray(children);
  const boldLabel = parts.every((p) => typeof p === 'string' || typeof p === 'number')
    ? parts.join('')
    : null;
  return (
    <TabsTab
      value={value}
      disabled={disabled}
      data-testid={testId}
      data-q-slot="tabs-tab"
      className={styles.tabsTab}
      data-q-tip={title ?? undefined}
      onClick={onClick ? (event) => onClick(event.detail) : undefined}
      onDoubleClick={onDoubleClick ? () => onDoubleClick() : undefined}
    >
      {boldLabel === null ? (
        children
      ) : (
        // The selected tab is bold; reserving the bold width keeps the tab row still on every switch.
        <span className={styles.tabsTabLabel} data-label={boldLabel}>
          {children}
        </span>
      )}
    </TabsTab>
  );
}

export function QTabsPanel({
  value,
  children,
  className,
}: {
  value: string;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <TabsPanel value={value} data-q-slot="tabs-panel" className={`${styles.tabsPanel} ${className ?? ''}`}>
      {children}
    </TabsPanel>
  );
}
