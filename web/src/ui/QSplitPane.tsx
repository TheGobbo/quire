import {
  createResizableController,
  Resizable,
  ResizableHandle,
  ResizablePanel,
  type ResizableController,
} from '@ui-sdk/react/resizable';
import React from 'react';
import styles from './ui.module.css';

/** A handle on a QSplitPane for resizing its panels from outside the group. */
export function createSplitController(): ResizableController {
  return createResizableController();
}

export interface QSplitPaneProps {
  orientation?: 'horizontal' | 'vertical';
  autoSaveId?: string;
  className?: string;
  /** Resizes panels from outside the group (`createResizableController()`). */
  controller?: ResizableController;
  /** Runs once a user drag or key press that changed the layout ends. */
  onLayoutCommit?: (layout: number[]) => void;
  children: React.ReactNode;
}

export function QSplitPane({
  orientation = 'horizontal',
  autoSaveId,
  className,
  controller,
  onLayoutCommit,
  children,
}: QSplitPaneProps) {
  return (
    <Resizable
      orientation={orientation}
      autoSaveId={autoSaveId}
      controller={controller}
      onLayoutCommit={onLayoutCommit ? (layout) => onLayoutCommit(layout) : undefined}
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
