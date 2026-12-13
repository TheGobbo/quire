let phoneKeyBarHostEl: HTMLElement | null = null;
const phoneKeyBarHostListeners = new Set<() => void>();

/** Ref callback registered on App's `#q-phone-keybar-host` slot so TextEditView portals synchronously. */
export function setPhoneKeyBarHostEl(el: HTMLElement | null): void {
  if (phoneKeyBarHostEl === el) return;
  phoneKeyBarHostEl = el;
  for (const listener of phoneKeyBarHostListeners) listener();
}

export function subscribePhoneKeyBarHost(listener: () => void): () => void {
  phoneKeyBarHostListeners.add(listener);
  return () => {
    phoneKeyBarHostListeners.delete(listener);
  };
}

export function getPhoneKeyBarHostSnapshot(): HTMLElement | null {
  return phoneKeyBarHostEl;
}
