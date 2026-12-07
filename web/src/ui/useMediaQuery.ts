import { useEffect, useState } from 'react';

/** Portrait phone workspace rule (keeps short landscape <=500px on side docks). */
export const PHONE_LAYOUT_MEDIA_QUERY = '(max-width: 640px) and (min-height: 501px)';
/** Touch / coarse-pointer input rule (landscape phones and touch tablets). */
export const COARSE_POINTER_MEDIA_QUERY = '(pointer: coarse)';

export function matchesMedia(query: string): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(query).matches;
}

/** Synchronous check for portrait phone workspace layout. */
export function isPhoneLayout(): boolean {
  return matchesMedia(PHONE_LAYOUT_MEDIA_QUERY);
}

/** Synchronous check for coarse touch pointers (phones and tablets). */
export function isCoarsePointer(): boolean {
  return matchesMedia(COARSE_POINTER_MEDIA_QUERY);
}

/** Subscribes to a CSS media query safely across browser and test environments. */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() => matchesMedia(query));

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mql = window.matchMedia(query);
    const onChange = () => setMatches(mql.matches);
    onChange();
    mql.addEventListener('change', onChange);
    return () => mql.removeEventListener('change', onChange);
  }, [query]);

  return matches;
}

/**
 * Portrait phone workspace switch (`(max-width: 640px) and (min-height: 501px)`).
 * Short landscape viewports (height <= 500px, e.g. 844x390) keep desktop side docks.
 */
export function usePhoneLayout(): boolean {
  return useMediaQuery(PHONE_LAYOUT_MEDIA_QUERY);
}

/** Subscribes to coarse touch pointer devices (phones in any orientation and touch tablets). */
export function useCoarsePointer(): boolean {
  return useMediaQuery(COARSE_POINTER_MEDIA_QUERY);
}
