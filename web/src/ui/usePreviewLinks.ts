import { type FocusEvent, type MouseEvent, type PointerEvent, useCallback, useEffect, useReducer, useRef } from 'react';
import { scrollElementIntoContainer } from './scroll';
import { matchesMedia } from './useMediaQuery';

/** Resolves the nearest `[data-link]` ancestor against a caller-owned allowlist of link keys. */
export function findPreviewLink<T extends string>(
  target: EventTarget | null,
  validLinks: readonly T[],
): T | null {
  const el = target instanceof Element ? target.closest('[data-link]') : null;
  const link = el?.getAttribute('data-link');
  return validLinks.find((l) => l === link) ?? null;
}

/** Attributes placed on a form field wrapper (and optionally marked as its click-focus target). */
export function previewLinkAttrs<T extends string>(link: T, target = false) {
  return {
    'data-link': link,
    'data-link-target': target ? '' : undefined,
  } as const;
}

/**
 * Checks whether `linked` matches either the primary `link` or any key in `extra`
 * (used for figure parts that carry `data-link-accent` secondary links).
 */
export function isPreviewLinkActive<T extends string>(
  linked: T | null,
  link: T,
  extra?: readonly T[],
): boolean {
  if (!linked) return false;
  if (linked === link) return true;
  return Boolean(extra?.includes(linked));
}

export interface UsePreviewLinksOptions<T extends string> {
  /**
   * Called whenever a control gains focus (keyboard focus, a click or tap on the control, or
   * clicking a figure part). Never called on pointer hover, so callers can switch views on focus
   * without hover flicker.
   */
  onFocusLink?: (link: T) => void;
  /**
   * Optional hook invoked right before `activateLink` locates `[data-link-target]` (e.g. to switch
   * tabs before scrolling to a control on another tab).
   */
  onBeforeActivate?: (link: T) => void;
}

/** Input that moved focus to a control: a mouse click, or anything else (keyboard, touch, pen, script). */
export type PreviewFocusInput = 'mouse' | 'other';

export interface PreviewLinkState<T extends string> {
  hoverLink: T | null;
  focusLink: T | null;
}

export type PreviewLinkEvent<T extends string> =
  | { type: 'hover'; link: T | null }
  | { type: 'focus'; link: T | null; input: PreviewFocusInput }
  | { type: 'blur' }
  | { type: 'activate'; link: T };

/**
 * Link state machine behind `usePreviewLinks`. A mouse-focused control keeps no `focusLink`
 * because the mouse already shows the link by hover; keyboard, touch, and figure activation keep
 * it until blur so the figure stays tied to the control being edited.
 */
export function previewLinkReducer<T extends string>(
  state: PreviewLinkState<T>,
  event: PreviewLinkEvent<T>,
): PreviewLinkState<T> {
  switch (event.type) {
    case 'hover':
      return state.hoverLink === event.link ? state : { ...state, hoverLink: event.link };
    case 'focus': {
      const focusLink = event.input === 'mouse' ? null : event.link;
      return state.focusLink === focusLink ? state : { ...state, focusLink };
    }
    case 'blur':
      return state.focusLink === null ? state : { ...state, focusLink: null };
    case 'activate':
      return state.focusLink === event.link ? state : { ...state, focusLink: event.link };
  }
}

/** The link the preview highlights: hover wins over focus. */
export function linkedPreviewLink<T extends string>(state: PreviewLinkState<T>): T | null {
  return state.hoverLink ?? state.focusLink;
}

/**
 * Bidirectional hover, focus, and click binding between a dialog's controls and its live preview
 * (`BO-W1` / `DA-10`):
 * - Hovering a control or preview part highlights the matching link (`hoverLink`).
 * - Focusing a control by keyboard, touch tap, or clicking a figure part keeps `focusLink`
 *   active. A mouse click on a control does not: the mouse already shows the link by hover, so
 *   the figure stops highlighting once the pointer leaves. Every focus notifies `onFocusLink` so
 *   view-switching follows focus without hover flicker.
 * - Clicking or tapping a preview part scrolls to and focuses the `[data-link-target]` field.
 */
export function usePreviewLinks<T extends string>(
  validLinks: readonly T[],
  controlsEl: HTMLElement | null,
  options?: UsePreviewLinksOptions<T>,
) {
  const [state, dispatch] = useReducer(
    previewLinkReducer<T>,
    { hoverLink: null, focusLink: null } as PreviewLinkState<T>,
  );
  const { hoverLink, focusLink } = state;
  const setHoverLink = useCallback((link: T | null) => dispatch({ type: 'hover', link }), []);
  const optionsRef = useRef(options);
  useEffect(() => {
    optionsRef.current = options;
  });
  // Input behind the next focus. Tracked on the window (capture) so Tab from outside the controls
  // and clicks on portaled menus count too.
  const focusInputRef = useRef<PreviewFocusInput>('other');
  useEffect(() => {
    const onPointerDown = (e: globalThis.PointerEvent) => {
      focusInputRef.current = e.pointerType === 'mouse' ? 'mouse' : 'other';
    };
    const onKeyDown = () => {
      focusInputRef.current = 'other';
    };
    window.addEventListener('pointerdown', onPointerDown, true);
    window.addEventListener('keydown', onKeyDown, true);
    return () => {
      window.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, []);
  const linked = linkedPreviewLink(state);

  const activateLink = (link: T) => {
    optionsRef.current?.onBeforeActivate?.(link);
    const field = controlsEl?.querySelector(`[data-link="${link}"][data-link-target]`);
    const control = [...(field?.querySelectorAll<HTMLElement>('input, button, [tabindex]') ?? [])].find(
      (el) => el.tabIndex >= 0 && !el.matches(':disabled') && el.getClientRects().length > 0,
    );
    if (!control) return;
    const reduce = matchesMedia('(prefers-reduced-motion: reduce)');
    const yOverflow = controlsEl ? window.getComputedStyle(controlsEl).overflowY : '';
    const container = yOverflow === 'auto' || yOverflow === 'scroll' ? controlsEl : undefined;
    scrollElementIntoContainer(control, {
      block: 'center',
      behavior: reduce ? 'auto' : 'smooth',
      container,
    });
    control.focus({ preventScroll: true, focusVisible: true } as FocusOptions);
    // Applied after `focus()` so it overrides the mouse-click focus event, and in case `control` was
    // already DOM-focused (so `onFocus` did not re-fire).
    dispatch({ type: 'activate', link });
    optionsRef.current?.onFocusLink?.(link);
  };

  const controlsHandlers = {
    onPointerOver: (e: PointerEvent) => setHoverLink(findPreviewLink(e.target, validLinks)),
    onPointerLeave: () => setHoverLink(null),
    onFocus: (e: FocusEvent) => {
      const next = findPreviewLink(e.target, validLinks);
      dispatch({ type: 'focus', link: next, input: focusInputRef.current });
      if (next) optionsRef.current?.onFocusLink?.(next);
    },
    onBlur: () => dispatch({ type: 'blur' }),
  };

  const stageHandlers = {
    onPointerOver: (e: PointerEvent) => setHoverLink(findPreviewLink(e.target, validLinks)),
    onPointerLeave: () => setHoverLink(null),
    onClick: (e: MouseEvent) => {
      const link = findPreviewLink(e.target, validLinks);
      if (link) activateLink(link);
    },
  };

  return {
    linked,
    hoverLink,
    focusLink,
    setHoverLink,
    linkAttrs: previewLinkAttrs<T>,
    activateLink,
    controlsHandlers,
    stageHandlers,
  };
}
