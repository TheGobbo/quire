import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { MODAL_LAYER_QUERY } from './dialogFocus';
import { READ_MS_PER_LETTER, readingLetters } from './readingTime';
import { placeTip, type TipAnchor } from './tipPlacement';
import { FLOATING_MENU_SELECTORS } from './QOverlays';
import { useTopLayer } from './topLayer';
import styles from './overlays.module.css';

const SHOW_DELAY_MS = 380;
const LONG_PRESS_MS = 450;
const TOUCH_MOVE_SLOP_PX = 10;
/** A touch tip has no pointer to keep it open, so it stays long enough to read its letters. */
const TOUCH_MIN_MS = 2200;
/** Height kept clear below the pointer for a `data-q-tip-place="pointer"` tip: the cursor itself. */
const POINTER_CLEARANCE = 20;

const POPOVER_OPEN_SELECTORS =
  '[role="listbox"]:popover-open, [role="menu"]:popover-open, [data-slot="popover-content"]:popover-open, [data-q-slot="popover"]:popover-open';
const DATA_OPEN_SELECTORS =
  '[role="listbox"][data-open], [role="menu"][data-open], [data-slot="popover-content"][data-open], [data-q-slot="popover"][data-open]';
const EXPANDED_POPUP_TRIGGER_SELECTORS =
  '[aria-haspopup][aria-expanded="true"], [role="combobox"][aria-expanded="true"]';
const FLOATING_MENU_ANCESTOR_SELECTORS =
  '[role="listbox"], [role="menu"], [data-slot="popover-content"], [data-q-slot="popover"]';
const PREFER_ABOVE_SLOT_SELECTORS =
  '[data-q-slot="select"], [data-q-slot="input"], [data-q-slot="input-field"], [data-q-slot="textarea-field"], [data-q-slot="number-input"]';
const PREFER_ABOVE_CHILD_SELECTORS = 'select, input, textarea, [aria-haspopup], [role="combobox"]';

function hasActiveFloatingControl(): boolean {
  if (typeof document === 'undefined') return false;

  if (document.querySelector('[data-dragging]')) return true;

  try {
    if (document.querySelector(POPOVER_OPEN_SELECTORS)) return true;
  } catch {
    // Ignore environments whose CSS selector engine does not support `:popover-open`.
  }

  if (document.querySelector(DATA_OPEN_SELECTORS)) return true;
  if (document.querySelector(EXPANDED_POPUP_TRIGGER_SELECTORS)) return true;
  const menus = document.querySelectorAll<HTMLElement>(FLOATING_MENU_SELECTORS);
  for (const menu of menus) {
    if (menu.hidden) continue;
    const rect = menu.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return true;
  }

  return false;
}

/**
 * Whether `el` is an expanded trigger whose `aria-controls` names a list or menu now on screen.
 * Its tip would sit over the options it just opened. A trigger that controls anything else (a
 * panel, a section body, a tree group) keeps its tip while expanded.
 */
function opensVisibleList(el: Element): boolean {
  if (el.getAttribute('aria-expanded') !== 'true') return false;
  const ids = el.getAttribute('aria-controls')?.split(/\s+/).filter(Boolean) ?? [];
  return ids.some((id) => {
    const list = document.getElementById(id);
    if (!list?.matches('[role="listbox"], [role="menu"]')) return false;
    const rect = list.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  });
}

function shouldPreferAbove(el: Element): boolean {
  if (el.getAttribute('data-q-tip-place') === 'above') return true;
  return (
    el.matches(PREFER_ABOVE_SLOT_SELECTORS) ||
    el.querySelector(PREFER_ABOVE_CHILD_SELECTORS) !== null
  );
}

/** Resolves the nearest `[data-q-tip]` ancestor across HTML, SVG, and text-node targets. */
function findTipTarget(target: EventTarget | null): Element | null {
  const el =
    target instanceof Element
      ? target
      : target instanceof Node
        ? target.parentElement
        : null;
  // A card or tree row owns the focus stop and may cover its label with a stretched hit area.
  if (el?.hasAttribute('data-q-tip-from-label')) {
    return el.querySelector('[data-q-slot="filename"][data-q-tip]');
  }
  return el?.closest('[data-q-tip]') ?? null;
}

