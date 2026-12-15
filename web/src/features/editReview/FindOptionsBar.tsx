import { Type } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { QButton } from '@/ui';
import { useStudioShallow } from '@/state/studioStore';
import { findNoEffectCase, findNoEffectWholeWord } from './editReviewModel';
import styles from './EditReview.module.css';

export interface FindOptionsBarProps {
  /** Optional callback fired whenever an option toggle changes (e.g. reset Quick Find match index). */
  onOptionChange?: () => void;
}

/**
 * Shared Find & Replace option toggles (`Aa`, `ab`, `T`) mounted in both
 * `QuickFindBar` and `EditRulesPane` so option toggles and skip-reset rules never diverge.
 */
export function FindOptionsBar({ onOptionChange }: FindOptionsBarProps) {
  const { t } = useI18n();
  const {
    findQuery,
    caseSensitive,
    wholeWord,
    includeTitles,
    patchEditTool,
  } = useStudioShallow((s) => ({
    findQuery: s.editTool.findQuery,
    caseSensitive: s.editTool.caseSensitive,
    wholeWord: s.editTool.wholeWord,
    includeTitles: s.editTool.includeTitles,
    patchEditTool: s.patchEditTool,
  }));

  const noCaseEffect = findNoEffectCase(findQuery);
  const noWholeWordEffect = findNoEffectWholeWord(findQuery);

  const toggle = (
    patch: Partial<{
      caseSensitive: boolean;
      wholeWord: boolean;
      includeTitles: boolean;
    }>,
  ) => {
    patchEditTool({
      ...patch,
      skippedKeys: [],
      skipsResetChapter: null,
    });
    onOptionChange?.();
  };

  return (
    <div className={styles.findToggleBar} role="group" aria-label={t('edit.findOptionsAria')}>
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.caseSensitive')}
        pressed={caseSensitive}
        disabled={noCaseEffect}
        title={noCaseEffect ? t('edit.tip.noEffectCase') : t('edit.caseSensitive')}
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
        disabled={noWholeWordEffect}
        title={noWholeWordEffect ? t('edit.tip.noEffectWholeWord') : t('edit.wholeWord')}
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
