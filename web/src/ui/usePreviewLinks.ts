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
 * Bidirectional hover, focus, and click binding between a dialog's controls and its live preview:
 * hovering a control or preview part highlights the matching link; keyboard focus highlights it
 * without sticking after pointer clicks; clicking a preview part scrolls to and focuses the
 * `[data-link-target]` field that controls it.
 */
export function usePreviewLinks<T extends string>(
  validLinks: readonly T[],
  controlsEl: HTMLElement | null,
) {
  const [hoverLink, setHoverLink] = useState<T | null>(null);
  const [focusLink, setFocusLink] = useState<T | null>(null);
  const modalityRef = useRef<'keyboard' | 'pointer'>('keyboard');
  const linked = hoverLink ?? focusLink;

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Tab' || e.key.startsWith('Arrow')) {
        modalityRef.current = 'keyboard';
      }
    };
    const onPointerDown = () => {
      modalityRef.current = 'pointer';
    };
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('pointerdown', onPointerDown, true);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('pointerdown', onPointerDown, true);
    };
  }, []);

  const activateLink = (link: T) => {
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
    modalityRef.current = 'keyboard';
    control.focus({ preventScroll: true, focusVisible: true } as FocusOptions);
    // Explicitly apply focusLink in case `control` was already DOM-focused (so `onFocus` did not re-fire).
    setFocusLink(link);
  };

  const controlsHandlers = {
    onPointerDown: () => {
      modalityRef.current = 'pointer';
      setFocusLink(null);
    },
    onPointerOver: (e: PointerEvent) => setHoverLink(findPreviewLink(e.target, validLinks)),
    onPointerLeave: () => setHoverLink(null),
    onFocus: (e: FocusEvent) => {
      setFocusLink(
        modalityRef.current === 'keyboard' ? findPreviewLink(e.target, validLinks) : null,
      );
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
    setHoverLink,
    linkAttrs: previewLinkAttrs<T>,
    activateLink,
    controlsHandlers,
    stageHandlers,
  };
}
