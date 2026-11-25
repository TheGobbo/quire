import { Resizable, ResizableHandle, ResizablePanel } from '@ui-sdk/react/resizable';
import React from 'react';
import styles from './ui.module.css';

export interface QSplitPaneProps {
  orientation?: 'horizontal' | 'vertical';
  autoSaveId?: string;
  className?: string;
  children: React.ReactNode;
}

export function QSplitPane({
  orientation = 'horizontal',
  autoSaveId,
  className,
  children,
}: QSplitPaneProps) {
  return (
    <Resizable
      orientation={orientation}
      autoSaveId={autoSaveId}
      data-q-slot="split-pane"
      className={`${styles.splitRoot} ${orientation === 'vertical' ? styles.splitVertical : ''} ${className ?? ''}`}
    >
      {children}
    </Resizable>
  );
}

export interface QSplitPanelProps {
  id: string;
  defaultSize?: number | `${number}px`;
  minSize?: number | `${number}px`;
  maxSize?: number | `${number}px`;
  collapsible?: boolean;
  className?: string;
  children: React.ReactNode;
}

export function QSplitPanel({
  id,
  defaultSize,
  minSize,
  maxSize,
  collapsible,
  className,
  children,
}: QSplitPanelProps) {
  return (
    <ResizablePanel
      id={id}
      defaultSize={defaultSize}
      minSize={minSize}
      maxSize={maxSize}
      collapsible={collapsible}
      className={`${styles.splitPanel} ${className ?? ''}`}
    >
      {children}
    </ResizablePanel>
  );
}

export function QSplitHandle({
  orientation = 'horizontal',
  ariaLabel = 'Resize panel',
}: {
  orientation?: 'horizontal' | 'vertical';
  ariaLabel?: string;
}) {
  return (
    <ResizableHandle
      aria-label={ariaLabel}
      className={`${styles.splitHandle} ${
        orientation === 'vertical' ? styles.splitHandleVertical : styles.splitHandleHorizontal
      }`}
    />
  );
}
