import { useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import { type SpotlightTarget, useStudioShallow } from '@/state/studioStore';
import { scrollElementIntoContainer, useTopLayer, useTrackedRect } from '@/ui';
import styles from './SpotlightLayer.module.css';

/**
 * Shared guidance beacon used by Command Palette (Ctrl+K) and Craft Inspector actions.
 * Promotes into the browser's Top Layer above dialogs so controls inside modals are highlighted cleanly.
 */
export function SpotlightLayer() {
  const { spotlight, clearSpotlight } = useStudioShallow((s) => ({
    spotlight: s.spotlight,
    clearSpotlight: s.clearSpotlight,
  }));
  const layerRef = useRef<HTMLDivElement | null>(null);
  // The spotlight whose target was already scrolled to and focused; each pulse does it once.
  const focusedFor = useRef<SpotlightTarget | null>(null);
  const box = useTrackedRect(
    spotlight?.selector ?? null,
    () => (spotlight ? document.querySelector(spotlight.selector) : null),
    {
      ignore: layerRef,
      onResolve: (el) => {
        if (focusedFor.current === spotlight) return;
        focusedFor.current = spotlight;
        // A sheet's bottom scroll cue can hide a control aligned to the nearest edge.
        const block = el.closest('[data-q-slot="sheet-toolbar"]') ? 'center' : 'nearest';
        scrollElementIntoContainer(el, { inline: 'center', block, behavior: 'auto' });
        // Highlight the whole group, but give keyboard focus to its selected option.
        const target = el.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]') ?? el;
        if (target instanceof HTMLElement) target.focus({ preventScroll: true });
      },
    },
  );
  const visible = Boolean(spotlight && box);
  useTopLayer(layerRef, visible, 2);

  useEffect(() => {
    if (!spotlight) return;
    const dismiss = () => clearSpotlight();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') dismiss();
    };
    window.addEventListener('pointerdown', dismiss, true);
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('pointerdown', dismiss, true);
      window.removeEventListener('keydown', onKey, true);
    };
  }, [spotlight, clearSpotlight]);

  if (!spotlight || !box || typeof document === 'undefined') return null;

  const labelBelow = box.top + box.height + 34 < window.innerHeight;
  return createPortal(
    <div ref={layerRef} className={styles.layer} data-testid="spotlight-beacon" aria-hidden="true">
      <div
        className={styles.beacon}
        style={{ top: box.top, left: box.left, width: box.width, height: box.height }}
      />
      {spotlight.label && (
        <span
          className={styles.tag}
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
