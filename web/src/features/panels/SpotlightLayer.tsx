import { useEffect, useRef, useState } from 'react';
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
  const [cue, setCue] = useState<{ hasFocusRing: boolean; labelFloor: number | null }>({
    hasFocusRing: false,
    labelFloor: null,
  });
  // The spotlight whose target was already scrolled to and focused; each pulse does it once.
  const focusedFor = useRef<SpotlightTarget | null>(null);
  const box = useTrackedRect(
    spotlight?.selector ?? null,
    () => {
      const field = spotlight ? document.querySelector(spotlight.selector) : null;
      // Include the unit and stepper, which share a single focus outline with the input.
      return field?.closest('[data-q-slot="number-input"]') ?? field;
    },
    {
      ignore: layerRef,
      onResolve: (el) => {
        if (focusedFor.current === spotlight) return;
        focusedFor.current = spotlight;
        // A sheet's bottom scroll cue can hide a control aligned to the nearest edge.
        const sheet = el.closest('[data-q-slot="sheet-toolbar"]');
        const block = sheet ? 'center' : 'nearest';
        scrollElementIntoContainer(el, { inline: 'center', block, behavior: 'auto' });
        const target = el.querySelector<HTMLElement>(
          '[role="radio"][aria-checked="true"], [data-q-slot="number-input"] input',
        ) ?? el;
        if (target instanceof HTMLElement) target.focus({ preventScroll: true });
        // Forms label their fields. The desktop ribbon abbreviates them, so put the full
        // label below the entire toolbar where it can't cover another command.
        const labelled = sheet || el.closest('[data-q-slot="options-dialog-body"]');
        const ribbon = el.closest('[data-q-slot="ribbon-toolbar"]');
        setCue({
          hasFocusRing: target.matches(':focus-visible'),
          labelFloor: labelled ? null : (ribbon?.getBoundingClientRect().bottom ?? 0),
        });
      },
    },
  );
  const visible = Boolean(spotlight && box);
  useTopLayer(layerRef, visible, 2);

  useEffect(() => {
    if (!spotlight) return;
    const dismiss = () => clearSpotlight();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' || e.key === 'Tab') dismiss();
    };
    window.addEventListener('pointerdown', dismiss, true);
    window.addEventListener('keydown', onKey, true);
    return () => {
      window.removeEventListener('pointerdown', dismiss, true);
      window.removeEventListener('keydown', onKey, true);
    };
  }, [spotlight, clearSpotlight]);

  if (!spotlight || !box || typeof document === 'undefined') return null;

  const labelTop = Math.max(box.top + box.height, cue.labelFloor ?? 0) + 8;
  const center = Math.round(box.left + box.width / 2);
  return createPortal(
    <div ref={layerRef} className={styles.layer} data-testid="spotlight-beacon" aria-hidden="true">
      <div
        className={styles.beacon}
        data-focused={cue.hasFocusRing ? '' : undefined}
        style={{ top: box.top, left: box.left, width: box.width, height: box.height }}
      />
      {cue.labelFloor !== null && spotlight.label && (
        <span
          className={styles.tag}
          style={{
            top: labelTop + 26 < window.innerHeight ? labelTop : Math.max(8, box.top - 28),
            transform: `translateX(clamp(12px, calc(${center}px - 50%), calc(100vw - 100% - 12px)))`,
          }}
        >
          {spotlight.label}
        </span>
      )}
    </div>,
    document.body,
  );
}
