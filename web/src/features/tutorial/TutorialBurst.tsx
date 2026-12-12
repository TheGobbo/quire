import { useEffect, useRef } from 'react';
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
  useTopLayer(canvasRef, true, 2);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    playConfettiSound();
    const cancel = runConfettiCanvas(canvas, { onComplete: onDone });
    const ceiling = window.setTimeout(onDone, DEFAULT_CONFETTI_MAX_DURATION_MS + 300);
    return () => {
      window.clearTimeout(ceiling);
      cancel();
    };
  }, [onDone]);
  return createPortal(
    <canvas
      ref={canvasRef}
      className={styles.burst}
      data-testid="tutorial-finish-burst"
      aria-hidden="true"
    />,
    document.body,
  );
}
