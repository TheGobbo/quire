import { useCallback, useEffect, useRef, useState } from 'react';
import { canShowFieldError } from './QOptionsFieldNote';

export interface TextCommitField {
  inputRef?: React.RefObject<HTMLInputElement | null>;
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
  /** A user edit or cancellation supersedes a pending group of commits. */
  onDraftChange?: () => void;
  /** Keeps a dialog's synchronous dirty guard in step with field errors. */
  onInvalidChange?: (invalid: boolean) => void;
}

/**
 * Commit-on-blur / Enter / close text field:
 * Shows the typed draft live in previews, commits without a typing debounce, and on a refused
 * commit keeps the typed text with an inline reason while reverting the preview to the committed
 * value.
 */
export function useBlurCommitField<TScope = void>(
  committedValue: string,
  save: (value: string, scope: TScope, onInvalid: (message: string) => boolean) => Promise<boolean>,
  fallbackError: string,
  options: BlurCommitOptions<TScope> = {},
): BlurCommitField {
  const opts = options;
  const [draft, setDraftState] = useState<string | null>(null);
  const [error, setErrorState] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const draftRef = useRef<string | null>(null);
  const inFlightRef = useRef<{ seq: number; promise: Promise<boolean> } | null>(null);
  const saveSeq = useRef(0);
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

  const setError = useCallback((message: string | null) => {
    setErrorState(message);
    optsRef.current.onInvalidChange?.(message !== null);
  }, []);

  const setDraft = useCallback((value: string) => {
    optsRef.current.onDraftChange?.();
    saveSeq.current++;
    draftRef.current = value;
    setDraftState(value);
    setError(null);
  }, [setError]);

  const cancel = useCallback(() => {
    optsRef.current.onDraftChange?.();
    saveSeq.current++;
    inFlightRef.current = null;
    draftRef.current = null;
    setDraftState(null);
    setError(null);
  }, [setError]);

  const commit = useCallback(async (): Promise<boolean> => {
    const val = draftRef.current;
    if (val === null) return true;
    if (inFlightRef.current?.seq === saveSeq.current) return inFlightRef.current.promise;
    // Returning to the saved text during a different write still needs a write
    // of its own, or the first reply would replace the user's correction.
    if (val === committedRef.current && !inFlightRef.current) {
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
    const seq = ++saveSeq.current;
    const run = (async (): Promise<boolean> => {
      let reason: string | null = null;
      let ok: boolean;
      try {
        ok = await saveRef.current(val, scope, (message) => {
          reason = message;
          return seq === saveSeq.current &&
            (optsRef.current.isScopeCurrent?.(scope) ?? true) && canShowFieldError(inputRef.current);
        });
      } finally {
        if (inFlightRef.current?.seq === seq) inFlightRef.current = null;
      }
      if (optsRef.current.isScopeCurrent && !optsRef.current.isScopeCurrent(scope)) return true;
      // Unchanged submissions share this reply. A newer save, a reset or a
      // still-edited draft must never inherit its error or be closed by it.
      if (seq !== saveSeq.current) return draftRef.current === null;
      if (ok) {
        draftRef.current = null;
        setDraftState(null);
        setError(null);
        return true;
      }
      setError(reason || optsRef.current.readError?.() || fallbackErrorRef.current);
      return false;
    })();
    inFlightRef.current = { seq, promise: run };
    return run;
  }, [setError]);

  return { inputRef, draft, error, setDraft, commit, cancel };
}
