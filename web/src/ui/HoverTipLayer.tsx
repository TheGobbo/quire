import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useTopLayer } from './topLayer';
import styles from './ui.module.css';

interface TipAnchor {
  text: string;
  rect: DOMRect;
}

const SHOW_DELAY_MS = 240;
const EDGE_PAD = 8;
const GAP = 7;

/**
 * Lightweight global hover tooltip for any element carrying `data-q-tip`.
 * Measures its own box after mount and clamps strictly inside the viewport so tooltips
 * on edge/corner buttons never clip off screen.
 */
export function HoverTipLayer() {
  const [anchor, setAnchor] = useState<TipAnchor | null>(null);
  const tipRef = useRef<HTMLDivElement | null>(null);
  useTopLayer(tipRef, Boolean(anchor), 3);

  useEffect(() => {
    let timer: number | null = null;
    let activeTarget: HTMLElement | null = null;

    const clear = () => {
      if (timer !== null) {
        window.clearTimeout(timer);
        timer = null;
      }
      activeTarget = null;
      setAnchor(null);
    };

    const showFor = (el: HTMLElement) => {
      const text = el.dataset.qTip?.trim();
      if (!text) return;
      const rect = el.getBoundingClientRect();
      if (rect.width === 0 && rect.height === 0) return;
      setAnchor({ text, rect });
    };

    const onOver = (e: PointerEvent) => {
      if (e.pointerType === 'touch') return;
      const el = (e.target as HTMLElement | null)?.closest<HTMLElement>('[data-q-tip]') ?? null;
      if (el === activeTarget) return;
      clear();
      if (!el || !el.dataset.qTip) return;
      activeTarget = el;
      timer = window.setTimeout(() => showFor(el), SHOW_DELAY_MS);
    };

    const onOut = (e: PointerEvent) => {
      if (!activeTarget) return;
      const related = e.relatedTarget as Node | null;
      if (related && activeTarget.contains(related)) return;
      clear();
    };

    document.addEventListener('pointerover', onOver, true);
    document.addEventListener('pointerout', onOut, true);
    window.addEventListener('pointerdown', clear, true);
    window.addEventListener('scroll', clear, true);
    window.addEventListener('keydown', clear, true);
    window.addEventListener('blur', clear);
    return () => {
      clear();
      document.removeEventListener('pointerover', onOver, true);
      document.removeEventListener('pointerout', onOut, true);
      window.removeEventListener('pointerdown', clear, true);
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
    const { rect } = anchor;

    const idealLeft = rect.left + rect.width / 2 - w / 2;
    const left = Math.round(Math.max(EDGE_PAD, Math.min(vw - w - EDGE_PAD, idealLeft)));

    const fitsBelow = rect.bottom + GAP + h + EDGE_PAD <= vh;
    const idealTop = fitsBelow ? rect.bottom + GAP : rect.top - GAP - h;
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
