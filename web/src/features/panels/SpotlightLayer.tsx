import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useStudio } from '@/state/studioStore';
import { scrollElementIntoContainer, useTopLayer } from '@/ui';
import styles from '@/components/studio.module.css';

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
  const { spotlight, clearSpotlight } = useStudio();
  const [box, setBox] = useState<RingBox | null>(null);
  const layerRef = useRef<HTMLDivElement | null>(null);
  const visible = Boolean(spotlight && box);
  useTopLayer(layerRef, visible, 2);

  useEffect(() => {
    if (!spotlight) return;
    let frame = 0;
    let focusedTarget = false;
    const tick = () => {
      const el = document.querySelector(spotlight.selector);
      if (el && !focusedTarget) {
        focusedTarget = true;
        scrollElementIntoContainer(el, { block: 'nearest' });
        if (el instanceof HTMLElement) {
          el.focus({ preventScroll: true });
        }
      }
      const r = el?.getBoundingClientRect();
      if (r && r.width > 0 && r.height > 0) {
        const next: RingBox = {
          top: Math.round(Math.max(2, r.top - PAD)),
          left: Math.round(Math.max(2, r.left - PAD)),
          width: Math.round(Math.min(window.innerWidth - 2, r.right + PAD) - Math.max(2, r.left - PAD)),
          height: Math.round(Math.min(window.innerHeight - 2, r.bottom + PAD) - Math.max(2, r.top - PAD)),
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
      frame = window.requestAnimationFrame(tick);
    };
    frame = window.requestAnimationFrame(tick);

    const dismiss = () => clearSpotlight();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') dismiss();
    };
    window.addEventListener('pointerdown', dismiss, true);
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.cancelAnimationFrame(frame);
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
