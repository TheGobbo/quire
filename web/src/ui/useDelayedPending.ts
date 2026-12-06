import { useEffect, useState } from 'react';

/** Shared delay before a stage corner spinner appears (DA-10, D9/D13). */
export const PREVIEW_SPINNER_DELAY_MS = 400;

/**
 * Returns true only after `pending` has remained true for at least `delayMs`.
 * Resets immediately when `pending` turns false so fast replies never flicker.
 */
export function useDelayedPending(
  pending: boolean,
  delayMs: number = PREVIEW_SPINNER_DELAY_MS,
): boolean {
  const [ready, setReady] = useState(false);

  useEffect(() => {
    if (!pending) return;
    const timer = window.setTimeout(() => setReady(true), delayMs);
    return () => {
      window.clearTimeout(timer);
      setReady(false);
    };
  }, [pending, delayMs]);

  return pending && ready;
}
