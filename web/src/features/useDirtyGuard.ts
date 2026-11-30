import { useEffect } from 'react';
import { useI18n } from '@/i18n';
import type { QDialogDirtyGuard } from '@/ui';

/** The `QDialog` unsaved-changes guard with Quire's shared copy. */
export function useDirtyGuard(dirty: boolean, onDiscard?: () => void): QDialogDirtyGuard {
  const { t } = useI18n();
  return {
    dirty,
    message: t('dialog.unsavedChanges'),
    keepLabel: t('dialog.keepEditing'),
    discardLabel: t('common.discard'),
    onDiscard,
  };
}

/**
 * Reports a child form's unsaved state to the dialog that owns the guard. Unmounting reports
 * `false`, so a form that closes or remounts with fresh drafts never leaves the dialog dirty.
 */
export function useReportDirty(dirty: boolean, onDirtyChange: ((dirty: boolean) => void) | undefined) {
  useEffect(() => {
    onDirtyChange?.(dirty);
  }, [dirty, onDirtyChange]);
  useEffect(() => () => onDirtyChange?.(false), [onDirtyChange]);
}
