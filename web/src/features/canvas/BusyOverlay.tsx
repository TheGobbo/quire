import { useStudioSelector } from '@/state/studioStore';
import { BUSY_CARD_DELAY_MS, QBusyCard, useDelayedPending } from '@/ui';
import styles from '@/components/studio.module.css';

export function BusyOverlay() {
  const busyLabel = useStudioSelector((s) => s.busyLabel);
  const visible = useDelayedPending(busyLabel !== null, BUSY_CARD_DELAY_MS);
  if (!visible || !busyLabel) return null;
  return (
    <div className={styles.busyOverlay} data-testid="busy-overlay">
      <QBusyCard label={busyLabel} labelTestId="busy-label" timed />
    </div>
  );
}
