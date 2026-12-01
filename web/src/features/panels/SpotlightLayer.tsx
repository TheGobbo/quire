import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useStudioShallow } from '@/state/studioStore';
import { clipRectToScrollAncestors, scrollElementIntoContainer, useTopLayer } from '@/ui';
import styles from './GuidedTour.module.css';

interface RingBox {
  top: number;
  left: number;
  width: number;
  height: number;
}

const PAD = 4;

/**
 * Shared guidance beacon used by Command Palette (Ctrl+K) and Craft Inspector actions.
 * Promotes into the browser's Top Layer above dialogs so controls inside modals are highlighted cleanly.
 */
export function SpotlightLayer() {
  const { spotlight, clearSpotlight } = useStudioShallow((s) => ({
    spotlight: s.spotlight,
    clearSpotlight: s.clearSpotlight,
  }));
  const [box, setBox] = useState<RingBox | null>(null);
  const layerRef = useRef<HTMLDivElement | null>(null);
  const visible = Boolean(spotlight && box);
  useTopLayer(layerRef, visible, 2);

  useEffect(() => {
    if (!spotlight) return;
    let frame = 0;
    let focusedTarget = false;
    let observedTarget: Element | null = null;
    const targetResizeObserver = new ResizeObserver(() => schedule());

    const measure = () => {
      frame = 0;
      const el = document.querySelector(spotlight.selector);
      if (el !== observedTarget) {
        if (observedTarget) targetResizeObserver.unobserve(observedTarget);
        if (el) targetResizeObserver.observe(el);
        observedTarget = el;
      }
      if (el && !focusedTarget) {
        focusedTarget = true;
        scrollElementIntoContainer(el, { inline: 'center', block: 'nearest', behavior: 'auto' });
        if (el instanceof HTMLElement) {
          el.focus({ preventScroll: true });
        }
      }
      const rawRect = el?.getBoundingClientRect();
      const r =
        el && rawRect && rawRect.width > 0 && rawRect.height > 0
          ? clipRectToScrollAncestors(el, rawRect)
          : null;
      if (r && r.width > 0 && r.height > 0) {
        const left = Math.max(2, r.left - PAD);
        const top = Math.max(2, r.top - PAD);
        const next: RingBox = {
          top: Math.round(top),
          left: Math.round(left),
          width: Math.round(Math.min(window.innerWidth - 2, r.right + PAD) - left),
          height: Math.round(Math.min(window.innerHeight - 2, r.bottom + PAD) - top),
        };
        setBox((prev) =>
          prev &&
          prev.top === next.top &&
          prev.left === next.left &&
          prev.width === next.width &&
          prev.height === next.height
            ? prev
            : next,
        );
      } else {
        setBox(null);
      }
    };

    const schedule = () => {
      if (frame !== 0) return;
      frame = window.requestAnimationFrame(measure);
    };

    const bodyResizeObserver = new ResizeObserver(() => schedule());
    bodyResizeObserver.observe(document.body);

    const mutationObserver = new MutationObserver((records) => {
      const layer = layerRef.current;
      for (const rec of records) {
        if (layer && (rec.target === layer || layer.contains(rec.target))) continue;
        schedule();
        return;
      }
    });
    mutationObserver.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: ['open', 'hidden', 'style', 'class', 'data-state'],
    });

    const dismiss = () => clearSpotlight();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') dismiss();
    };
    window.addEventListener('resize', schedule);
    window.addEventListener('scroll', schedule, true);
    document.addEventListener('transitionend', schedule, true);
    document.addEventListener('transitioncancel', schedule, true);
    document.addEventListener('animationend', schedule, true);
    window.addEventListener('pointerdown', dismiss, true);
    window.addEventListener('keydown', onKey, true);
    schedule();

    return () => {
      if (frame !== 0) window.cancelAnimationFrame(frame);
      bodyResizeObserver.disconnect();
      targetResizeObserver.disconnect();
      mutationObserver.disconnect();
      window.removeEventListener('resize', schedule);
      window.removeEventListener('scroll', schedule, true);
      document.removeEventListener('transitionend', schedule, true);
      document.removeEventListener('transitioncancel', schedule, true);
      document.removeEventListener('animationend', schedule, true);
      window.removeEventListener('pointerdown', dismiss, true);
      window.removeEventListener('keydown', onKey, true);
    };
  }, [spotlight, clearSpotlight]);

  if (!spotlight || !box || typeof document === 'undefined') return null;

  const labelBelow = box.top + box.height + 34 < window.innerHeight;
  return createPortal(
    <div ref={layerRef} className={styles.spotlightLayer} data-testid="spotlight-beacon" aria-hidden="true">
      <div
        className={styles.tourBeacon}
        style={{ top: box.top, left: box.left, width: box.width, height: box.height }}
      />
      {spotlight.label && (
        <span
          className={styles.spotlightTag}
          style={{
            top: labelBelow ? box.top + box.height + 8 : Math.max(8, box.top - 28),
            left: Math.round(
              Math.max(12, Math.min(window.innerWidth - 220, box.left + box.width / 2 - 90)),
            ),
          }}
        >
          {spotlight.label}
        </span>
      )}
    </div>,
    document.body,
  );
}
