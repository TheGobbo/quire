import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import type { QDialogDirtyGuard } from '@/ui';

/**
 * Boolean dirty flag backed by a synchronous ref so a 0 ms edit-to-Escape sequence sees the
 * updated dirty state even before React commits the parent dialog's re-render.
 */
export function useDirtyState(initial = false): readonly [boolean, (next: boolean) => void, () => boolean] {
  const [dirty, setDirtyState] = useState(initial);
  const dirtyRef = useRef(initial);
  const setDirty = useCallback((next: boolean) => {
    dirtyRef.current = next;
    setDirtyState((prev) => (prev === next ? prev : next));
  }, []);
  const isDirty = useCallback(() => dirtyRef.current, []);
  return [dirty, setDirty, isDirty] as const;
}

/**
 * State with a synchronous `read`, for a handler that commits a focused number input and then
 * submits in the same turn: `read` returns the committed value before React re-renders.
 */
export function useLiveState<T>(initial: T): readonly [T, (next: T) => void, () => T] {
  const [value, setValue] = useState(initial);
  const valueRef = useRef(initial);
  const set = useCallback((next: T) => {
    valueRef.current = next;
    setValue(next);
  }, []);
  const read = useCallback(() => valueRef.current, []);
  return [value, set, read] as const;
}

/**
 * Draft values for a guarded form dialog, compared with the values it opened on. `update` and
 * `reset` write the state and a ref in the same call, so `isDirty` and `read` are right the
 * moment an input changes, before React re-renders. `differs` must keep its identity across
 * renders (declare it at module scope).
 */
export function useDirtyForm<T>(start: T, differs: (values: T, initial: T) => boolean) {
  const [form, setForm] = useState({ initial: start, values: start });
  const formRef = useRef(form);
  const [dirty, setDirty, isDirty] = useDirtyState();
  const commit = useCallback(
    (next: { initial: T; values: T }) => {
      formRef.current = next;
      setForm(next);
      setDirty(differs(next.values, next.initial));
    },
    [differs, setDirty],
  );
  const update = useCallback(
    (change: (prev: T) => T) =>
      commit({ initial: formRef.current.initial, values: change(formRef.current.values) }),
    [commit],
  );
  /** Starts over on `next`: the dialog reopened, or the user discarded the draft. */
  const reset = useCallback((next: T) => commit({ initial: next, values: next }), [commit]);
  /** Updates the saved baseline after a partial commit while preserving remaining draft fields. */
  const rebase = useCallback(
    (nextInitial: T) => commit({ initial: nextInitial, values: formRef.current.values }),
    [commit],
  );
  /** The values as of the last `update`, for a handler that edits and submits in one turn. */
  const read = useCallback(() => formRef.current.values, []);
  return { values: form.values, initial: form.initial, update, reset, rebase, read, dirty, isDirty };
}

/** The `QDialog` unsaved-changes guard with Quire's shared copy. */
export function useDirtyGuard(
  dirty: boolean,
  onDiscard?: () => void,
  isDirty?: () => boolean,
): QDialogDirtyGuard {
  const { t } = useI18n();
  return {
    dirty,
    isDirty,
    message: t('dialog.unsavedChanges'),
    keepLabel: t('dialog.keepEditing'),
    discardLabel: t('common.discard'),
    onDiscard,
  };
}

/**
 * Reports a child form's unsaved state to the dialog that owns the guard. Uses `useLayoutEffect`
 * so prop-driven transitions and unmount resets flush before paint instead of waiting for a
 * post-paint effect turn. Callers should also call `onDirtyChange` synchronously on input change.
 */
export function useReportDirty(dirty: boolean, onDirtyChange: ((dirty: boolean) => void) | undefined) {
  useLayoutEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);
  useLayoutEffect(() => () => onDirtyChange?.(false), [onDirtyChange]);
}