const BOTTOM_BAR = '[data-q-toast-float], [data-testid="status-bar"]';
const TIP_SHELL = `${MODAL_LAYER_QUERY}, [data-q-sheet]`;

/** Measure the active shell once when the tip opens, never while following the pointer. */
function tipSpace(el: Element, rect: DOMRect) {
  const shell = el.closest(TIP_SHELL);
  const actions: DOMRect[] = [];
  const previews: DOMRect[] = [];
  const bar = shell ? null : el.closest(BOTTOM_BAR);
  const regions = bar
    ? document.querySelectorAll(`${BOTTOM_BAR}, [data-q-persistent-overlay]`)
    : shell?.querySelectorAll('[data-q-dialog-footer], [data-q-dialog-dismiss], [data-agent-watch]');
  for (const region of regions ?? []) {
    if (region.closest(TIP_SHELL) !== shell) continue;
    const box = region.getBoundingClientRect();
    if (!box.width || !box.height || getComputedStyle(region).visibility === 'hidden') continue;
    if (region.hasAttribute('data-agent-watch')) {
      if (!region.contains(el)) {
        previews.push(box);
      } else if (rect.width > 0 && region.hasAttribute('data-q-tip-outside')) {
        // A stacked toolbar and its preview need one clear edge for hints from either row.
        rect = new DOMRect(rect.left, box.top, rect.width, box.height);
      } else if (rect.width > 0) {
        // Within a watched pane, protect neighboring controls and their adjacent readout.
        // A pointer-following figure has no fixed row and keeps its pointer origin.
        const parent = el.parentElement;
        if (parent && parent !== region) {
          const group = parent.getBoundingClientRect();
          if (group.height > rect.height) previews.push(group);
        }
        for (const group of [el, parent]) {
          if (!group || group === region) break;
          for (const peer of [group.previousElementSibling, group.nextElementSibling]) {
            if (peer) previews.push(peer.getBoundingClientRect());
          }
        }
      }
    } else {
      actions.push(box);
      // A footer can stack status above its buttons. Keep the target’s horizontal center.
      if (region === bar || (region.hasAttribute('data-q-dialog-footer') && region.contains(el))) {
        rect = new DOMRect(rect.left, box.top, rect.width, box.height);
      }
    }
  }
  return { rect, actions, previews, bottomBar: Boolean(bar) };
}

/**
 * Lightweight global hover tooltip for any element carrying `data-q-tip`.
 * Measures its own box after mount and clamps strictly inside the viewport so tooltips
 * on edge/corner buttons never clip off screen, while staying silent behind dropdowns,
 * menus, popovers, and during slider drags. `data-q-tip-place="above"` prefers the space above
 * the element; `"pointer"` anchors a mouse tip just below the pointer and moves it with the
 * pointer, and a long-press tip just above the finger, instead of at the element.
 */
