import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useTopLayer } from './topLayer';
import styles from './ui.module.css';

interface TipAnchor {
  text: string;
  rect: DOMRect;
  preferAbove: boolean;
}

const SHOW_DELAY_MS = 380;
const EDGE_PAD = 8;
const GAP = 7;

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

  try {
    if (document.querySelector(POPOVER_OPEN_SELECTORS)) return true;
  } catch {
    // Ignore environments whose CSS selector engine does not support `:popover-open`.
  }

  if (document.querySelector(DATA_OPEN_SELECTORS)) return true;
  if (document.querySelector(EXPANDED_POPUP_TRIGGER_SELECTORS)) return true;
  if (document.querySelector('[data-dragging]')) return true;

  const menus = document.querySelectorAll<HTMLElement>('[role="listbox"], [role="menu"]');
  for (const menu of menus) {
    if (menu.hidden) continue;
    const rect = menu.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) return true;
  }

  return false;
}

function shouldPreferAbove(el: Element): boolean {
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
  return el?.closest('[data-q-tip]') ?? null;
}

/**
 * Lightweight global hover tooltip for any element carrying `data-q-tip`.
 * Measures its own box after mount and clamps strictly inside the viewport so tooltips
 * on edge/corner buttons never clip off screen, while staying silent whenever dropdowns,
 * menus, popovers, or slider drags are active.
 */
export function HoverTipLayer() {
  const [anchor, setAnchor] = useState<TipAnchor | null>(null);
  const tipRef = useRef<HTMLDivElement | null>(null);
  useTopLayer(tipRef, Boolean(anchor), 3);

  useEffect(() => {
    let timer: number | null = null;
    let activeTarget: Element | null = null;
    let suppressedTarget: Element | null = null;

    const clear = () => {
      if (timer !== null) {
        window.clearTimeout(timer);
        timer = null;
      }
      activeTarget = null;
      setAnchor(null);
    };

    const showFor = (el: Element) => {
      timer = null;
      if (!el.isConnected || el === suppressedTarget || hasActiveFloatingControl()) {
        clear();
        return;
      }
      const text = el.getAttribute('data-q-tip')?.trim();
      if (!text) return;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) return;
      setAnchor({ text, rect, preferAbove: shouldPreferAbove(el) });
    };

    const onOver = (e: PointerEvent) => {
      if (e.pointerType === 'touch') return;
      if (suppressedTarget && !suppressedTarget.isConnected) {
        suppressedTarget = null;
      }
      if (hasActiveFloatingControl()) {
        clear();
        return;
      }
      const el = findTipTarget(e.target);
      if (el && el === suppressedTarget) return;
      if (el === activeTarget) return;
      clear();
      if (!el || !el.getAttribute('data-q-tip')) return;
      activeTarget = el;
      timer = window.setTimeout(() => showFor(el), SHOW_DELAY_MS);
    };

    const onOut = (e: PointerEvent) => {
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

    const onMove = () => {
      if ((activeTarget !== null || timer !== null) && hasActiveFloatingControl()) {
        clear();
      }
    };

    const onPointerDown = (e: PointerEvent) => {
      suppressedTarget = findTipTarget(e.target);
      clear();
    };

    const onFocusIn = (e: FocusEvent) => {
      const target = e.target instanceof Element ? e.target : null;
      if (hasActiveFloatingControl() || target?.closest(FLOATING_MENU_ANCESTOR_SELECTORS)) {
        clear();
      }
    };

    const observer =
      typeof MutationObserver !== 'undefined'
        ? new MutationObserver(() => {
            if ((activeTarget !== null || timer !== null) && hasActiveFloatingControl()) {
              clear();
            }
          })
        : null;

    observer?.observe(document.body, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['aria-expanded', 'data-open', 'data-dragging'],
    });

    document.addEventListener('pointerover', onOver, true);
    document.addEventListener('pointerout', onOut, true);
    document.addEventListener('pointermove', onMove, true);
    document.addEventListener('focusin', onFocusIn, true);
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('scroll', clear, true);
    window.addEventListener('keydown', clear, true);
    window.addEventListener('blur', clear);
    return () => {
      clear();
      suppressedTarget = null;
      observer?.disconnect();
      document.removeEventListener('pointerover', onOver, true);
      document.removeEventListener('pointerout', onOut, true);
      document.removeEventListener('pointermove', onMove, true);
      document.removeEventListener('focusin', onFocusIn, true);
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('scroll', clear, true);
      window.removeEventListener('keydown', clear, true);
      window.removeEventListener('blur', clear);
    };
  }, []);

  useLayoutEffect(() => {
    const el = tipRef.current;
    if (!anchor || !el) return;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const w = el.offsetWidth;
    const h = el.offsetHeight;
    const { rect, preferAbove } = anchor;

    const idealLeft = rect.left + rect.width / 2 - w / 2;
    const left = Math.round(Math.max(EDGE_PAD, Math.min(vw - w - EDGE_PAD, idealLeft)));

    const fitsAbove = rect.top - GAP - h >= EDGE_PAD;
    const fitsBelow = rect.bottom + GAP + h + EDGE_PAD <= vh;
    const placeAbove = preferAbove ? fitsAbove : !fitsBelow && fitsAbove;
    const idealTop = placeAbove ? rect.top - GAP - h : rect.bottom + GAP;
    const top = Math.round(Math.max(EDGE_PAD, Math.min(vh - h - EDGE_PAD, idealTop)));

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
