import type React from 'react';
import { useCallback, useEffect, useRef, useState } from 'react';

/** Shared direct-manipulation hit target sizes (`DA-10`): 24px fine, 36px coarse pointer. */
export const DRAG_HIT_TARGET_PX = {
  fine: 24,
  coarse: 36,
} as const;

export interface DragStartContext {
  pointerId: number;
  pointerType: string;
  startX: number;
  startY: number;
}

export interface DragMoveContext {
  pointerId: number;
  pointerType: string;
  clientX: number;
  clientY: number;
  dx: number;
  dy: number;
}

export interface UseDragFrameOptions {
  /** Disable pointer and keyboard manipulation. */
  disabled?: boolean;
  /**
   * Axis mode:
   * - `x`: horizontal handle (split handles, horizontal separators).
   * - `y`: vertical handle (vertical separators).
   * - `xy`: 2D frame (crop frames, artwork frames).
   */
  axis?: 'x' | 'y' | 'xy';
  /** Pointer movement threshold (px) before a touch drag starts (allows 450ms long-press tips). */
  touchSlopPx?: number;
  /** Called when a drag activates (after slop for touch, immediately on press for mouse/pen). */
  onDragStart?: (ctx: DragStartContext) => void;
  /** Called on every pointer move while dragging. */
  onDragMove?: (ctx: DragMoveContext) => void;
  /** Called when a drag finishes cleanly on pointerup. */
  onDragEnd?: (ctx: DragMoveContext) => void;
  /** Called when a drag is cancelled (Escape, pointercancel, or a second finger touching down). */
  onDragCancel?: () => void;
  /**
   * Keyboard arrow stepping: `dx`/`dy` are `-1 | 0 | 1`.
   * `coarse` is true when Shift is held (10x step per DA-10).
   */
  onStep?: (dx: -1 | 0 | 1, dy: -1 | 0 | 1, opts: { coarse: boolean }) => void;
  /** Optional `+`/`-` resize about the frame center (`+1` grows, `-1` shrinks). */
  onResize?: (delta: -1 | 1, opts: { coarse: boolean }) => void;
  /** Optional `Home` / `End` jump to first / last legal position. */
  onJump?: (edge: 'start' | 'end') => void;
  /** Optional `Delete` / `Backspace` removal (e.g. removing a split point). */
  onDelete?: () => void;
}

export interface UseDragFrameResult {
  /** True while a pointer drag is actively underway. */
  dragging: boolean;
  /** Programmatically cancel an active drag and invoke `onDragCancel`. */
  cancelDrag: () => void;
  /** Spread onto the interactive handle or frame element. */
  dragProps: {
    'data-dragging': '' | undefined;
    onPointerDown: (e: React.PointerEvent<HTMLElement | SVGElement>) => void;
    onPointerMove: (e: React.PointerEvent<HTMLElement | SVGElement>) => void;
    onPointerUp: (e: React.PointerEvent<HTMLElement | SVGElement>) => void;
    onPointerCancel: (e: React.PointerEvent<HTMLElement | SVGElement>) => void;
    onLostPointerCapture: (e: React.PointerEvent<HTMLElement | SVGElement>) => void;
    onKeyDown: (e: React.KeyboardEvent<HTMLElement | SVGElement>) => void;
  };
}

interface ActiveDragSession {
  pointerId: number;
  pointerType: string;
  target: Element;
  startX: number;
  startY: number;
  lastX: number;
  lastY: number;
  started: boolean;
}

/**
 * Shared direct-manipulation contract (`DA-10`) for split handles, crop frames, artwork frames,
 * and resizable separators:
 * - Touch slop lets 450ms long-press tooltips fire before a drag begins.
 * - Escape, `pointercancel`, or a second finger cancels the drag and restores prior state.
 * - Arrow keys step finely; Shift+Arrow steps 10x; `+`/`-` resize; Home/End jump; Delete removes.
 * - Sets `data-dragging` while active so `HoverTipLayer` stays silent.
 */
