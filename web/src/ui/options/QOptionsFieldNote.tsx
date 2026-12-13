import { useState, useSyncExternalStore } from 'react';

/**
 * Whether a pointer press is under way, from its press until the click it ends has been
 * dispatched. A field note that appeared or went during a press would move the control under the
 * pointer, so the click would land on whatever slid there instead.
 */
export interface PressTracker {
  isPressing: () => boolean;
  subscribe: (onChange: () => void) => () => void;
}

/**
 * Tracks presses on `target` in the capture phase. A press ends after its `pointerup` (or
 * `pointercancel`, or the window losing focus) once `defer` runs, so the click that follows the
 * release still meets the layout the press started on.
 */
export function createPressTracker(
  target: Pick<EventTarget, 'addEventListener'>,
  defer: (run: () => void) => void = (run) => setTimeout(run, 0),
): PressTracker {
  let pressing = false;
  let releaseSeq = 0;
  const listeners = new Set<() => void>();
  const set = (next: boolean) => {
    if (pressing === next) return;
    pressing = next;
    listeners.forEach((listener) => listener());
  };
  target.addEventListener(
    'pointerdown',
    () => {
      releaseSeq++;
      set(true);
    },
    { capture: true },
  );
  const release = () => {
    if (!pressing) return;
    const seq = ++releaseSeq;
    defer(() => {
      // A new press that started before the deferral ran keeps holding.
      if (seq === releaseSeq) set(false);
    });
  };
  target.addEventListener('pointerup', release, { capture: true });
  target.addEventListener('pointercancel', release, { capture: true });
  // The window's own blur (a release outside it); fields' blurs do not bubble here.
  target.addEventListener('blur', (event) => {
    if (event.target === target) release();
  });
  return {
    isPressing: () => pressing,
    subscribe: (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
  };
}

const NEVER_PRESSING: PressTracker = { isPressing: () => false, subscribe: () => () => {} };
let pagePresses: PressTracker | null = null;

function pressesOnPage(): PressTracker {
  if (typeof window === 'undefined') return NEVER_PRESSING;
  pagePresses ??= createPressTracker(window);
  return pagePresses;
}

const notPressingOnServer = () => false;

/**
 * Returns `value`, except that a change made while a pointer is pressed shows only once the press
 * is over. `key` names the value's content (equal keys mean nothing changed).
 */
export function useHeldDuringPress<T>(value: T, key: string, tracker?: PressTracker): T {
  const presses = tracker ?? pressesOnPage();
  const pressing = useSyncExternalStore(presses.subscribe, presses.isPressing, notPressingOnServer);
  const [held, setHeld] = useState({ key, value });
  if (!pressing && held.key !== key) setHeld({ key, value });
  return pressing ? held.value : value;
}

export interface QFieldNoteProps {
  /** The reason the field refused its entry, or null while it holds none. */
  text: string | null | undefined;
  className?: string;
  id?: string;
  testId?: string;
}

/**
 * A field's error note. It opens and closes between presses, never during one, so a click that
 * left the field lands on the control the pointer pressed.
 */
export function QFieldNote({ text, className, id, testId }: QFieldNoteProps) {
  const shown = useHeldDuringPress(text || null, text || '');
  if (!shown) return null;
  return (
    <span id={id} className={className} role="alert" data-testid={testId}>
      {shown}
    </span>
  );
}
