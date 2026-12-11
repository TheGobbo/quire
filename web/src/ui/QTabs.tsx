import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/react/tabs';
import React, { useEffect, useRef } from 'react';
import { scrollElementIntoContainer } from './scroll';
import { useHorizontalScrollEdges } from './useHorizontalScrollEdges';
import styles from './navigation.module.css';

const ActiveTabContext = React.createContext<string | null>(null);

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
    <ActiveTabContext.Provider value={value}>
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
    </ActiveTabContext.Provider>
  );
}

export function QTabsList({
  children,
  compact = false,
  ariaLabel,
  scrollKey,
}: {
  children: React.ReactNode;
  compact?: boolean;
  ariaLabel?: string;
  /** Optional dependency key so scroll-edge cues re-measure when tabs appear or change count. */
  scrollKey?: string;
}) {
  const activeValue = React.useContext(ActiveTabContext);
  const listRef = useRef<HTMLDivElement | null>(null);
  const { canScrollStart, canScrollEnd } = useHorizontalScrollEdges(
    listRef,
    `${activeValue ?? ''}:${scrollKey ?? ''}`,
  );

  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const selected = list.querySelector<HTMLElement>('[aria-selected="true"], [data-selected]');
    if (selected) {
      scrollElementIntoContainer(selected, { inline: 'nearest', behavior: 'auto', container: list });
    }
  }, [activeValue]);

  return (
    <TabsList
      ref={listRef}
      aria-label={ariaLabel}
      data-q-slot="tabs-list"
      data-scroll-start={canScrollStart ? '' : undefined}
      data-scroll-end={canScrollEnd ? '' : undefined}
      data-q-compact={compact ? '' : undefined}
      className={`${styles.tabsList} ${compact ? styles.tabsListCompact : ''}`}
    >
      {children}
    </TabsList>
  );
}

export function QTabsTab({
  value,
  children,
  icon,
  ariaLabel,
  disabled,
  testId,
  title,
  ariaExpanded,
  ariaControls,
  onClick,
  onDoubleClick,
}: {
  value: string;
  children: React.ReactNode;
  icon?: React.ReactNode;
  ariaLabel?: string;
  disabled?: boolean;
  testId?: string;
  title?: string;
  ariaExpanded?: boolean;
  ariaControls?: string;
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
      aria-label={ariaLabel}
      aria-expanded={ariaExpanded}
      aria-controls={ariaControls}
      data-testid={testId}
      data-q-slot="tabs-tab"
      data-has-icon={icon ? '' : undefined}
      className={styles.tabsTab}
      data-q-tip={title ?? undefined}
      onClick={onClick ? (event) => onClick(event.detail) : undefined}
      onDoubleClick={onDoubleClick ? () => onDoubleClick() : undefined}
    >
      {icon && (
        <span className={styles.tabsTabIcon} data-q-slot="tabs-tab-icon" aria-hidden="true">
          {icon}
        </span>
      )}
      {boldLabel === null ? (
        <span className={styles.tabsTabLabel} data-q-slot="tabs-tab-label">
          {children}
        </span>
      ) : (
        // The selected tab is bold; reserving the bold width keeps the tab row still on every switch.
        <span className={styles.tabsTabLabel} data-q-slot="tabs-tab-label" data-label={boldLabel}>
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
