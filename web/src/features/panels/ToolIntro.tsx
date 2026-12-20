import { type ReactNode, useEffect, useRef, useState } from 'react';
import styles from './ToolIntro.module.css';

export type ToolIntroId = 'smart' | 'chapters' | 'inspector';

/** Remembers, per tool, that the learner has used it once. */
export function toolIntroKey(tool: ToolIntroId): string {
  return `quire.toolIntroUsed.${tool}`;
}

function readUsed(tool: ToolIntroId): boolean {
  try {
    return window.localStorage.getItem(toolIntroKey(tool)) === '1';
  } catch {
    return false;
  }
}

/**
 * One line under a tool panel's title that says what the tool is for, until the learner uses it.
 * It listens on its parent, the panel body: the first press on a control there, header and exit
 * buttons aside, is remembered. The line stays for the rest of this visit, so nothing moves under
 * the pointer, and is gone from the next opening. Without storage it shows every time.
 */
export function ToolIntro({ tool, children }: { tool: ToolIntroId; children: ReactNode }) {
  const ref = useRef<HTMLParagraphElement>(null);
  const [used] = useState(() => readUsed(tool));
  useEffect(() => {
    const panel = ref.current?.parentElement;
    if (!panel || used) return;
    const press = (event: Event) => {
      const control = event.target instanceof Element ? event.target.closest('button, input, select, [role="option"]') : null;
      if (!control || control.closest('[data-q-slot="pane-header"], [data-q-dialog-exit]')) return;
      try {
        window.localStorage.setItem(toolIntroKey(tool), '1');
      } catch {
        // Storage is unavailable: the line shows again next time.
      }
      panel.removeEventListener('click', press, true);
    };
    panel.addEventListener('click', press, true);
    return () => panel.removeEventListener('click', press, true);
  }, [tool, used]);
  if (used) return null;
  return (
    <p ref={ref} className={styles.intro} data-testid={`tool-intro-${tool}`}>
      {children}
    </p>
  );
}
