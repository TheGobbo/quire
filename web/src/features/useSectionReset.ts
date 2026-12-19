import { useCallback, useRef } from 'react';
import type { SettingResetFields } from '@/client/types';
import { useStudioSelector, useStudioStoreApi } from '@/state/studioStore';
import { type BlurCommitField, flushFocusedNumberInput, type OptionsSectionReset } from '@/ui';

export interface SectionResetOptions {
  /**
   * The section's text fields. A draft keeps the section off its defaults; the reset discards it
   * only once core confirmed the reset, and keeps it when the reset fails.
   */
  drafts?: readonly BlurCommitField[];
  /** Runs before the reset is sent, such as marking a pending Close as superseded. */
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
      const drafts = options.drafts ?? [];
      // The drafts belong to the book and volume open when they are held.
      const { projectGen, activeVolumeId } = store.getState();
      const moved = () => {
        const now = store.getState();
        return now.projectGen !== projectGen || now.activeVolumeId !== activeVolumeId;
      };
      // A blur during the reset must not write a draft over it.
      const releases = drafts.map((field) => field.hold());
      let confirmed = false;
      try {
        // A size still being typed is saved first: some browsers keep focus in the field when a
        // button is pressed, and its later blur would write the typed value over the reset.
        flushFocusedNumberInput(document.activeElement?.closest('[role="dialog"]') ?? null);
        options.onBeforeReset?.();
        if (!(await store.getState().resetSettings(fields)) || moved()) return;
        confirmed = true;
        options.onAfterReset?.();
      } finally {
        // Core confirmed the reset: the section's drafts go with it. Otherwise they stay, unless
        // another book or volume opened meanwhile: a held blur or Close would write them there.
        const discard = confirmed || moved();
        for (const release of releases) release(discard);
        pending.current = false;
      }
    },
    [store],
  );

  return (fields, options = {}) => {
    const changed =
      (fields.typography ?? []).some((key) => nonDefault?.typography.includes(key)) ||
      (fields.imposition ?? []).some((key) => nonDefault?.imposition.includes(key));
    const drafted = (options.drafts ?? []).some((field) => field.draft !== null);
    return {
      atDefaults: !changed && !drafted,
      onReset: () => run(fields, options),
    };
  };
}
