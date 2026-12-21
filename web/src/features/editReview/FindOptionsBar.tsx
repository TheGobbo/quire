import { Type } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { QButton } from '@/ui';
import { useStudioShallow } from '@/state/studioStore';
import styles from './EditReview.module.css';

export function FindOptionsBar() {
  const { t } = useI18n();
  const {
    caseSensitive,
    wholeWord,
    includeTitles,
    patchEditTool,
  } = useStudioShallow((s) => ({
    caseSensitive: s.editTool.caseSensitive,
    wholeWord: s.editTool.wholeWord,
    includeTitles: s.editTool.includeTitles,
    patchEditTool: s.patchEditTool,
  }));

  const toggle = (
    patch: Partial<{
      caseSensitive: boolean;
      wholeWord: boolean;
      includeTitles: boolean;
    }>,
  ) => {
    patchEditTool({
      ...patch,
      currentOccurrenceKey: null,
      skippedKeys: [],
      skipsResetChapter: null,
    });
  };

  return (
    <div className={styles.findToggleBar} role="group" aria-label={t('edit.findOptionsAria')}>
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.caseSensitive')}
        pressed={caseSensitive}
        title={t('edit.caseSensitive')}
        testId="find-case-sensitive"
        onClick={() => toggle({ caseSensitive: !caseSensitive })}
      >
        Aa
      </QButton>
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.wholeWord')}
        pressed={wholeWord}
        title={t('edit.wholeWord')}
        testId="find-whole-word"
        onClick={() => toggle({ wholeWord: !wholeWord })}
      >
        ab
      </QButton>
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.includeTitles')}
        icon={<Type aria-hidden="true" />}
        pressed={includeTitles}
        title={t('edit.includeTitles')}
        testId="find-include-titles"
        onClick={() => toggle({ includeTitles: !includeTitles })}
      />
    </div>
  );
}
