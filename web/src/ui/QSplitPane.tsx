import {
  createResizableController,
  Resizable,
  ResizableHandle,
  ResizablePanel,
  type ResizableController,
} from '@ui-sdk/react/resizable';
import React, { createContext, useContext, useRef, useState } from 'react';
import styles from './navigation.module.css';

const SplitOrientationContext = createContext<'horizontal' | 'vertical'>('horizontal');

/** A handle on a QSplitPane for resizing its panels from outside the group. */
export function createSplitController(): ResizableController {
  return createResizableController();
}

/**
 * Clamps the first panel's percentage during a two-panel split drag so neither panel A (`minA`,
 * `maxA`) nor panel B (`minB`) drops below its minimum share.
 */
export function clampSplitSizes(
  proposedA: number,
  minA: number,
  maxA: number,
  minB: number,
): [number, number] {
  const safeMinA = Math.max(0, Math.min(100, minA));
  const safeMinB = Math.max(0, Math.min(100 - safeMinA, minB));
  const upperA = Math.max(safeMinA, Math.min(100 - safeMinB, maxA));
  const clampedA = Math.max(safeMinA, Math.min(upperA, proposedA));
  return [clampedA, Math.max(safeMinB, 100 - clampedA)];
}

function splitBoundToPercent(
  size: number | `${number}px` | undefined,
  containerPx: number,
  fallback: number,
): number {
  if (size === undefined) return fallback;
  if (typeof size === 'number') return size;
  if (size.endsWith('px') && containerPx > 0) {
    const px = Number.parseFloat(size);
    return Number.isFinite(px) ? (px / containerPx) * 100 : fallback;
  }
  return fallback;
}

export interface QSplitPaneProps {
  orientation?: 'horizontal' | 'vertical';
  autoSaveId?: string;
  ariaLabel?: string;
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
  ariaLabel,
  className,
  controller,
  onLayoutCommit,
  children,
}: QSplitPaneProps) {
  const [fallbackController] = useState(createSplitController);
  const activeController = controller ?? fallbackController;
  const rootRef = useRef<HTMLDivElement | null>(null);
  const clampingRef = useRef(false);

  const panels: QSplitPanelProps[] = [];
  for (const child of React.Children.toArray(children)) {
    if (React.isValidElement<QSplitPanelProps>(child) && child.type === QSplitPanel) {
      panels.push(child.props);
    }
  }

  return (
    <SplitOrientationContext.Provider value={orientation}>
      <Resizable
        ref={rootRef}
        orientation={orientation}
        autoSaveId={autoSaveId}
        aria-label={ariaLabel}
        controller={activeController}
        onLayoutChange={(layout, details) => {
          if (
            clampingRef.current ||
            (details.reason !== 'drag' && details.reason !== 'step-key') ||
            layout.length !== 2 ||
            panels.length !== 2
          ) {
            return;
          }
          const rect = rootRef.current?.getBoundingClientRect();
          const containerPx = rect ? (orientation === 'vertical' ? rect.height : rect.width) : 0;
          const minA = splitBoundToPercent(panels[0].minSize, containerPx, 0);
          const maxA = splitBoundToPercent(panels[0].maxSize, containerPx, 100);
          const minB = splitBoundToPercent(panels[1].minSize, containerPx, 0);
          const clamped = clampSplitSizes(layout[0], minA, maxA, minB);
          if (
            Math.abs(clamped[0] - layout[0]) > 0.05 ||
            Math.abs(clamped[1] - layout[1]) > 0.05
          ) {
            details.cancel();
            clampingRef.current = true;
            try {
              activeController.setLayout(clamped, { reason: 'imperative' });
            } finally {
              clampingRef.current = false;
            }
          }
        }}
        onLayoutCommit={onLayoutCommit ? (layout) => onLayoutCommit(layout) : undefined}
        data-q-slot="split-pane"
        className={`${styles.splitRoot} ${orientation === 'vertical' ? styles.splitVertical : ''} ${className ?? ''}`}
      >
        {children}
      </Resizable>
    </SplitOrientationContext.Provider>
  );
}

export interface QSplitPanelProps {
  id: string;
  defaultSize?: number | `${number}px`;
  minSize?: number | `${number}px`;
  maxSize?: number | `${number}px`;
  className?: string;
  children: React.ReactNode;
}

export function QSplitPanel({
  id,
  defaultSize,
  minSize,
  maxSize,
  className,
  children,
}: QSplitPanelProps) {
  const orientation = useContext(SplitOrientationContext);
  const floorStyle: React.CSSProperties | undefined =
    typeof minSize === 'string' && minSize.endsWith('px')
      ? orientation === 'vertical'
        ? { minHeight: `min(${minSize}, 100%)` }
        : { minWidth: `min(${minSize}, 100%)` }
      : undefined;

  return (
    <ResizablePanel
      id={id}
      defaultSize={defaultSize}
      minSize={minSize}
      maxSize={maxSize}
      style={floorStyle}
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
