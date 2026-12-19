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
  /**
   * Holds every commit until the returned release runs, so a blur while the setting is being
   * reset cannot write the draft over the reset. `release(true)` drops the draft as part of that
   * reset, and a held commit (such as a Close pressed meanwhile) then finds nothing to save;
   * `release(false)` lets a held commit save the draft as usual.
   */
  hold: () => (discard: boolean) => void;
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

interface FieldWrite<TScope> {
  value: string;
  scope: TScope;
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
  const inFlightRef = useRef<{ write: FieldWrite<TScope>; promise: Promise<boolean> } | null>(null);
  const submittedRef = useRef<FieldWrite<TScope> | null>(null);
  const committedRef = useRef(committedValue);
  const saveRef = useRef(save);
  const fallbackErrorRef = useRef(fallbackError);
  const optsRef = useRef(opts);
  const heldRef = useRef<Promise<void> | null>(null);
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
    submittedRef.current = null;
    draftRef.current = value;
    setDraftState(value);
    setError(null);
  }, [setError]);

  const cancel = useCallback(() => {
    optsRef.current.onDraftChange?.();
    submittedRef.current = null;
    inFlightRef.current = null;
    draftRef.current = null;
    setDraftState(null);
    setError(null);
  }, [setError]);

  const hold = useCallback(() => {
    let release!: () => void;
    const held = new Promise<void>((resolve) => { release = resolve; });
    heldRef.current = held;
    return (discard: boolean) => {
      if (discard) {
        // Not a user edit: the reset already superseded earlier commits, and one queued
        // behind it must still complete.
        submittedRef.current = null;
        inFlightRef.current = null;
        draftRef.current = null;
        setDraftState(null);
        setError(null);
      }
      if (heldRef.current === held) heldRef.current = null;
      release();
    };
  }, [setError]);

  const commit = useCallback(async (): Promise<boolean> => {
    while (heldRef.current) await heldRef.current;
    const val = draftRef.current;
    if (val === null) return true;
    const isScopeCurrent = (scope: TScope) => optsRef.current.isScopeCurrent?.(scope) ?? true;
    const pending = inFlightRef.current;
    // Editing detaches a draft from its reply. Only a commit can rejoin the same write.
    if (pending?.write.value === val && isScopeCurrent(pending.write.scope)) {
      submittedRef.current = pending.write;
      return pending.promise;
    }
    // Returning to the saved text during a different write still needs a write
    // of its own, or the first reply would replace the user's correction.
    if (val === committedRef.current && !pending) {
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
    const write = { value: val, scope };
    submittedRef.current = write;
    const run = (async (): Promise<boolean> => {
      let reason: string | null = null;
      try {
        const ok = await saveRef.current(val, scope, (message) => {
          reason = message;
          return submittedRef.current === write && isScopeCurrent(scope) && canShowFieldError(inputRef.current);
        });
        if (!isScopeCurrent(scope)) return true;
        if (submittedRef.current !== write) return draftRef.current === null;
        if (ok) {
          draftRef.current = null;
          setDraftState(null);
          setError(null);
          return true;
        }
        setError(reason || optsRef.current.readError?.() || fallbackErrorRef.current);
        return false;
      } finally {
        if (inFlightRef.current?.write === write) inFlightRef.current = null;
        if (submittedRef.current === write) submittedRef.current = null;
      }
    })();
    inFlightRef.current = { write, promise: run };
    return run;
  }, [setError]);

  return { inputRef, draft, error, setDraft, commit, cancel, hold };
}
