import { useEffect, useEffectEvent } from 'react';

/** Ask the browser to confirm reload/close while a local draft or write could be lost. */
export function useBeforeUnloadGuard(active: boolean, hasChanges: () => boolean) {
  const check = useEffectEvent(hasChanges);
  useEffect(() => {
    if (!active) return;
    const guard = (event: BeforeUnloadEvent) => {
      if (!check()) return;
      event.preventDefault();
      event.returnValue = '';
    };
    window.addEventListener('beforeunload', guard);
    return () => window.removeEventListener('beforeunload', guard);
  }, [active]);
}
