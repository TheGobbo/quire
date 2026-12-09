import { useCallback, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { selectPageDesignTarget, useStudioShallow } from '@/state/studioStore';
import { QDialog } from '@/ui';
import {
  BookPagesBody,
  type BookPagesBodyHandle,
  type BookPagesFooterState,
} from './BookPagesBody';
import {
  BookPagesFooter,
  INITIAL_BOOK_PAGES_FOOTER_STATE,
  useBookPagesCloseGuard,
} from './BookPagesFooter';

/**
 * Desktop Book Pages dialog (`bookpages/spec.md`, Variant A, Decision 5):
 * Thin `QDialog size="xl"` wrapper over `BookPagesBody` and `BookPagesFooter`.
 * Live commit-on-blur with no dirty guard; inline Remove confirmation replaces footer
 * only when removing an added page.
 */
export function BookPagesDialog() {
  const { t } = useI18n();
  const { structure, activeVolumeId, volumeSettings, pageDesignTarget, setPageDesignTarget } =
    useStudioShallow((s) => ({
      structure: s.structure,
      activeVolumeId: s.activeVolumeId,
      volumeSettings: s.volumeSettings,
      pageDesignTarget: selectPageDesignTarget(s),
      setPageDesignTarget: s.setPageDesignTarget,
    }));

  const bodyRef = useRef<BookPagesBodyHandle | null>(null);
  const [footerState, setFooterState] = useState<BookPagesFooterState>(
    INITIAL_BOOK_PAGES_FOOTER_STATE,
  );

  const open = pageDesignTarget !== null;
  const multiBook = (structure?.volumes.length ?? 0) > 1;
  const dialogTitle = multiBook
    ? `${t('pageDesign.dialogTitle')} · ${t('pane.volBadge', { id: activeVolumeId })}`
    : t('pageDesign.dialogTitle');

  const dismiss = useCallback(
    (opts?: { skipReturnToBookOptions?: boolean }) => setPageDesignTarget(null, opts),
    [setPageDesignTarget],
  );
  const handleClose = useBookPagesCloseGuard(bodyRef, footerState.pendingRemove, dismiss);

  if (!volumeSettings) return null;

  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) void handleClose();
      }}
      title={dialogTitle}
      size="xl"
      testId="page-design-dialog"
      footer={
        <BookPagesFooter
          bodyRef={bodyRef}
          state={footerState}
          onRequestClose={handleClose}
        />
      }
    >
      <BookPagesBody
        bodyRef={bodyRef}
        onClose={dismiss}
        onFooterStateChange={setFooterState}
      />
    </QDialog>
  );
}
