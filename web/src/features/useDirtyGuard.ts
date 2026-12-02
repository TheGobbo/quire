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
