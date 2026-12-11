import { useCallback, useRef } from 'react';
import studioStyles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import { RotateCcw } from '@/ui/icons';
import { BookOptionsBody, type BookOptionsBodyHandle } from './BookOptionsBody';
import { buildBookOptionsResetPatch, hasBookContainers } from './bookOptionsModel';

/** Book Options modal dialog mounting the shared responsive `BookOptionsBody` (`DA-10`). */
export function BookOptionsDialog({ fontFamilies }: { fontFamilies: string[] }) {
  const { t } = useI18n();
  const bodyRef = useRef<BookOptionsBodyHandle>(null);
  const {
    structure,
    volumeSettings,
    bookOptionsOpen,
    setBookOptionsOpen,
    updateTypography,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    bookOptionsOpen: s.activeModal?.kind === 'bookOptions',
    setBookOptionsOpen: s.setBookOptionsOpen,
    updateTypography: s.updateTypography,
  }));

  const bookHasGroups = Boolean(structure && hasBookContainers(structure.tree));
  const bounds = volumeSettings?.bounds.layout;

  const handleOpenChange = useCallback(
    (next: boolean) => {
      if (!next) {
        void bodyRef.current?.flushAllTextDrafts();
      }
      setBookOptionsOpen(next);
    },
    [setBookOptionsOpen],
  );

  return (
    <QDialog
      open={bookOptionsOpen}
      onOpenChange={handleOpenChange}
      title={t('typeset.bookOptionsTitle')}
      size="xl"
      testId="typeset-craft-dialog"
      footer={({ requestClose }) => (
        <div className={studioStyles.dialogFooterSpread}>
          <QButton
            variant="ghost"
            size="sm"
            icon={<RotateCcw size={13} />}
            testId="book-options-reset"
            onClick={() => {
              if (!bounds) return;
              bodyRef.current?.cancelPendingTextDrafts();
              void updateTypography(buildBookOptionsResetPatch(bounds, bookHasGroups));
            }}
          >
            {t('bookOpt.resetDefaults')}
          </QButton>
          <QButton
            variant="secondary"
            size="sm"
            ariaLabel={t('bookOpt.closeAria')}
            testId="book-options-close"
            onClick={requestClose}
          >
            {t('common.close')}
          </QButton>
        </div>
      )}
    >
      <BookOptionsBody
        fontFamilies={fontFamilies}
        bodyRef={bodyRef}
        onClose={() => setBookOptionsOpen(false)}
      />
    </QDialog>
  );
}
