import { useCallback, useEffect, useRef, useState } from 'react';

export interface TextCommitField {
  draft: string | null;
  error: string | null;
  setDraft: (value: string) => void;
  commit: () => Promise<boolean | void>;
  cancel: () => void;
}

export interface BlurCommitField extends TextCommitField {
  commit: () => Promise<boolean>;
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
): BlurCommitField {
  const opts = options;
  const [draft, setDraftState] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const draftRef = useRef<string | null>(null);
  const inFlightRef = useRef<{ val: string; promise: Promise<boolean> } | null>(null);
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

  const commit = useCallback(async (): Promise<boolean> => {
    const val = draftRef.current;
    if (val === null) return true;
    if (inFlightRef.current?.val === val) return inFlightRef.current.promise;
    if (val === committedRef.current) {
      draftRef.current = null;
      setDraftState(null);
      setError(null);
      return true;
    }
    const invalid = optsRef.current.validate?.(val) ?? null;
    if (invalid) {
      setError(invalid);
      return false;
    }
    const scope = optsRef.current.captureScope
      ? optsRef.current.captureScope()
      : (undefined as TScope);
    const run = (async (): Promise<boolean> => {
      let ok: boolean;
      try {
        ok = await saveRef.current(val, scope);
      } finally {
        if (inFlightRef.current?.val === val) inFlightRef.current = null;
      }
      if (optsRef.current.isScopeCurrent && !optsRef.current.isScopeCurrent(scope)) return true;
      if (ok) {
        if (draftRef.current === val) {
          draftRef.current = null;
          setDraftState(null);
        }
        setError(null);
        return true;
      }
      setError(optsRef.current.readError?.() || fallbackErrorRef.current);
      return false;
    })();
    inFlightRef.current = { val, promise: run };
    return run;
  }, []);

  return { draft, error, setDraft, commit, cancel };
}
