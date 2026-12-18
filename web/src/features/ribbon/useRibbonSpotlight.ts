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

/** Opens Page & Paper on the field the selector names. */
export function usePagePaperSpotlight() {
  const store = useStudioStoreApi();
  return useCallback(
    (selector: string, label: string) => {
      const studio = store.getState();
      studio.setRibbonTab('typeset');
      studio.setPagePaperOpen(true);
      studio.pulseSpotlight(selector, label);
    },
    [store],
  );
}
