import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTopLayer } from '@/ui';
import { DEFAULT_CONFETTI_MAX_DURATION_MS, runConfettiCanvas } from './confetti';
import { playConfettiSound } from './confettiSound';
import styles from './Tutorial.module.css';

/**
 * The finish celebration: one confetti burst over the whole window and the party horn. Both skip
 * themselves under reduced motion. It takes no clicks and calls `onDone` once the burst ends, or
 * after a ceiling when a background tab throttles animation frames.
 */
export function TutorialBurst({ onDone }: { onDone: () => void }) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  // Candidate hook for the open `tutorial-finish` decision: B and C add a second volley.
  const [encore] = useState(() =>
    import.meta.env.DEV && document.documentElement.getAttribute('data-polish-tutorial-finish') !== null);
  const encoreRef = useRef<HTMLCanvasElement | null>(null);
  useTopLayer(canvasRef, true, 2);
  useTopLayer(encoreRef, encore, 2);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    playConfettiSound();
    let bursts = encore ? 2 : 1;
    const burstDone = () => {
      bursts -= 1;
      if (bursts === 0) onDone();
    };
    const cancel = runConfettiCanvas(canvas, { onComplete: burstDone });
    let cancelEncore = () => {};
    const second = window.setTimeout(() => {
      if (encore && encoreRef.current) cancelEncore = runConfettiCanvas(encoreRef.current, { onComplete: burstDone });
    }, ENCORE_DELAY_MS);
    const ceiling = window.setTimeout(onDone, DEFAULT_CONFETTI_MAX_DURATION_MS + 300 + (encore ? ENCORE_DELAY_MS : 0));
    return () => {
      window.clearTimeout(ceiling);
      window.clearTimeout(second);
      cancel();
      cancelEncore();
    };
  }, [onDone, encore]);
  return createPortal(
    <>
      <canvas
        ref={canvasRef}
        className={styles.burst}
        data-testid="tutorial-finish-burst"
        aria-hidden="true"
      />
      {encore && <canvas ref={encoreRef} className={styles.burst} aria-hidden="true" />}
    </>,
    document.body,
  );
}

const ENCORE_DELAY_MS = 450;
