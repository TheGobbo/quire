import { type RefObject, useEffect, useEffectEvent, useLayoutEffect, useRef } from 'react';
import { createWheelNotchAccumulator, verticalWheelDirection } from '@/ui/scroll';
import { type FitZoomState, hasVisibleOverlay, useSwipeTurn } from './canvasHooks';

interface CanvasGestures {
  zoom: FitZoomState;
  relative: number;
  onZoomPage?: (index: number) => void;
  ready?: boolean;
  enabled: boolean;
  dir: 'ltr' | 'rtl';
  onPrev: () => void;
  onNext: () => void;
}

const INTERACTIVE = 'button, a, input, textarea, select, [contenteditable], [role="slider"], [data-canvas-card]';

interface Anchor {
  page: string;
  x: number;
  y: number;
  clientX: number;
  clientY: number;
}

/**
 * Wheel zoom at the pointer, mouse panning and touch page turns for one scrolling stage. An object
 * on the paper that moves by dragging carries `data-canvas-drag`, so pressing it never pans, and
 * two fingers pan there instead. Elsewhere the browser scrolls for touch.
 */
export function useCanvasGestures(
  stageRef: RefObject<HTMLElement | null>,
  options: CanvasGestures,
) {
  const { zoom, relative, ready = true, onZoomPage } = options;
  useSwipeTurn(stageRef, options);
  const anchor = useRef<Anchor | null>(null);

  const zoomAt = useEffectEvent((event: WheelEvent, direction: -1 | 1) => {
    if (direction < 0 ? !zoom.canZoomIn(relative) : !zoom.canZoomOut) return;
    const paper = (event.target as Element).closest<HTMLElement>('[data-canvas-page]');
    if (paper) {
      const rect = paper.getBoundingClientRect();
      const page = paper.dataset.canvasPage!;
      anchor.current = {
        page,
        x: (event.clientX - rect.left) / rect.width,
        y: (event.clientY - rect.top) / rect.height,
        clientX: event.clientX,
        clientY: event.clientY,
      };
      onZoomPage?.(Number(page));
    }
    if (direction < 0) zoom.zoomIn(relative);
    else zoom.zoomOut(relative);
  });

  // Apply only to wheel steps, after the normal button/page-turn framing has run. Find the page
  // again: it can move or remount as the blank spacer or second sheet side disappears.
  useLayoutEffect(() => {
    const stage = stageRef.current;
    const point = anchor.current;
    if (!stage || !point) return;
    anchor.current = null;
    const paper = stage.querySelector(`[data-canvas-page="${point.page}"]`);
    if (!paper) return;
    const rect = paper.getBoundingClientRect();
    stage.scrollLeft += rect.left + point.x * rect.width - point.clientX;
    stage.scrollTop += rect.top + point.y * rect.height - point.clientY;
  }, [stageRef, zoom.mode, zoom.zoom]);

  useEffect(() => {
    const stage = stageRef.current;
    if (!stage || !ready) return;
    const wheel = createWheelNotchAccumulator(undefined, undefined, undefined, verticalWheelDirection);
    const onWheel = (event: WheelEvent) => {
      if (event.defaultPrevented || event.ctrlKey === event.metaKey || event.altKey || event.shiftKey) return;
      if (!verticalWheelDirection(event) || (event.target as Element).closest(INTERACTIVE) || hasVisibleOverlay(stage)) return;
      event.preventDefault();
      const step = wheel.push(event);
      if (step) zoomAt(event, step);
    };
    stage.addEventListener('wheel', onWheel, { passive: false });
    const stopMousePan = bindMousePan(stage);
    const stopTouchPan = bindTouchPan(stage);
    return () => {
      stage.removeEventListener('wheel', onWheel);
      stopMousePan();
      stopTouchPan();
    };
  }, [stageRef, ready]);
}

