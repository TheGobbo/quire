import { useEffect, useRef, useState } from 'react';
import { useStudioSelector } from '@/state/studioStore';
import { BookOpen } from '@/ui/icons';
import styles from '@/components/studio.module.css';

/** Delay before the canvas card appears, so quick operations never flash it. */
const SHOW_AFTER_MS = 220;

/** Calm canvas-level busy card for slow operations (import, compile, impose, split…). */
export function BusyOverlay() {
  const busyLabel = useStudioSelector((s) => s.busyLabel);
  const isBusy = busyLabel !== null;
  const [armed, setArmed] = useState(false);
  const [elapsed, setElapsed] = useState(0);
  const startedAt = useRef(0);

  useEffect(() => {
    const id = window.setTimeout(() => setArmed(isBusy), isBusy ? SHOW_AFTER_MS : 0);
    return () => window.clearTimeout(id);
  }, [isBusy]);

  // Elapsed-time readout: the engine reports no progress, so show honest wall-clock time.
  useEffect(() => {
    if (!isBusy) return;
    startedAt.current = Date.now();
    const reset = window.setTimeout(() => setElapsed(0), 0);
    const tick = window.setInterval(
      () => setElapsed(Math.floor((Date.now() - startedAt.current) / 1000)),
      1000,
    );
    return () => {
      window.clearTimeout(reset);
      window.clearInterval(tick);
    };
  }, [isBusy]);

  if (!isBusy || !armed) return null;
  return (
    <div className={styles.busyOverlay} data-testid="busy-overlay">
      <div className={styles.busyCard} role="status" aria-live="polite">
        <span className={styles.busyMark} aria-hidden="true">
          <BookOpen />
        </span>
        <div>
          <p className={styles.busyTitle}>
            <span data-testid="busy-label">{busyLabel}</span>
            {elapsed >= 2 && (
              <span className={styles.busyElapsed}>
                {Math.floor(elapsed / 60)}:{String(elapsed % 60).padStart(2, '0')}
              </span>
            )}
          </p>
        </div>
      </div>
    </div>
  );
}
