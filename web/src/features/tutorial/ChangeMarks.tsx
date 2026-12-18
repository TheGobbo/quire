import { createContext, useContext } from 'react';
import type { ChangeCue } from './steps';
import styles from './ChangeMarks.module.css';

const NONE: readonly ChangeCue[] = [];

/**
 * The tutorial's shown change cues. Outside a running tutorial it holds one constant empty list,
 * so the canvas pages that read it never render for it.
 */
export const ChangeCuesContext = createContext<readonly ChangeCue[]>(NONE);

/**
 * Marks each change cue printed on this page. The canvas mounts it as a page overlay, which
 * appears only once the page is painted, so a mark never sits on a blank or stale page.
 */
export function ChangeMarks({ page }: { page: number }) {
  const cues = useContext(ChangeCuesContext);
  if (!cues.length) return null;
  return cues.map((cue) => {
    if (!('page' in cue.anchor) || cue.anchor.page !== page) return null;
    const { bounds } = cue.anchor;
    return (
      <span
        key={cue.key}
        className={styles.changeMark}
        data-change-cue={cue.key}
        data-change-kind={cue.kind}
        data-change-mode={cue.mode}
        aria-hidden="true"
        style={bounds ? {
          left: `${bounds.left * 100}%`,
          top: `${bounds.top * 100}%`,
          width: `${bounds.width * 100}%`,
          height: `${bounds.height * 100}%`,
        } : { inset: 0 }}
      />
    );
  });
}
