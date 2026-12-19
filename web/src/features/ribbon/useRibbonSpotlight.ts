import { useCallback } from 'react';
import { type RibbonTabId, useStudioStoreApi } from '@/state/studioStore';
import type { PrintCheckReturn } from '@/state/store/types';
import { isPhoneLayout } from '@/ui';

/** A tab selection alone leaves its controls unmounted on phones. */
export function useRibbonSpotlight() {
  const store = useStudioStoreApi();
  return useCallback(
    (tab: RibbonTabId, selector: string, label: string) => {
      const studio = store.getState();
      studio.setRibbonTab(tab);
      if (isPhoneLayout()) {
        // The full-screen inspector would cover the ribbon sheet.
        if (studio.inspectorOpen) studio.setInspectorOpen(false);
        studio.setRibbonSheetOpen(true);
      }
      studio.pulseSpotlight(selector, label);
    },
    [store],
  );
}

/** Pass the target on the first render so the dialog opens on its owning section. */
export function useImposeOptionsSpotlight() {
  const store = useStudioStoreApi();
  return useCallback(
    (selector: string, label: string, options?: PrintCheckReturn) => {
      const studio = store.getState();
      studio.setRibbonTab('impose');
      studio.setImposeOptionsOpen(true, options);
      studio.pulseSpotlight(selector, label);
    },
    [store],
  );
}

/** Opens the Signatures dialog on the setting or signature row the selector names. */
export function useSignaturesSpotlight() {
  const store = useStudioStoreApi();
  return useCallback(
    (selector: string, label: string) => {
      const studio = store.getState();
      studio.setRibbonTab('impose');
      studio.setSignaturesDialogOpen(true);
      studio.pulseSpotlight(selector, label);
    },
    [store],
  );
}

/**
 * Opens Page & Paper on the field the selector names. The dialog belongs to both the Typeset and
 * Impose tabs, so it stays on either one; from any other tab it goes to Typeset for a manuscript and
 * to Impose for a PDF, which cannot typeset. Without a target it opens the dialog alone.
 */
export function usePagePaperSpotlight() {
  const store = useStudioStoreApi();
  return useCallback(
    (target?: { selector: string; label: string }, options?: PrintCheckReturn) => {
      const studio = store.getState();
      if (studio.ribbonTab !== 'typeset' && studio.ribbonTab !== 'impose') {
        studio.setRibbonTab(studio.capabilities.can_typeset ? 'typeset' : 'impose');
      }
      studio.setPagePaperOpen(true, options);
      if (target) studio.pulseSpotlight(target.selector, target.label);
    },
    [store],
  );
}
