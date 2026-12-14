import { useCallback } from 'react';
import { type RibbonTabId, useStudioStoreApi } from '@/state/studioStore';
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
