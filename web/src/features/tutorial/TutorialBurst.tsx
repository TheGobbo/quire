import { useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';
import { useTopLayer } from '@/ui';
import { confettiCeilingMs, runConfettiCanvas } from './confetti';
import { playConfettiSound } from './confettiSound';
import styles from './Tutorial.module.css';

/** Two bursts, one gap apart: a single burst ended the lesson too quietly. */
const FINISH_VOLLEYS = 2;

/**
 * The finish celebration: two confetti bursts over the whole window and the party horn. Both skip
 * themselves under reduced motion. It takes no clicks and calls `onDone` once the bursts end, or
 * after a ceiling when a background tab throttles animation frames.
 */
export function TutorialBurst({ onDone }: { onDone: () => void }) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  useTopLayer(canvasRef, true, 2);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    playConfettiSound();
    const cancel = runConfettiCanvas(canvas, { volleys: FINISH_VOLLEYS, onComplete: onDone });
    const ceiling = window.setTimeout(onDone, confettiCeilingMs(FINISH_VOLLEYS) + 300);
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