export function useDragFrame(options: UseDragFrameOptions): UseDragFrameResult {
  const optsRef = useRef(options);
  useEffect(() => {
    optsRef.current = options;
  });

  const sessionRef = useRef<ActiveDragSession | null>(null);
  const windowCleanupRef = useRef<(() => void) | null>(null);
  const [dragging, setDragging] = useState(false);

  const releaseCapture = (session: ActiveDragSession) => {
    try {
      if ('releasePointerCapture' in session.target) {
        (session.target as HTMLElement).releasePointerCapture(session.pointerId);
      }
    } catch {
      // Ignore if pointer capture was already released or not supported (jsdom).
    }
  };

  const finishSession = useCallback((cancelled: boolean) => {
    const session = sessionRef.current;
    if (!session) return;
    sessionRef.current = null;
    windowCleanupRef.current?.();
    windowCleanupRef.current = null;
    releaseCapture(session);
    const wasStarted = session.started;
    setDragging(false);
    if (!wasStarted) return;
    if (cancelled) {
      optsRef.current.onDragCancel?.();
    } else {
      optsRef.current.onDragEnd?.({
        pointerId: session.pointerId,
        pointerType: session.pointerType,
        clientX: session.lastX,
        clientY: session.lastY,
        dx: session.lastX - session.startX,
        dy: session.lastY - session.startY,
      });
    }
  }, []);

  const attachWindowListeners = useCallback(() => {
    windowCleanupRef.current?.();
    // Cancel on Escape (capture phase, stopping propagation so an enclosing modal dialog stays open)
    // or when a second touch finger lands anywhere on the window (including during touch slop).
    const onWindowKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && sessionRef.current?.started) {
        e.preventDefault();
        e.stopPropagation();
        finishSession(true);
      }
    };
    const onWindowPointerDown = (e: PointerEvent) => {
      const session = sessionRef.current;
      if (!session) return;
      if (e.pointerType === 'touch' && e.pointerId !== session.pointerId) {
        finishSession(true);
      }
    };
    window.addEventListener('keydown', onWindowKeyDown, true);
    window.addEventListener('pointerdown', onWindowPointerDown, true);
    windowCleanupRef.current = () => {
      window.removeEventListener('keydown', onWindowKeyDown, true);
      window.removeEventListener('pointerdown', onWindowPointerDown, true);
    };
  }, [finishSession]);

  const cancelDrag = useCallback(() => {
    finishSession(true);
  }, [finishSession]);

  // Cancel cleanly if disabled mid-drag or unmounted while dragging.
  useEffect(() => {
    if (options.disabled && sessionRef.current) {
      finishSession(true);
    }
  }, [options.disabled, finishSession]);

  useEffect(() => {
    return () => {
      const session = sessionRef.current;
      if (!session) return;
      sessionRef.current = null;
      windowCleanupRef.current?.();
      windowCleanupRef.current = null;
      releaseCapture(session);
      if (session.started) {
        optsRef.current.onDragCancel?.();
      }
    };
  }, []);

  const onPointerDown = useCallback((e: React.PointerEvent<HTMLElement | SVGElement>) => {
    const opts = optsRef.current;
    if (opts.disabled) return;
    if (e.pointerType === 'mouse' && e.button !== 0) return;

    const existing = sessionRef.current;
    if (existing) {
      // Second finger during an active or pending touch press cancels cleanly.
      if (e.pointerType === 'touch' && e.pointerId !== existing.pointerId) {
        finishSession(true);
      }
      return;
    }

    const slop = e.pointerType === 'touch' ? (opts.touchSlopPx ?? 4) : 0;
    const target = e.currentTarget;
    try {
      if ('setPointerCapture' in target) {
        (target as HTMLElement).setPointerCapture(e.pointerId);
      }
    } catch {
      // Ignore synthetic events in unit tests.
    }

    const session: ActiveDragSession = {
      pointerId: e.pointerId,
      pointerType: e.pointerType,
      target,
      startX: e.clientX,
      startY: e.clientY,
      lastX: e.clientX,
      lastY: e.clientY,
      started: slop === 0,
    };
    sessionRef.current = session;
    attachWindowListeners();

    if (session.started) {
      setDragging(true);
      opts.onDragStart?.({
        pointerId: e.pointerId,
        pointerType: e.pointerType,
        startX: e.clientX,
        startY: e.clientY,
      });
    }
  }, [attachWindowListeners, finishSession]);

  const onPointerMove = useCallback((e: React.PointerEvent<HTMLElement | SVGElement>) => {
    const session = sessionRef.current;
    if (!session || session.pointerId !== e.pointerId) return;
    const opts = optsRef.current;

    session.lastX = e.clientX;
    session.lastY = e.clientY;
    const dx = e.clientX - session.startX;
    const dy = e.clientY - session.startY;

    if (!session.started) {
      const slop = opts.touchSlopPx ?? 4;
      if (Math.hypot(dx, dy) < slop) return;
      session.started = true;
      setDragging(true);
      opts.onDragStart?.({
        pointerId: session.pointerId,
        pointerType: session.pointerType,
        startX: session.startX,
        startY: session.startY,
      });
    }

    opts.onDragMove?.({
      pointerId: e.pointerId,
      pointerType: e.pointerType,
      clientX: e.clientX,
      clientY: e.clientY,
      dx,
      dy,
    });
  }, []);

  const onPointerUp = useCallback((e: React.PointerEvent<HTMLElement | SVGElement>) => {
    const session = sessionRef.current;
    if (!session || session.pointerId !== e.pointerId) return;
    session.lastX = e.clientX;
    session.lastY = e.clientY;
    finishSession(false);
  }, [finishSession]);

  const onPointerCancel = useCallback((e: React.PointerEvent<HTMLElement | SVGElement>) => {
    const session = sessionRef.current;
    if (!session || session.pointerId !== e.pointerId) return;
    finishSession(true);
  }, [finishSession]);

  const onLostPointerCapture = useCallback((e: React.PointerEvent<HTMLElement | SVGElement>) => {
    const session = sessionRef.current;
    if (!session || session.pointerId !== e.pointerId) return;
    finishSession(true);
  }, [finishSession]);

  const onKeyDown = useCallback((e: React.KeyboardEvent<HTMLElement | SVGElement>) => {
    const opts = optsRef.current;
    if (opts.disabled) return;
    const axis = opts.axis ?? 'xy';
    const coarse = e.shiftKey;

    if (e.key === 'Escape' && sessionRef.current?.started) {
      e.preventDefault();
      e.stopPropagation();
      finishSession(true);
      return;
    }

    if (opts.onStep) {
      if (e.key === 'ArrowLeft' && (axis === 'x' || axis === 'xy')) {
        e.preventDefault();
        opts.onStep(-1, 0, { coarse });
        return;
      }
      if (e.key === 'ArrowRight' && (axis === 'x' || axis === 'xy')) {
        e.preventDefault();
        opts.onStep(1, 0, { coarse });
        return;
      }
      if (e.key === 'ArrowUp' && (axis === 'y' || axis === 'xy')) {
        e.preventDefault();
        opts.onStep(0, -1, { coarse });
        return;
      }
      if (e.key === 'ArrowDown' && (axis === 'y' || axis === 'xy')) {
        e.preventDefault();
        opts.onStep(0, 1, { coarse });
        return;
      }
    }

    if (opts.onResize) {
      if (e.key === '+' || e.key === '=') {
        e.preventDefault();
        opts.onResize(1, { coarse });
        return;
      }
      if (e.key === '-' || e.key === '_') {
        e.preventDefault();
        opts.onResize(-1, { coarse });
        return;
      }
    }

    if (opts.onJump) {
      if (e.key === 'Home') {
        e.preventDefault();
        opts.onJump('start');
        return;
      }
      if (e.key === 'End') {
        e.preventDefault();
        opts.onJump('end');
        return;
      }
    }

    if (opts.onDelete && (e.key === 'Delete' || e.key === 'Backspace')) {
      e.preventDefault();
      opts.onDelete();
    }
  }, [finishSession]);

  return {
    dragging,
    cancelDrag,
    dragProps: {
      'data-dragging': dragging ? '' : undefined,
      onPointerDown,
      onPointerMove,
      onPointerUp,
      onPointerCancel,
      onLostPointerCapture,
      onKeyDown,
    },
  };
}
