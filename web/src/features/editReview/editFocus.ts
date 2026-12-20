import { restoreFocusAfterClose } from '@/ui';

/** Returns focus after a proofing tool closes: the opener, else the tool's ribbon button. */
export function restoreEditOpener(opener: HTMLElement | null, ribbonTestId: string) {
  restoreFocusAfterClose(
    opener,
    `[data-testid="${ribbonTestId}"]`,
    '[data-testid="ribbon-tab-manuscript"]',
    '[data-testid="view-mode-edit"]',
    '[data-testid="canvas-area"] button:not(:disabled)',
  );
}
