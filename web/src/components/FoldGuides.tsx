import styles from './studio.module.css';

interface FoldGuidesProps {
  /** Fractions from the left and top edges of the displayed sheet. */
  vertical: readonly number[];
  horizontal: readonly number[];
  testId: string;
}

export function FoldGuides({ vertical, horizontal, testId }: FoldGuidesProps) {
  return (
    <svg
      // Replay the guide motion only when the folds move or the overlay is switched on.
      key={`${vertical.join()}|${horizontal.join()}`}
      className={styles.foldGuides}
      data-testid={testId}
      aria-hidden="true"
    >
      {vertical.map((f) => (
        <line key={`v-${f}`} className={styles.npGuide} x1={`${f * 100}%`} x2={`${f * 100}%`} y2="100%" />
      ))}
      {horizontal.map((f) => (
        <line key={`h-${f}`} className={styles.npGuide} y1={`${f * 100}%`} y2={`${f * 100}%`} x2="100%" />
      ))}
    </svg>
  );
}