function bindMousePan(stage: HTMLElement) {
  let drag: { id: number; x: number; y: number; left: number; top: number } | null = null;
  const finish = () => {
    drag = null;
    delete stage.dataset.panning;
  };
  const down = (event: PointerEvent) => {
    if (event.pointerType !== 'mouse' || event.button !== 0 || event.defaultPrevented || !stage.hasAttribute('data-can-pan')) return;
    const target = event.target as Element;
    if (target.closest(INTERACTIVE) || target.closest('[data-canvas-drag]') || hasVisibleOverlay(stage)) return;
    const bounds = stage.getBoundingClientRect();
    if (event.clientX >= bounds.left + stage.clientWidth || event.clientY >= bounds.top + stage.clientHeight) return;
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY, left: stage.scrollLeft, top: stage.scrollTop };
    // Keep the original page as click target until the pointer really moves. Double-click
    // still opens the chapter, while a drag ending on a different page cannot activate it.
    target.setPointerCapture(event.pointerId);
  };
  const move = (event: PointerEvent) => {
    if (!drag || event.pointerId !== drag.id) return;
    if (!(event.buttons & 1)) return finish();
    const dx = drag.x - event.clientX;
    const dy = drag.y - event.clientY;
    if (!stage.hasAttribute('data-panning')) {
      if (Math.hypot(dx, dy) < 3) return;
      stage.setPointerCapture(event.pointerId);
      stage.dataset.panning = '';
    }
    stage.scrollLeft = drag.left + dx;
    stage.scrollTop = drag.top + dy;
  };
  const up = (event: PointerEvent) => {
    if (event.pointerId === drag?.id) finish();
  };
  stage.addEventListener('pointerdown', down);
  stage.addEventListener('pointermove', move);
  stage.addEventListener('pointerup', up);
  stage.addEventListener('pointercancel', up);
  window.addEventListener('blur', finish);
  return () => {
    finish();
    stage.removeEventListener('pointerdown', down);
    stage.removeEventListener('pointermove', move);
    stage.removeEventListener('pointerup', up);
    stage.removeEventListener('pointercancel', up);
    window.removeEventListener('blur', finish);
  };
}

function bindTouchPan(stage: HTMLElement) {
  const fingers = new Map<number, { x: number; y: number; onObject: boolean }>();
  let from: { x: number; y: number; left: number; top: number } | null = null;
  const middle = () => {
    const [a, b] = [...fingers.values()];
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
  };
  const down = (event: PointerEvent) => {
    if (event.pointerType !== 'touch') return;
    if (event.isPrimary) {
      fingers.clear();
      from = null;
    }
    if (fingers.size === 2) return;
    const onObject = (event.target as Element).closest('[data-canvas-drag]') !== null;
    fingers.set(event.pointerId, { x: event.clientX, y: event.clientY, onObject });
    if (fingers.size < 2 || ![...fingers.values()].some((finger) => finger.onObject)) return;
    // The object underneath has released its own capture, so a finger may now leave the stage.
    for (const id of fingers.keys()) stage.setPointerCapture(id);
    from = { ...middle(), left: stage.scrollLeft, top: stage.scrollTop };
  };
  const move = (event: PointerEvent) => {
    const finger = fingers.get(event.pointerId);
    if (!finger) return;
    finger.x = event.clientX;
    finger.y = event.clientY;
    if (!from) return;
    const to = middle();
    stage.scrollLeft = from.left + from.x - to.x;
    stage.scrollTop = from.top + from.y - to.y;
  };
  const up = (event: PointerEvent) => {
    if (fingers.delete(event.pointerId)) from = null;
  };
  stage.addEventListener('pointerdown', down);
  stage.addEventListener('pointermove', move);
  stage.addEventListener('pointerup', up);
  stage.addEventListener('pointercancel', up);
  return () => {
    stage.removeEventListener('pointerdown', down);
    stage.removeEventListener('pointermove', move);
    stage.removeEventListener('pointerup', up);
    stage.removeEventListener('pointercancel', up);
  };
}
