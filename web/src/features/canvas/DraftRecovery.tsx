import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QTextarea } from '@/ui';
import { copyTextToClipboard } from '@/ui/clipboard';
import { Copy, X } from '@/ui/icons';
import styles from './TextEditView.module.css';

/** Another writer moved this draft's original block. Never offer to save over its neighbor. */
export function DraftRecovery({ draftKey, text }: { draftKey: string; text: string }) {
  const { t } = useI18n();
  const { pushToast, setTextDraft } = useStudioShallow((s) => ({
    pushToast: s.pushToast,
    setTextDraft: s.setTextDraft,
  }));
  const id = draftKey.replace(':', '-');
  const copy = async () => {
    const ok = await copyTextToClipboard(text);
    pushToast(ok ? 'ok' : 'warn', t(ok ? 'common.copied' : 'settings.clipboardUnavailable'));
  };
  return (
    <div className={styles.draftRecovery} data-testid={`moved-draft-${id}`}>
      <QTextarea label={t('edit.draftMoved')} value={text} readOnly dir="auto" testId={`block-editor-${id}`} />
      <div className={styles.msEditBarActions}>
        <QButton size="xs" icon={<Copy size={13} />} onClick={copy} testId={`copy-draft-${id}`}>
          {t('edit.copyDraft')}
        </QButton>
        <QButton size="xs" variant="ghost" icon={<X size={13} />}
          testId={`cancel-block-${id}`} onClick={() => setTextDraft(draftKey, null)}>
          {t('edit.discardBlock')}
        </QButton>
      </div>
    </div>
  );
}
