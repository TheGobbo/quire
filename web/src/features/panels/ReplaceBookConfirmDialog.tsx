import { useState } from 'react';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import { Download } from '@/ui/icons';

export function ReplaceBookConfirmDialog() {
  const { t, tp } = useI18n();
  const {
    request, draftCount, combining, confirmPendingReplace, cancelPendingReplace,
    exportArchive, jumpToTextDraft, setBookshelfOpen, closeCombineImport,
  } = useStudioShallow((s) => ({
    request: s.pendingReplace,
    draftCount: Object.keys(s.textDrafts).length,
    combining: s.pendingCombineFiles !== null,
    confirmPendingReplace: s.confirmPendingReplace,
    cancelPendingReplace: s.cancelPendingReplace,
    exportArchive: s.exportArchive,
    jumpToTextDraft: s.jumpToTextDraft,
    setBookshelfOpen: s.setBookshelfOpen,
    closeCombineImport: s.closeCombineImport,
  }));
  const [pending, setPending] = useState<'download' | 'save' | 'discard' | null>(null);
  if (!request) return null;

  const { title, incomingName: incoming = '', browserReason, restoringCheckpoint } = request;
  const closing = request.kind === 'close';
  const busy = pending !== null;
  const message = () => {
    if (restoringCheckpoint) return t('replace.checkpoint', { incoming });
    if (draftCount && !browserReason) {
      return closing ? t('close.drafts', { title }) : t('replace.drafts', { title, incoming });
    }
    if (browserReason === 'text') {
      return closing ? t('close.browserDrafts') : t('replace.browserDrafts', { incoming });
    }
    if (browserReason === 'deleted') return t('replace.deleted', { title });
    const failed = browserReason === 'storage';
    return closing
      ? t(failed ? 'close.confirmBodyBrowser' : 'close.confirmBody', { title })
      : t(failed ? 'replace.confirmBodyBrowser' : 'replace.confirmBody', { title, incoming });
  };

  const run = async (action: NonNullable<typeof pending>) => {
    if (busy) return;
    setPending(action);
    try {
      if (action === 'download') await exportArchive();
      else await confirmPendingReplace(action);
    } finally {
      setPending(null);
    }
  };

  const review = () => {
    cancelPendingReplace();
    if (combining) closeCombineImport();
    setBookshelfOpen(false);
    void jumpToTextDraft();
  };

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open && !busy) cancelPendingReplace();
      }}
      title={closing ? t('close.confirmTitle') : t('replace.confirmTitle')}
      bodyLayout="document"
      size="md"
      testId="replace-book-confirm"
      dismissDisabled={busy}
      confirm
      footer={
        <>
          <QButton disabled={busy} dialogDismiss onClick={cancelPendingReplace}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="danger"
            disabled={busy}
            busy={pending === 'discard'}
            testId={closing ? 'confirm-close-book' : 'confirm-replace-book'}
            onClick={() => run('discard')}
          >
            {browserReason === 'text' ? t('replace.discardDrafts') : closing ? t('close.confirmAction') : t('replace.confirmAction')}
          </QButton>
          {draftCount ? (
            <QButton variant="primary" disabled={busy} testId="replace-book-review" onClick={review}>
              {t('replace.reviewDrafts')}
            </QButton>
          ) : !restoringCheckpoint && (
            <QButton
              variant="primary"
              disabled={busy}
              busy={pending === 'save'}
              testId="replace-book-save"
              onClick={() => run('save')}
            >
              {t(closing ? 'close.save' : 'replace.save')}
            </QButton>
          )}
        </>
      }
    >
      <p style={{ margin: 0, fontSize: 'var(--q-text-sm)', color: 'var(--q-ink-secondary)', overflowWrap: 'anywhere' }}>
        {message()}
      </p>
      {draftCount > 0 && (
        <p role="note" data-testid="replace-unsaved-drafts-note" className={`${styles.optHint} ${styles.optHintWarn}`}>
          {tp('edit.unsavedDraftsExcluded', draftCount)}
          {combining && ' ' + t('replace.reviewCancelsCombine')}
        </p>
      )}
      <QButton
        variant="ghost"
        icon={<Download size={14} />}
        title={t('tip.exportArchive')}
        disabled={busy}
        busy={pending === 'download'}
        testId="replace-book-download"
        onClick={() => run('download')}
      >
        {t('file.exportArchive')}
      </QButton>
    </QDialog>
  );
}
