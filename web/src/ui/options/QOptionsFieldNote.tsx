import { useLayoutEffect, useState, useSyncExternalStore } from 'react';
import { isUsableFocusTarget } from '../dialogFocus';
import { clipRectToScrollAncestors, scrollElementIntoContainer } from '../scroll';

/** A field behind another sheet or scrolled out of reach needs a notification. */
export function canShowFieldError(input: HTMLElement | null | undefined): boolean {
  if (!isUsableFocusTarget(input)) return false;
  const box = clipRectToScrollAncestors(input, input.getBoundingClientRect());
  if (!box) return false;
  return input.contains(document.elementFromPoint?.(box.left + box.width / 2, box.top + box.height / 2) ?? null);
}

/**
 * Whether a pointer press is under way, from its press until the click it ends has been
 * dispatched. A field note that appeared or went during a press would move the control under the
 * pointer, so the click would land on whatever slid there instead.
 */
export interface PressTracker {
  isPressing: () => boolean;
  subscribe: (onChange: () => void) => () => void;
  /** Removes the tracker's listeners and ends any hold. */
  dispose: () => void;
}

export interface PressTrackerOptions {
  /** Runs `run` after the click that follows a release (default: the next task). */
  defer?: (run: () => void) => void;
  /** Narrows which holding presses count (default: all). */
  startsHold?: (event: PointerEvent) => boolean;
}

/**
 * Only a press that ends in a click holds: the primary button of a mouse or pen, or a touch. A
 * secondary press opens a context menu that may swallow its release.
 */
export function isHoldingPress(event: Pick<PointerEvent, 'button' | 'isPrimary'>): boolean {
  return event.button === 0 && event.isPrimary !== false;
}

/**
 * Tracks presses on `target` (the window) in the capture phase. A hold always ends: after its
 * `pointerup` once `defer` runs, so the click that follows the release still meets the layout the
 * press started on; and at once on `pointercancel`, `contextmenu`, any key, the page hiding or the
 * window losing focus, none of which a click follows. A keyboard user never meets a hold.
 */
export function createPressTracker(
  target: Pick<EventTarget, 'addEventListener'>,
  { defer = (run) => setTimeout(run, 0), startsHold = () => true }: PressTrackerOptions = {},
): PressTracker {
  let pressing = false;
  let seq = 0;
  const listeners = new Set<() => void>();
  const controller = new AbortController();
  const on = { capture: true, signal: controller.signal };
  const set = (next: boolean) => {
    if (pressing === next) return;
    pressing = next;
    listeners.forEach((listener) => listener());
  };
  const end = () => {
    seq++;
    set(false);
  };
  target.addEventListener(
    'pointerdown',
    (event) => {
      const press = event as PointerEvent;
      if (!isHoldingPress(press) || !startsHold(press)) return;
      seq++;
      set(true);
    },
    on,
  );
  target.addEventListener(
    'pointerup',
    () => {
      if (!pressing) return;
      const release = ++seq;
      defer(() => {
        // A new press that started before the deferral ran keeps holding.
        if (release === seq) set(false);
      });
    },
    on,
  );
  for (const type of ['pointercancel', 'contextmenu', 'keydown', 'visibilitychange']) {
    target.addEventListener(type, end, on);
  }
  // The window's own blur; fields' blurs reach it only in the capture phase, with another target.
  target.addEventListener(
    'blur',
    (event) => {
      if (event.target === target) end();
    },
    on,
  );
  return {
    isPressing: () => pressing,
    subscribe: (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
    dispose: () => {
      controller.abort();
      end();
    },
  };
}

const NEVER_PRESSING: PressTracker = {
  isPressing: () => false,
  subscribe: () => () => {},
  dispose: () => {},
};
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
  // Reveal the reason on Enter or Tab without disturbing a later edit.
  useLayoutEffect(() => {
    if (!shown || !id) return;
    const note = document.getElementById(id);
    const field = note?.parentElement;
    const input = field?.querySelector<HTMLElement>('input,textarea');
    if (!note || !field || !canShowFieldError(input)) return;
    const active = document.activeElement;
    scrollElementIntoContainer(active === input ? field : note);
    if (active && active !== input && note.closest('[role="dialog"]')?.contains(active)) {
      scrollElementIntoContainer(active);
    }
  }, [id, shown]);
  if (!shown) return null;
  return (
    <span id={id} className={className} role="alert" data-testid={testId}>
      {shown}
    </span>
  );
}
