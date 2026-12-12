import { useCallback, useEffect, useRef, useState } from 'react';

export interface TextCommitField {
  draft: string | null;
  error: string | null;
  setDraft: (value: string) => void;
  commit: () => Promise<void>;
  cancel: () => void;
}

export interface BlurCommitOptions<TScope = void> {
  /** Checks a draft before it is sent; a message keeps the draft with that reason. */
  validate?: (value: string) => string | null;
  /** Captures an async scope token before `save` (e.g. project generation + volume id). */
  captureScope?: () => TScope;
  /** Returns false when the captured scope changed while `save` was in flight. */
  isScopeCurrent?: (scope: TScope) => boolean;
  /** Reads a localized error message when `save` returns `false`. */
  readError?: () => string | null;
}

/**
 * Commit-on-blur / Enter / close text field:
 * Shows the typed draft live in previews, commits without a typing debounce, and on a refused
 * commit keeps the typed text with an inline reason while reverting the preview to the committed
 * value.
 */
export function useBlurCommitField<TScope = void>(
  committedValue: string,
  save: (value: string, scope: TScope) => Promise<boolean>,
  fallbackError: string,
  options: BlurCommitOptions<TScope> = {},
): TextCommitField {
  const opts = options;
  const [draft, setDraftState] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const draftRef = useRef<string | null>(null);
  const inFlightValRef = useRef<string | null>(null);
  const committedRef = useRef(committedValue);
  const saveRef = useRef(save);
  const fallbackErrorRef = useRef(fallbackError);
  const optsRef = useRef(opts);
  useEffect(() => {
    committedRef.current = committedValue;
    saveRef.current = save;
    fallbackErrorRef.current = fallbackError;
    optsRef.current = opts;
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
    if (inFlightValRef.current === val) return;
    if (val === committedRef.current) {
      draftRef.current = null;
      setDraftState(null);
      setError(null);
      return;
    }
    const invalid = optsRef.current.validate?.(val) ?? null;
    if (invalid) {
      setError(invalid);
      return;
    }
    const scope = optsRef.current.captureScope
      ? optsRef.current.captureScope()
      : (undefined as TScope);
    inFlightValRef.current = val;
    let ok: boolean;
    try {
      ok = await saveRef.current(val, scope);
    } finally {
      if (inFlightValRef.current === val) inFlightValRef.current = null;
    }
    if (optsRef.current.isScopeCurrent && !optsRef.current.isScopeCurrent(scope)) return;
    if (ok) {
      if (draftRef.current === val) {
        draftRef.current = null;
        setDraftState(null);
      }
      setError(null);
    } else {
      setError(optsRef.current.readError?.() || fallbackErrorRef.current);
    }
  }, []);

  return { draft, error, setDraft, commit, cancel };
}
