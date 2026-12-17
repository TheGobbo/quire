import { useEffect, useRef, useState } from 'react';

/**
 * Candidate for the open `tool-intro` decision on the dev polish board. Delete it with the topic.
 * A hidden line under a tool panel's title that the topic's styles fill in and show while
 * `data-polish-tool-intro` asks for it: `b` always, `c` until the first press on a control in the
 * panel. That press is remembered; the line stays for the rest of this visit and is gone from the
 * next one, so nothing moves under the pointer.
 */
export function ToolIntroCandidate({ tool }: { tool: 'smart' | 'inspector' }) {
  const ref = useRef<HTMLParagraphElement>(null);
  const key = `quire.toolIntroUsed.${tool}`;
  const [used] = useState(() => {
    try {
      return window.localStorage.getItem(key) === '1';
    } catch {
      return false;
    }
  });
  useEffect(() => {
    const panel = ref.current?.parentElement;
    if (!panel || used) return;
    const press = (event: Event) => {
      const control = event.target instanceof Element ? event.target.closest('button, input, select, [role="option"]') : null;
      if (!control || control.closest('[data-q-slot="pane-header"], [data-q-dialog-exit]')) return;
      try {
        window.localStorage.setItem(key, '1');
      } catch {
        // Storage may be unavailable; the line then shows again next time.
      }
    };
    panel.addEventListener('click', press, true);
    return () => panel.removeEventListener('click', press, true);
  }, [key, used]);
  return <p ref={ref} hidden data-tool-intro={tool} data-used={used ? '' : undefined} />;
}
