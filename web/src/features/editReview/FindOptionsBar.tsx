import { Type } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { QButton, QCheckbox } from '@/ui';
import { useStudioShallow } from '@/state/studioStore';
import { changedFind } from './editReviewModel';
import styles from './EditReview.module.css';

export function FindOptionsBar() {
  const { t } = useI18n();
  const {
    caseSensitive,
    wholeWord,
    regex,
    includeTitles,
    patchEditTool,
  } = useStudioShallow((s) => ({
    caseSensitive: s.editTool.caseSensitive,
    wholeWord: s.editTool.wholeWord,
    regex: s.editTool.regex,
    includeTitles: s.editTool.includeTitles,
    patchEditTool: s.patchEditTool,
  }));

  return (
    <div className={styles.findToggleBar} role="group" aria-label={t('edit.findOptionsAria')}>
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.caseSensitive')}
        pressed={caseSensitive}
        title={t('edit.caseSensitive')}
        testId="find-case-sensitive"
        onClick={() => patchEditTool(changedFind({ caseSensitive: !caseSensitive }))}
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
        onClick={() => patchEditTool(changedFind({ wholeWord: !wholeWord }))}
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
        onClick={() => patchEditTool(changedFind({ includeTitles: !includeTitles }))}
      />
      <span className={styles.findRegex}>
        <QCheckbox
          label={t('edit.regex')}
          checked={regex}
          testId="find-regex"
          onChange={(regex) => patchEditTool(changedFind({ regex }))}
        />
        <span aria-hidden="true">.*</span>
      </span>
    </div>
  );
}
