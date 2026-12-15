import { useCallback, useEffect, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type { ImageDiagnostic, ImageSpecPatch } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioStoreApi } from '@/state/studioStore';
import { occurrenceCaptionPatch } from './illustrationsModel';

/** Draft key for an image used once (multi-use images key drafts by `occurrence_key`). */
export const SINGLE_CAPTION_KEY = '__single__';

export interface IllustrationCaptions {
  drafts: Record<string, string>;
  errors: Record<string, string>;
  activeOccurrenceKey: string | null;
  setActiveOccurrenceKey: (key: string | null) => void;
  /** Ref callback target for each caption input, so a refused commit can focus it. */
  registerInput: (key: string, el: HTMLInputElement | null) => void;
  /** Caption the stage previews: the focused occurrence's draft, falling back to the saved text on error. */
  stageCaption: string;
  editDraft: (key: string, next: string) => void;
  /** Commits one draft (or every draft). Resolves false and focuses the field when refused. */
  commitCaption: (onlyKey?: string) => Promise<boolean>;
  /** Drops the draft and restores the source caption for one key. */
  resetCaption: (key: string) => Promise<void>;
  clearAll: () => void;
}

interface UseIllustrationCaptionsParams {
  selected: ImageDiagnostic | null;
  maxCaptionChars: number | undefined;
  configureImage: (assetId: string, patch: ImageSpecPatch) => Promise<boolean>;
}

function stageCaptionFor(
  item: ImageDiagnostic,
  drafts: Record<string, string>,
  errors: Record<string, string>,
  activeOccurrenceKey: string | null,
): string {
  const occurrences = item.occurrences ?? [];
  if (occurrences.length > 1) {
    const previewOcc =
      occurrences.find((o) => o.occurrence_key === activeOccurrenceKey) ?? occurrences[0];
    const occSaved = previewOcc.caption_override ?? previewOcc.source_caption ?? '';
    const occShown = drafts[previewOcc.occurrence_key] ?? occSaved;
    return errors[previewOcc.occurrence_key] ? occSaved : occShown;
  }
  const singleOcc = occurrences[0] ?? null;
  const sourceCaption = singleOcc?.source_caption ?? item.source_caption ?? '';
  const savedCaption = singleOcc?.caption_override ?? item.caption_override ?? sourceCaption;
  const singleCaptionError = errors[SINGLE_CAPTION_KEY] ?? null;
  return singleCaptionError ? savedCaption : (drafts[SINGLE_CAPTION_KEY] ?? savedCaption);
}

/**
 * Caption drafts keyed by occurrence_key (or `SINGLE_CAPTION_KEY` for single-use images).
 * Commit-on-blur / Enter / selection change / close; no dirty guard per Decision 5.
 * Drafts reset when the selected image changes.
 */
