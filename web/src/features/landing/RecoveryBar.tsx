import type { ShelfEntry } from '@/client/shelf';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { TriangleAlert } from '@/ui/icons';
import { entryFact, joinMeta } from './entryMeta';
import styles from './StudioLanding.module.css';
import { TitleLeaf } from './TitleLeaf';

const SETTINGS_SLOT = '{settings}';

/**
 * One bar above the shelf offering the recovered draft; its book is left out of the grid. Local
 * Native recovers an unsaved draft, which the second action deletes. The browser recovers a book
 * that is already on its shelf, so there the second action only hides the bar.
 */
export function RecoveryBar({ draft, native }: { draft: ShelfEntry; native: boolean }) {
  const { t, formatNumber, formatAge } = useI18n();
  const { restoreDraft, discardDraft, setSettingsOpen } = useStudioShallow((s) => ({
    restoreDraft: s.restoreDraft,
    discardDraft: s.discardDraft,
    setSettingsOpen: s.setSettingsOpen,
  }));
  const [beforeSlot, afterSlot = ''] = t('canvas.oomNote').split(SETTINGS_SLOT);
  const details = joinMeta([entryFact(draft, t, formatNumber), formatAge(draft.savedAtUnix)]);
  return (
    <section
      className={styles.recovery}
      data-testid="draft-recovery-banner"
      aria-labelledby="landing-recovery-title"
    >
      <div className={styles.recoveryThumb}>
        <TitleLeaf entry={draft} thumb />
      </div>
      <div className={styles.recoveryText}>
        <span className={styles.recoveryTitle} id="landing-recovery-title">
          {draft.title}
        </span>
        <p className={styles.recoveryMeta}>
          <b>{t('canvas.recoveredDraft')}</b>
          {details && ` · ${details}`}
        </p>
        {draft.afterOom && (
          <p className={styles.recoveryHint} data-testid="welcome-oom-note">
            <TriangleAlert size={16} />
            <span>
              {beforeSlot}
              <button
                type="button"
                className={styles.textLink}
                data-testid="welcome-oom-settings"
                onClick={() => setSettingsOpen(true)}
              >
                {t('topbar.settings')}
              </button>
              {afterSlot}
            </span>
          </p>
        )}
      </div>
      <div className={styles.recoveryActions}>
        <QButton
          variant="primary"
          size="md"
          testId="btn-restore-draft"
          onClick={() => void restoreDraft(draft.id)}
        >
          {t('canvas.restoreDraft')}
        </QButton>
        <QButton
          variant="ghost"
          size="md"
          title={t(native ? 'canvas.discardDraftTip' : 'canvas.dismissRecoveryTip')}
          testId="btn-discard-draft"
          onClick={() => void discardDraft(draft.id)}
        >
          {t(native ? 'canvas.discardDraft' : 'canvas.dismissRecovery')}
        </QButton>
      </div>
    </section>
  );
}
