import { useCallback, useRef } from 'react';
import type { SettingResetFields } from '@/client/types';
import { useStudioSelector, useStudioStoreApi } from '@/state/studioStore';
import { flushFocusedNumberInput, type OptionsSectionReset } from '@/ui';

export interface SectionResetOptions {
  /** The section holds text drafts, which its reset discards, so it is not at its defaults. */
  hasDrafts?: boolean;
  /** Drops this section's drafts before the reset reaches the book. */
  onBeforeReset?: () => void;
  /** Clears what the section keeps outside the book, such as a custom size picker. */
  onAfterReset?: () => void;
}

/**
 * Builds the footer reset for each section of an options dialog. Core says which settings
 * differ from the book's defaults and puts them back, so a section only names its fields.
 * One reset runs at a time across the dialog.
 */
export function useSectionReset(): (
  fields: SettingResetFields,
  options?: SectionResetOptions,
) => OptionsSectionReset {
  const store = useStudioStoreApi();
  const nonDefault = useStudioSelector((state) => state.volumeSettings?.non_default);
  const pending = useRef(false);

  const run = useCallback(
    async (fields: SettingResetFields, options: SectionResetOptions) => {
      if (pending.current) return;
      pending.current = true;
      try {
        // A size still being typed is saved first: some browsers keep focus in the field when a
        // button is pressed, and its later blur would write the typed value over the reset.
        flushFocusedNumberInput(document.activeElement?.closest('[role="dialog"]') ?? null);
        options.onBeforeReset?.();
        const { projectGen, activeVolumeId } = store.getState();
        if (!(await store.getState().resetSettings(fields))) return;
        const now = store.getState();
        if (now.projectGen === projectGen && now.activeVolumeId === activeVolumeId) {
          options.onAfterReset?.();
        }
      } finally {
        pending.current = false;
      }
    },
    [store],
  );

  return (fields, options = {}) => {
    const changed =
      (fields.typography ?? []).some((key) => nonDefault?.typography.includes(key)) ||
      (fields.imposition ?? []).some((key) => nonDefault?.imposition.includes(key));
    return {
      atDefaults: !changed && !options.hasDrafts,
      onReset: () => run(fields, options),
    };
  };
}
