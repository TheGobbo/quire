import { useEffect, useState, type ReactNode } from 'react';
import { BookOpen } from './icons';
import styles from './overlays.module.css';

/** Keep short operations from flashing a card across the work area. */
export const BUSY_CARD_DELAY_MS = 220;

function ElapsedTime() {
  const [elapsed, setElapsed] = useState(0);
  useEffect(() => {
    const start = Date.now();
    const tick = window.setInterval(() => setElapsed(Math.floor((Date.now() - start) / 1000)), 1000);
    return () => window.clearInterval(tick);
  }, []);
  if (elapsed < 2) return null;
  return (
    <span className={styles.busyElapsed} aria-hidden="true">
      {Math.floor(elapsed / 60)}:{String(elapsed % 60).padStart(2, '0')}
    </span>
  );
}

interface QBusyCardProps {
  label: string;
  labelTestId?: string;
  /** Show elapsed time when the engine has no progress measurement. */
  timed?: boolean;
  children?: ReactNode;
}

export function QBusyCard({ label, labelTestId, timed, children }: QBusyCardProps) {
  const title = label.replace(/(?:…|\.{3})$/, '');
  return (
    <div
      className={styles.busyCard}
      data-q-slot="busy-card"
      data-timed={timed || undefined}
      role="status"
      aria-label={label}
    >
      <span className={styles.busyMark} aria-hidden="true">
        <BookOpen />
      </span>
      <div className={styles.busyBody}>
        <p className={styles.busyTitle}>
          <span data-testid={labelTestId}>{title}</span>
          {title !== label && (
            <span className={styles.loadingDots} aria-hidden="true">
              <span className={styles.loadingDot}>.</span>
              <span className={styles.loadingDot}>.</span>
              <span className={styles.loadingDot}>.</span>
            </span>
          )}
          {timed && <ElapsedTime />}
        </p>
        {children}
      </div>
    </div>
  );
}