export function useIllustrationCaptions({
  selected,
  maxCaptionChars,
  configureImage,
}: UseIllustrationCaptionsParams): IllustrationCaptions {
  const { t } = useI18n();
  const storeApi = useStudioStoreApi();
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [activeOccurrenceKey, setActiveOccurrenceKey] = useState<string | null>(null);
  const inputRefs = useRef<Record<string, HTMLInputElement | null>>({});
  const draftsRef = useRef<Record<string, string>>({});
  const commitInFlightRef = useRef<Promise<boolean> | null>(null);

  useEffect(() => {
    draftsRef.current = drafts;
  }, [drafts]);

  const currentAssetId = selected?.asset_id ?? null;
  const [prevAssetId, setPrevAssetId] = useState<string | null>(currentAssetId);
  if (prevAssetId !== currentAssetId) {
    setPrevAssetId(currentAssetId);
    setDrafts({});
    setErrors({});
    setActiveOccurrenceKey(null);
  }

  const dropDraft = useCallback((key: string) => {
    const copy = { ...draftsRef.current };
    delete copy[key];
    draftsRef.current = copy;
    setDrafts(copy);
  }, []);

  const dropError = useCallback((key: string) => {
    setErrors((prev) => {
      if (!(key in prev)) return prev;
      const next = { ...prev };
      delete next[key];
      return next;
    });
  }, []);

  // Caption commit (spec 2.7: commits on blur, Enter, selection change, close; refused keeps draft & focuses field)
  const commitCaption = useCallback(
    async (onlyKey?: string): Promise<boolean> => {
      if (commitInFlightRef.current) {
        const prevOk = await commitInFlightRef.current;
        if (!prevOk) return false;
      }
      if (!selected) return true;
      const keys =
        onlyKey !== undefined
          ? onlyKey in draftsRef.current
            ? [onlyKey]
            : []
          : Object.keys(draftsRef.current);
      if (keys.length === 0) return true;

      const targetAssetId = selected.asset_id;
      const promise = (async (): Promise<boolean> => {
        for (const key of keys) {
          const draftSnapshot = draftsRef.current[key];
          if (draftSnapshot === undefined) continue;
          const latest =
            storeApi.getState().images.find((img) => img.asset_id === targetAssetId) ?? selected;
          const occs = latest.occurrences ?? [];
          const isMulti = occs.length > 1;
          const nextTrimmed = draftSnapshot.trim();

          let sourceCaption: string;
          let savedCaption: string;
          let patch: ImageSpecPatch;

          if (isMulti) {
            const occ = occs.find((o) => o.occurrence_key === key);
            if (!occ) {
              if (draftsRef.current[key] === draftSnapshot) dropDraft(key);
              continue;
            }
            sourceCaption = occ.source_caption ?? '';
            savedCaption = occ.caption_override ?? sourceCaption;
            const nextOverride = nextTrimmed === sourceCaption.trim() ? null : nextTrimmed;
            patch = occurrenceCaptionPatch(latest, key, nextOverride);
          } else {
            const singleOcc = occs[0] ?? null;
            sourceCaption = singleOcc?.source_caption ?? latest.source_caption ?? '';
            savedCaption =
              singleOcc?.caption_override ?? latest.caption_override ?? sourceCaption;
            patch = {
              caption_override: nextTrimmed === sourceCaption.trim() ? null : nextTrimmed,
              occurrence_caption_overrides: null,
            };
          }

          if (nextTrimmed === savedCaption.trim()) {
            if (draftsRef.current[key] === draftSnapshot) {
              dropDraft(key);
              dropError(key);
            }
            continue;
          }

          if (typeof maxCaptionChars === 'number' && [...nextTrimmed].length > maxCaptionChars) {
            setErrors((prev) => ({
              ...prev,
              [key]: t('err.captionTooLong', {
                max: maxCaptionChars,
                got: [...nextTrimmed].length,
              }),
            }));
            inputRefs.current[key]?.focus();
            return false;
          }

          const ok = await configureImage(targetAssetId, patch);
          if (!ok) {
            const lastErr = storeApi.getState().lastError;
            setErrors((prev) => ({
              ...prev,
              [key]: lastErr ? humanizeError(lastErr, t).message : t('images.captionNotSaved'),
            }));
            inputRefs.current[key]?.focus();
            return false;
          }
          if (draftsRef.current[key] === draftSnapshot) {
            dropDraft(key);
            dropError(key);
          }
        }
        return true;
      })();
      commitInFlightRef.current = promise;
      try {
        return await promise;
      } finally {
        if (commitInFlightRef.current === promise) {
          commitInFlightRef.current = null;
        }
      }
    },
    [selected, maxCaptionChars, configureImage, storeApi, t, dropDraft, dropError],
  );

  const editDraft = useCallback(
    (key: string, next: string) => {
      draftsRef.current = { ...draftsRef.current, [key]: next };
      setDrafts((prev) => ({ ...prev, [key]: next }));
      if (errors[key]) dropError(key);
    },
    [errors, dropError],
  );

  const resetCaption = useCallback(
    async (key: string) => {
      if (!selected) return;
      dropDraft(key);
      dropError(key);
      await configureImage(
        selected.asset_id,
        key === SINGLE_CAPTION_KEY
          ? { caption_override: null, occurrence_caption_overrides: null }
          : occurrenceCaptionPatch(selected, key, null),
      );
    },
    [selected, configureImage, dropDraft, dropError],
  );

  const registerInput = useCallback((key: string, el: HTMLInputElement | null) => {
    inputRefs.current[key] = el;
  }, []);

  const clearAll = useCallback(() => {
    draftsRef.current = {};
    setDrafts({});
    setErrors({});
  }, []);

  const occurrenceKey = activeOccurrenceKey ?? selected?.occurrence_key ?? null;
  return {
    drafts,
    errors,
    activeOccurrenceKey: occurrenceKey,
    setActiveOccurrenceKey,
    registerInput,
    stageCaption: selected ? stageCaptionFor(selected, drafts, errors, occurrenceKey) : '',
    editDraft,
    commitCaption,
    resetCaption,
    clearAll,
  };
}
