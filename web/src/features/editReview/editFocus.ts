/** Give a closing review or Quick Find one frame to unmount, respecting any new focus. */
export function restoreEditOpener(opener: HTMLElement | null, panel: 'smart' | 'find' | null) {
  const previous = document.activeElement;
  window.requestAnimationFrame(() => {
    if (document.activeElement !== document.body && document.activeElement !== previous) return;
    const button = panel === 'smart' ? 'ribbon-smart-typography' : 'ribbon-find-replace';
    const candidates = [
      opener,
      document.querySelector<HTMLElement>(`[data-testid="${button}"]`),
      document.querySelector<HTMLElement>('[data-testid="ribbon-tab-edit"]'),
      document.querySelector<HTMLElement>('[data-testid="view-mode-edit"]'),
      document.querySelector<HTMLElement>('[data-testid="canvas-area"] button:not(:disabled)'),
    ];
    candidates.find((el) => el?.isConnected && el.getClientRects().length && !el.closest('[inert]'))?.focus();
  });
}
