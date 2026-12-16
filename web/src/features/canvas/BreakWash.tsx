import { useStudioSelector } from '@/state/studioStore';
import styles from './SpreadView.module.css';

/** Soft wash over each widow and orphan printed on this page, at the extent the engine measured. */
export function BreakWash({ page }: { page: number }) {
  const cue = useStudioSelector((s) => s.breakCue);
  if (!cue) return null;
  return cue.diagnostics.widows_and_orphans.map(({ page: printed, kind, bounds }, index) =>
    printed === page && bounds && (
      <span
        key={`${cue.token}-${index}`}
        className={styles.breakWash}
        data-break-wash={kind}
        aria-hidden="true"
        style={{
          left: `${bounds.left * 100}%`,
          top: `${bounds.top * 100}%`,
          width: `${bounds.width * 100}%`,
          height: `${bounds.height * 100}%`,
        }}
      />
    ));
}
