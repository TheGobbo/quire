import { type FocusEvent, type MouseEvent, type PointerEvent, useEffect, useRef, useState } from 'react';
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
   * Called whenever a control gains focus (keyboard focus, touch tap, or clicking a figure part).
   * Never called on pointer hover, so callers can switch views on focus without hover flicker.
   */
  onFocusLink?: (link: T) => void;
  /**
   * Optional hook invoked right before `activateLink` locates `[data-link-target]` (e.g. to switch
   * tabs before scrolling to a control on another tab).
   */
  onBeforeActivate?: (link: T) => void;
}

/**
 * Bidirectional hover, focus, and click binding between a dialog's controls and its live preview
 * (`BO-W1` / `DA-10`):
 * - Hovering a control or preview part highlights the matching link (`hoverLink`).
 * - Focusing a control (keyboard Tab, touch tap, or clicking a figure part) keeps `focusLink`
 *   active and notifies `onFocusLink` so view-switching follows focus without hover flicker.
 * - Clicking or tapping a preview part scrolls to and focuses the `[data-link-target]` field.
 */
export function usePreviewLinks<T extends string>(
  validLinks: readonly T[],
  controlsEl: HTMLElement | null,
  options?: UsePreviewLinksOptions<T>,
) {
  const [hoverLink, setHoverLink] = useState<T | null>(null);
  const [focusLink, setFocusLink] = useState<T | null>(null);
  const optionsRef = useRef(options);
  useEffect(() => {
    optionsRef.current = options;
  });
  const linked = hoverLink ?? focusLink;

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
    // Explicitly apply focusLink in case `control` was already DOM-focused (so `onFocus` did not re-fire).
    setFocusLink(link);
    optionsRef.current?.onFocusLink?.(link);
  };

  const controlsHandlers = {
    onPointerDown: () => {},
    onPointerOver: (e: PointerEvent) => setHoverLink(findPreviewLink(e.target, validLinks)),
    onPointerLeave: () => setHoverLink(null),
    onFocus: (e: FocusEvent) => {
      const next = findPreviewLink(e.target, validLinks);
      setFocusLink(next);
      if (next) optionsRef.current?.onFocusLink?.(next);
    },
    onBlur: () => setFocusLink(null),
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
