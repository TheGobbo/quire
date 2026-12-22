import { type ReactNode, useRef } from 'react';
import '@/styles/endpaper.css';
import { resolveShelfUsage } from '@/client/shelf';
import { BookFileInput } from '@/features/BookFileInput';
import { useShelfOrder } from '@/features/useShelfOrder';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton } from '@/ui';
import { Assets, BookMarked, FileText, GraduationCap, TriangleAlert } from '@/ui/icons';
import { FirstVisit } from './FirstVisit';
import { deriveLanding } from './landingModel';
import { RecoveryBar } from './RecoveryBar';
import { ShelfGrid } from './ShelfGrid';
import styles from './StudioLanding.module.css';

/**
 * The empty-shell home: the bookshelf, or the first-visit pair. It owns the one file picker and no
 * drop handlers: the window handler takes every drop, `fileDragActive` only styles the Import card.
 */
export function StudioLanding({ fileDragActive }: { fileDragActive: boolean }) {
  const { t, tp } = useI18n();
  const {
    native,
    bookshelf,
    shelfUsage,
    recoveredDraft,
    tutorialProgress,
    setBookshelfOpen,
    setFormatGuideOpen,
    setAssetsOpen,
    requestTutorial,
  } = useStudioShallow((s) => ({
    native: s.runtime?.capabilities.bookshelf ?? false,
    bookshelf: s.bookshelf,
    shelfUsage: s.shelfUsage,
    recoveredDraft: s.recoveredDraft,
    tutorialProgress: s.tutorialProgress,
    setBookshelfOpen: s.setBookshelfOpen,
    setFormatGuideOpen: s.setFormatGuideOpen,
    setAssetsOpen: s.setAssetsOpen,
    requestTutorial: s.requestTutorial,
  }));
  const pickerRef = useRef<HTMLInputElement | null>(null);
  const usage = resolveShelfUsage(shelfUsage, bookshelf);
  const { ordered } = useShelfOrder(bookshelf, native);
  const model = deriveLanding({
    entries: ordered,
    progress: tutorialProgress,
    recoveredDraft,
    usage,
    native,
  });
  const firstVisit = model.mode === 'first-visit';
  const pick = () => pickerRef.current?.click();

  let usageLine: ReactNode;
  if (firstVisit) usageLine = t('canvas.shelfEmpty');
  else if (native) usageLine = tp('canvas.shelfCountNative', usage.count, { count: usage.count });
  else if (model.trailing === 'full' && usage.maxEntries !== null) {
    usageLine = (
      <span className={styles.fullNote} title={t('canvas.shelfFullTip', { max: usage.maxEntries })}>
        <TriangleAlert size={16} />
        {t('canvas.shelfFull', { count: usage.count, max: usage.maxEntries })}
      </span>
    );
  } else {
    usageLine = t('canvas.shelfCountBrowser', {
      count: usage.count,
      max: usage.maxEntries ?? usage.count,
    });
  }

  return (
    <main
      className={`${styles.root} q-ground-endpaper`}
      data-testid="welcome-dropzone"
      data-landing-state={model.mode}
      aria-labelledby="landing-heading"
    >
      <div className={styles.scroll}>
        <div className={styles.stage} data-testid="welcome-stage">
          <div className={styles.head}>
            <h1 className={styles.heading} id="landing-heading">
              {t('bookshelf.heading')}
            </h1>
            <p className={styles.usage} data-testid="welcome-shelf-usage">
              {usageLine}
            </p>
            <div className={styles.actions}>
              {model.head.formatGuide && (
                <QButton
                  variant={firstVisit ? 'secondary' : 'ghost'}
                  size="sm"
                  icon={<FileText size={16} />}
                  className={firstVisit ? undefined : styles.quiet}
                  ariaLabel={t('canvas.formatGuideToggle')}
                  title={t('canvas.formatGuideTitle')}
                  testId="welcome-format-guide-toggle"
                  onClick={() => setFormatGuideOpen(true)}
                >
                  <span className={firstVisit ? undefined : styles.actionLabel}>{t('canvas.formatGuideToggle')}</span>
                </QButton>
              )}
              {model.head.tutorial && (
                <QButton
                  variant="ghost"
                  size="sm"
                  icon={<GraduationCap size={16} />}
                  className={styles.quiet}
                  ariaLabel={t('bookshelf.tutorialHead')}
                  title={t('bookshelf.tutorialHeadTip')}
                  testId="welcome-tutorial-replay"
                  onClick={requestTutorial}
                >
                  <span className={styles.actionLabel}>{t('bookshelf.tutorialHead')}</span>
                </QButton>
              )}
              {model.head.manage && (
                <QButton
                  variant="ghost"
                  size="sm"
                  icon={<BookMarked size={16} />}
                  className={styles.quiet}
                  ariaLabel={t('bookshelf.manage')}
                  title={t('bookshelf.manage')}
                  testId="welcome-shelf-manage"
                  onClick={() => setBookshelfOpen(true)}
                >
                  <span className={styles.actionLabel}>{t('bookshelf.manage')}</span>
                </QButton>
              )}
              {/* File > Library on the ribbon: the fonts and ornaments every book can use. */}
              <QButton
                variant="ghost"
                size="sm"
                icon={<Assets size={16} />}
                className={styles.quiet}
                ariaLabel={t('file.manageAssets')}
                title={t('tip.assets')}
                testId="welcome-library"
                onClick={() => setAssetsOpen(true)}
              >
                <span className={styles.actionLabel}>{t('file.manageAssets')}</span>
              </QButton>
            </div>
          </div>

          {model.recovered && <RecoveryBar draft={model.recovered} native={native} />}
          {firstVisit ? (
            <FirstVisit onPick={pick} dragActive={fileDragActive} />
          ) : (
            <ShelfGrid
              model={model}
              progress={tutorialProgress}
              maxEntries={usage.maxEntries}
              onPick={pick}
              dragActive={fileDragActive}
            />
          )}
        </div>
      </div>
      <BookFileInput ref={pickerRef} />
    </main>
  );
}