export function HoverTipLayer() {
  const [anchor, setAnchor] = useState<TipAnchor | null>(null);
  const tipRef = useRef<HTMLDivElement | null>(null);
  useTopLayer(tipRef, Boolean(anchor), 3);

  useEffect(() => {
    let timer: number | null = null;
    let autoDismissTimer: number | null = null;
    let stopWatchingLabel: (() => void) | undefined;
    let activeTarget: Element | null = null;
    let suppressedTarget: Element | null = null;
    // A held touch can outlast the tooltip. Suppress its click, never the next tap.
    let heldTouch: number | null = null;
    let lastModality: 'keyboard' | 'pointer' = 'pointer';
    // Where the mouse last moved. A pointerover at this same spot comes from layout moving an
    // element under a still pointer (a tab that widens on click), not from the user.
    let lastX = Number.NaN;
    let lastY = Number.NaN;
    let stillTarget: Element | null = null;
    let touchPress: {
      id: number;
      startX: number;
      startY: number;
      timer: number;
    } | null = null;

    const cancelTouchPress = () => {
      if (touchPress !== null) {
        window.clearTimeout(touchPress.timer);
        touchPress = null;
      }
    };

    /** The shown tip's target when it follows the pointer, else `null`. */
    let followTarget: Element | null = null;

    const hide = () => {
      activeTarget = null;
      followTarget = null;
      setAnchor(null);
    };

    const clear = () => {
      cancelTouchPress();
      stopWatchingLabel?.();
      stopWatchingLabel = undefined;
      if (timer !== null) {
        window.clearTimeout(timer);
        timer = null;
      }
      if (autoDismissTimer !== null) {
        window.clearTimeout(autoDismissTimer);
        autoDismissTimer = null;
      }
      hide();
    };

    /** `at`: the touch point a long press shows a `pointer` tip from. */
    const showFor = (el: Element, fromTouch = false, at?: { x: number; y: number }) => {
      timer = null;
      if (!el.isConnected || (!fromTouch && el === suppressedTarget) || hasActiveFloatingControl()) {
        clear();
        return;
      }
      const text = el.getAttribute('data-q-tip')?.trim();
      if (!text) return;
      if (opensVisibleList(el)) return;
      const box = el.getBoundingClientRect();
      if (box.width === 0 && box.height === 0) return;
      // A thin target (a line across a figure) or a large one (a whole figure) anchors its tip at
      // the pointer, not at its box, and the tip follows the pointer across it. A touch tip sits
      // above the finger that pressed.
      const pointerPlaced = el.getAttribute('data-q-tip-place') === 'pointer';
      const atPointer = !fromTouch && pointerPlaced && Number.isFinite(lastX);
      const rect = atPointer
        ? new DOMRect(lastX, lastY, 0, POINTER_CLEARANCE)
        : fromTouch && pointerPlaced && at
          ? new DOMRect(at.x, at.y, 0, 0)
          : box;
      followTarget = atPointer ? el : null;
      activeTarget = el;
      setAnchor({ text, ...tipSpace(el, rect), preferAbove: fromTouch || shouldPreferAbove(el), fromTouch });
      if (fromTouch) {
        if (autoDismissTimer !== null) window.clearTimeout(autoDismissTimer);
        autoDismissTimer = window.setTimeout(
          () => clear(),
          Math.max(TOUCH_MIN_MS, readingLetters(text) * READ_MS_PER_LETTER),
        );
      }
    };

    const arm = (el: Element) => {
      activeTarget = el;
      timer = window.setTimeout(() => showFor(el), SHOW_DELAY_MS);
    };

    const onOver = (e: PointerEvent) => {
      // Showing a top-layer tip can send mouse crossings under a stationary pointer.
      if (e.pointerType === 'touch' || touchPress) return;
      if (suppressedTarget && !suppressedTarget.isConnected) {
        suppressedTarget = null;
      }
      // No document-wide floating check here: it costs the size of the document on every
      // crossing. showFor asks once the delay ends, and dropFloatingCovered clears a shown tip.
      const el = findTipTarget(e.target);
      if (el && el === suppressedTarget) return;
      if (el === activeTarget) return;
      clear();
      stillTarget = null;
      if (!el || !el.getAttribute('data-q-tip')) return;
      // Layout moved this element under a still pointer: wait for the pointer to move (onMove).
      if (e.clientX === lastX && e.clientY === lastY) {
        stillTarget = el;
        return;
      }
      arm(el);
    };

    const onOut = (e: PointerEvent) => {
      if (e.pointerType === 'touch' || touchPress) return;
      const related = e.relatedTarget instanceof Node ? e.relatedTarget : null;
      if (suppressedTarget && (!related || !suppressedTarget.contains(related))) {
        const leftTarget = e.target instanceof Node ? e.target : null;
        if (!leftTarget || suppressedTarget.contains(leftTarget)) {
          suppressedTarget = null;
        }
      }
      if (!activeTarget) return;
      if (related && activeTarget.contains(related)) return;
      clear();
    };

    const onMove = (e: PointerEvent) => {
      if (e.pointerType === 'touch' && touchPress && touchPress.id === e.pointerId) {
        if (
          Math.hypot(e.clientX - touchPress.startX, e.clientY - touchPress.startY) >
          TOUCH_MOVE_SLOP_PX
        ) {
          cancelTouchPress();
        }
        return;
      }
      if (e.pointerType === 'touch' || touchPress) return;
      const moved = e.clientX !== lastX || e.clientY !== lastY;
      lastX = e.clientX;
      lastY = e.clientY;
      if (moved && followTarget !== null && findTipTarget(e.target) === followTarget) {
        const text = followTarget.getAttribute('data-q-tip')?.trim();
        if (text) {
          const rect = new DOMRect(lastX, lastY, 0, POINTER_CLEARANCE);
          setAnchor((current) => current && { ...current, text, rect, preferAbove: false });
        }
      }
      if (!moved || stillTarget === null) return;
      // The pointer moved over the element that onOver skipped because it arrived by layout.
      const el = findTipTarget(e.target);
      if (el === stillTarget && el !== suppressedTarget) {
        stillTarget = null;
        arm(el);
      }
    };

    const onPointerDown = (e: PointerEvent) => {
      lastModality = 'pointer';
      if (e.pointerType === 'touch' && !e.isPrimary) {
        cancelTouchPress();
        return;
      }
      heldTouch = null;
      if (e.pointerType === 'touch') {
        clear();
        const el = findTipTarget(e.target);
        if (!el || !el.getAttribute('data-q-tip')?.trim() || hasActiveFloatingControl()) return;
        // Let native text selection long-press work untouched inside editable fields.
        if (el.matches('input, textarea, [contenteditable]')) return;
        const pressId = e.pointerId;
        const pressTimer = window.setTimeout(() => {
          if (touchPress?.id !== pressId) return;
          showFor(el, true, { x: e.clientX, y: e.clientY });
          if (activeTarget === el) heldTouch = pressId;
        }, LONG_PRESS_MS);
        touchPress = {
          id: pressId,
          startX: e.clientX,
          startY: e.clientY,
          timer: pressTimer,
        };
        return;
      }
      suppressedTarget = findTipTarget(e.target);
      clear();
    };

    const onPointerUpOrCancel = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return;
      if (touchPress?.id === e.pointerId) cancelTouchPress();
      if (e.type === 'pointercancel' && heldTouch === e.pointerId) {
        heldTouch = null;
        clear();
      }
    };

    const onClick = (e: MouseEvent) => {
      if (heldTouch === null || !e.isTrusted || e.detail === 0) return;
      if (e instanceof PointerEvent && e.pointerId > 0 && e.pointerId !== heldTouch) return;
      heldTouch = null;
      e.preventDefault();
      e.stopPropagation();
    };

    const onContextMenu = (e: MouseEvent) => {
      if (heldTouch !== null || touchPress !== null) {
        const el = findTipTarget(e.target);
        if (el) e.preventDefault();
      }
    };

    let focusFrame = 0;
    const onFocusIn = (e: FocusEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      if (hasActiveFloatingControl() || target?.closest(FLOATING_MENU_ANCESTOR_SELECTORS)) {
        clear();
        return;
      }
      if (lastModality !== 'keyboard') return;
      clear();
      if (!target?.hasAttribute('data-q-tip-from-label')) {
        const el = findTipTarget(target);
        if (el) showFor(el);
        return;
      }
      // Measure after keyboard scrolling. The focused label can start or stop
      // overflowing on each resize, until focus moves or the user dismisses its tip.
      const stillFocused = () => document.activeElement === target && lastModality === 'keyboard';
      focusFrame = requestAnimationFrame(() => {
        if (!stillFocused()) return;
        const label = target.querySelector('[data-q-slot="filename"]');
        if (!label) return;
        const syncLabelTip = () => {
          if (!stillFocused()) return;
          if (label.hasAttribute('data-q-tip')) showFor(label);
          else hide();
        };
        const labelWatch = new MutationObserver(syncLabelTip);
        labelWatch.observe(label, { attributes: true, attributeFilter: ['data-q-tip'] });
        // A title can stay truncated while its card moves across the grid.
        window.addEventListener('resize', syncLabelTip);
        stopWatchingLabel = () => {
          labelWatch.disconnect();
          window.removeEventListener('resize', syncLabelTip);
        };
        syncLabelTip();
      });
    };

    const onFocusOut = (e: FocusEvent) => {
      cancelAnimationFrame(focusFrame);
      if (!activeTarget && !stopWatchingLabel) return;
      const related = e.relatedTarget instanceof Node ? e.relatedTarget : null;
      if (related && activeTarget?.contains(related)) return;
      clear();
    };

    const onKeyDown = (e: KeyboardEvent) => {
      cancelAnimationFrame(focusFrame);
      heldTouch = null;
      if (
        e.key === 'Tab' ||
        e.key.startsWith('Arrow') ||
        e.key === 'Home' ||
        e.key === 'End' ||
        e.key === 'PageUp' ||
        e.key === 'PageDown'
      ) {
        lastModality = 'keyboard';
      }
      clear();
    };

    // A menu, list or drag that starts while a tip is up or pending clears it. Every way one
    // starts changes the DOM or toggles a popover, so these events replace a check per move.
    const dropFloatingCovered = () => {
      if (activeTarget && (!activeTarget.isConnected || hasActiveFloatingControl())) {
        clear();
      }
    };
    const observer =
      typeof MutationObserver !== 'undefined' ? new MutationObserver(dropFloatingCovered) : null;

    observer?.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['aria-expanded', 'data-open', 'data-dragging', 'hidden'],
    });
    document.addEventListener('toggle', dropFloatingCovered, true);

    document.addEventListener('pointerover', onOver, true);
    document.addEventListener('pointerout', onOut, true);
    document.addEventListener('pointermove', onMove, true);
    document.addEventListener('focusin', onFocusIn, true);
    document.addEventListener('focusout', onFocusOut, true);
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('pointerup', onPointerUpOrCancel, true);
    window.addEventListener('pointercancel', onPointerUpOrCancel, true);
    window.addEventListener('click', onClick, true);
    window.addEventListener('contextmenu', onContextMenu, true);
    window.addEventListener('scroll', clear, true);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('blur', clear);
    return () => {
      cancelAnimationFrame(focusFrame);
      clear();
      suppressedTarget = null;
      observer?.disconnect();
      document.removeEventListener('toggle', dropFloatingCovered, true);
      document.removeEventListener('pointerover', onOver, true);
      document.removeEventListener('pointerout', onOut, true);
      document.removeEventListener('pointermove', onMove, true);
      document.removeEventListener('focusin', onFocusIn, true);
      document.removeEventListener('focusout', onFocusOut, true);
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('pointerup', onPointerUpOrCancel, true);
      window.removeEventListener('pointercancel', onPointerUpOrCancel, true);
      window.removeEventListener('click', onClick, true);
      window.removeEventListener('contextmenu', onContextMenu, true);
      window.removeEventListener('scroll', clear, true);
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('blur', clear);
    };
  }, []);

  useLayoutEffect(() => {
    const el = tipRef.current;
    if (!anchor || !el) return;
    const { left, top } = placeTip(
      anchor, el.offsetWidth, el.offsetHeight, window.innerWidth, window.innerHeight,
    );
    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
    el.style.visibility = 'visible';
  }, [anchor]);

  if (!anchor) return null;
  return (
    <div
      ref={tipRef}
      role="tooltip"
      className={styles.hoverTip}
      style={{ top: -9999, left: -9999, visibility: 'hidden' }}
      data-testid="hover-tooltip"
    >
      {anchor.text}
    </div>
  );
}
