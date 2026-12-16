import { useState } from 'react';
import { useI18n } from '@/i18n';
import type { DetachedTextDraft } from '@/state/store/types';
import { useStudioSelector, useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, QTextarea } from '@/ui';
import { copyTextToClipboard } from '@/ui/clipboard';
import { Copy, TriangleAlert, X } from '@/ui/icons';
import styles from './DraftRecovery.module.css';

function useDraftCopy() {
  const { t } = useI18n();
  const [attempt, setAttempt] = useState<{ id: string; ok: boolean | null } | null>(null);

  return {
    clear: () => setAttempt(null),
    feedback: (id: string) => attempt?.id === id && attempt.ok !== null
      ? t(attempt.ok ? 'common.copied' : 'settings.clipboardUnavailable')
      : null,
    button: (id: string, text: () => string) => ({
      busy: attempt?.id === id && attempt.ok === null,
      disabled: attempt?.ok === null,
      onClick: async () => {
        const pending = { id, ok: null };
        setAttempt(pending);
        const ok = await copyTextToClipboard(text());
        setAttempt((current) => current === pending ? { id, ok } : current);
      },
    }),
  };
}

function ReadOnlyDraft({ id, label, text, copy, onDiscard }: {
  copy: ReturnType<typeof useDraftCopy>;
  id: string;
  label: string;
  text: string;
  onDiscard: () => void;
}) {
  const { t } = useI18n();
  return (
    <div className={styles.draftRecovery} data-testid={`moved-draft-${id}`}>
      <QTextarea label={label} value={text} readOnly dir="auto" testId={`block-editor-${id}`} />
      <div className={styles.actions}>
        <span role="status">{copy.feedback(id)}</span>
        <QButton size="xs" icon={<Copy size={13} />} testId={`copy-draft-${id}`}
          {...copy.button(id, () => text)}>
          {t('edit.copyDraft')}
        </QButton>
        <QButton size="xs" variant="ghost" icon={<X size={13} />}
          testId={`cancel-block-${id}`} onClick={onDiscard}>
          {t('edit.discardBlock')}
        </QButton>
      </div>
    </div>
  );
}

/** Another writer moved this draft's original block. Never offer to save over its neighbor. */
export function DraftRecovery({ draftKey, text }: { draftKey: string; text: string }) {
  const { t } = useI18n();
  const copy = useDraftCopy();
  const setTextDraft = useStudioSelector((s) => s.setTextDraft);
  return (
    <ReadOnlyDraft id={draftKey.replace(':', '-')} label={t('edit.draftMoved')} text={text}
      copy={copy} onDiscard={() => setTextDraft(draftKey, null)} />
  );
}

export function DetachedTextDrafts() {
  const { t, formatNumber } = useI18n();
  const { drafts, discard } = useStudioShallow((s) => ({
    drafts: s.detachedTextDrafts,
    discard: s.discardDetachedTextDraft,
  }));
  const copy = useDraftCopy();
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState<DetachedTextDraft | null>(null);
  if (!drafts.length) return null;

  const label = (draft: DetachedTextDraft) => {
    const format = t(draft.format === 'markup' ? 'edit.formatMarkup' : 'edit.formatPlain');
    return [
      draft.bookTitle || t('app.untitled'),
      draft.chapterTitle,
      draft.blockIndex === null ? format : t('edit.blockEditorAria', {
        index: formatNumber(draft.blockIndex + 1, 0), kind: format,
      }),
      draft.submitted && t('edit.unconfirmedSave'),
    ].filter(Boolean).join(' · ');
  };

  const allText = () => drafts.map((draft) => `${label(draft)}\n${draft.value}`).join('\n\n');

  return (
    <>
      <div className={styles.notice} role="status">
        <QButton size="xs" variant="ghost" icon={<TriangleAlert size={14} />}
          testId="recover-text" onClick={() => setOpen(true)}>
          {t('edit.recoverText')} ({formatNumber(drafts.length, 0)})
        </QButton>
      </div>
      <QDialog open={open} onOpenChange={(next) => { copy.clear(); setOpen(next); }} testId="recover-text-dialog"
        title={t('edit.recoverText')} description={t('edit.recoverTextHint')} size="sm"
        footer={({ requestClose }) => (
          <div className={styles.actions}>
            {drafts.length > 1 && (
              <span className={styles.copyFeedback}>
                <span aria-hidden="true">{t('settings.clipboardUnavailable')}</span>
                <span role="status">{copy.feedback('all')}</span>
              </span>
            )}
            <div className={styles.actions}>
              <QButton dialogDismiss onClick={requestClose}>{t('common.close')}</QButton>
              {drafts.length > 1 && (
                <QButton variant="primary" icon={<Copy size={14} />} testId="copy-all-drafts"
                  {...copy.button('all', allText)}>
                  {t('edit.copyAllDrafts')}
                </QButton>
              )}
            </div>
          </div>
        )}>
        <div className={styles.list}>
          {drafts.map((draft) => (
            <ReadOnlyDraft key={draft.id} id={draft.id.replaceAll(':', '-')} label={label(draft)}
              text={draft.value} copy={copy} onDiscard={() => setPending(draft)} />
          ))}
        </div>
      </QDialog>
      <QDialog open={pending !== null} onOpenChange={(next) => { if (!next) setPending(null); }}
        title={t('edit.discardDraftConfirm')} size="sm" confirm testId="discard-text-confirm"
        footer={pending && (
          <>
            <QButton dialogDismiss onClick={() => setPending(null)}>{t('common.cancel')}</QButton>
            <QButton variant="danger" testId="discard-text" agentConfirm={t('edit.discardDraftConfirm')}
              onClick={() => {
                if (!discard(pending.id)) return;
                copy.clear();
                setPending(null);
                if (drafts.length === 1) setOpen(false);
              }}>
              {t('common.discard')}
            </QButton>
          </>
        )}>
        {pending && <QTextarea readOnly value={pending.value} label={label(pending)} dir="auto" />}
      </QDialog>
    </>
  );
}
