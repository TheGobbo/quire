import { restoreFocusAfterClose } from '@/ui';

export function restoreEditOpener(opener: HTMLElement | null, panel: 'smart' | 'find' | null) {
  const button = panel === 'smart' ? 'ribbon-smart-typography' : 'ribbon-find-replace';
  restoreFocusAfterClose(
    opener,
    `[data-testid="${button}"]`,
    '[data-testid="ribbon-tab-manuscript"]',
    '[data-testid="view-mode-edit"]',
    '[data-testid="canvas-area"] button:not(:disabled)',
  );
}
