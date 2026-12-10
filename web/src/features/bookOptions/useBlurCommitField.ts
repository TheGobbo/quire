import { useCallback, useEffect, useRef, useState } from 'react';
import { useStudioStoreApi } from '@/state/studioStore';

export interface TextCommitField {
  draft: string | null;
  error: string | null;
  setDraft: (value: string) => void;
  commit: () => Promise<void>;
  cancel: () => void;
}

/**
 * Commit-on-blur / Enter / close text field (`Book Options` spec 2.10):
 * Shows the typed draft live in the preview, commits without a typing debounce, and on a refused
 * commit keeps the typed text with an inline reason while reverting the preview to the committed
 * value.
 */
export function useBlurCommitField(
  committedValue: string,
  save: (value: string, volumeId: number) => Promise<boolean>,
  fallbackError: string,
  /** Checks a draft before it is sent; a message keeps the draft with that reason. */
  validate?: (value: string) => string | null,
): TextCommitField {
  const storeApi = useStudioStoreApi();
  const [draft, setDraftState] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const draftRef = useRef<string | null>(null);
  const committedRef = useRef(committedValue);
  const saveRef = useRef(save);
  const fallbackErrorRef = useRef(fallbackError);
  const validateRef = useRef(validate);
  useEffect(() => {
    committedRef.current = committedValue;
    saveRef.current = save;
    fallbackErrorRef.current = fallbackError;
    validateRef.current = validate;
  });

  const setDraft = useCallback((value: string) => {
    draftRef.current = value;
    setDraftState(value);
    setError(null);
  }, []);

  const cancel = useCallback(() => {
    draftRef.current = null;
    setDraftState(null);
    setError(null);
  }, []);

  const commit = useCallback(async () => {
    const val = draftRef.current;
    if (val === null) return;
    if (val === committedRef.current) {
      draftRef.current = null;
      setDraftState(null);
      setError(null);
      return;
    }
    const invalid = validateRef.current?.(val) ?? null;
    if (invalid) {
      setError(invalid);
      return;
    }
    const { projectGen, activeVolumeId } = storeApi.getState();
    const ok = await saveRef.current(val, activeVolumeId);
    const cur = storeApi.getState();
    if (cur.projectGen !== projectGen || cur.activeVolumeId !== activeVolumeId) return;
    if (ok) {
      if (draftRef.current === val) {
        draftRef.current = null;
        setDraftState(null);
      }
      setError(null);
    } else {
      // `lastError` keeps the engine's raw text; the problem log holds its localized message.
      setError((cur.lastError && cur.problemLog[0]?.message) || fallbackErrorRef.current);
    }
  }, [storeApi]);

  return { draft, error, setDraft, commit, cancel };
}
