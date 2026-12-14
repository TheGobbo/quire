import { FileText, Type } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { canLimitToChapter, findNoEffectCase, findNoEffectWholeWord } from './editReviewModel';
import styles from './EditReview.module.css';

export interface FindOptionsBarProps {
  /** Optional callback fired whenever an option toggle changes (e.g. reset Quick Find match index). */
  onOptionChange?: () => void;
}

/**
 * Shared Find & Replace option toggles (`Aa`, `ab`, `T`, current chapter) mounted in both
 * `QuickFindBar` and `EditRulesPane` so option toggles and skip-reset rules never diverge.
 */
export function FindOptionsBar({ onOptionChange }: FindOptionsBarProps) {
  const { t } = useI18n();
  const {
    findQuery,
    caseSensitive,
    wholeWord,
    includeTitles,
    currentChapterOnly,
    noChapterSelected,
    patchEditTool,
  } = useStudioShallow((s) => ({
    findQuery: s.editTool.findQuery,
    caseSensitive: s.editTool.caseSensitive,
    wholeWord: s.editTool.wholeWord,
    includeTitles: s.editTool.includeTitles,
    currentChapterOnly: s.editTool.currentChapterOnly,
    noChapterSelected: !s.editTool.currentChapterOnly && !canLimitToChapter(s),
    patchEditTool: s.patchEditTool,
  }));

  const noCaseEffect = findNoEffectCase(findQuery);
  const noWholeWordEffect = findNoEffectWholeWord(findQuery);

  const toggle = (
    patch: Partial<{
      caseSensitive: boolean;
      wholeWord: boolean;
      includeTitles: boolean;
      currentChapterOnly: boolean;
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
      <button
        type="button"
        className={styles.findToggleBtn}
        aria-label={t('edit.caseSensitive')}
        aria-pressed={caseSensitive}
        aria-disabled={noCaseEffect ? 'true' : undefined}
        data-q-tip={noCaseEffect ? t('edit.tip.noEffectCase') : t('edit.caseSensitive')}
        data-testid="find-case-sensitive"
        onClick={() => {
          if (noCaseEffect) return;
          toggle({ caseSensitive: !caseSensitive });
        }}
      >
        Aa
      </button>
      <button
        type="button"
        className={styles.findToggleBtn}
        aria-label={t('edit.wholeWord')}
        aria-pressed={wholeWord}
        aria-disabled={noWholeWordEffect ? 'true' : undefined}
        data-q-tip={noWholeWordEffect ? t('edit.tip.noEffectWholeWord') : t('edit.wholeWord')}
        data-testid="find-whole-word"
        onClick={() => {
          if (noWholeWordEffect) return;
          toggle({ wholeWord: !wholeWord });
        }}
      >
        ab
      </button>
      <button
        type="button"
        className={styles.findToggleBtn}
        aria-label={t('edit.includeTitles')}
        aria-pressed={includeTitles}
        data-q-tip={t('edit.includeTitles')}
        data-testid="find-include-titles"
        onClick={() => toggle({ includeTitles: !includeTitles })}
      >
        <Type size={13} aria-hidden="true" />
      </button>
      <button
        type="button"
        className={styles.findToggleBtn}
        aria-label={t('edit.scopeCurrentChapter')}
        aria-pressed={currentChapterOnly}
        aria-disabled={noChapterSelected ? 'true' : undefined}
        data-q-tip={
          noChapterSelected ? t('edit.tip.pickChapterFirst') : t('edit.scopeCurrentChapter')
        }
        data-testid="find-scope-current"
        onClick={() => {
          if (noChapterSelected) return;
          toggle({ currentChapterOnly: !currentChapterOnly });
        }}
      >
        <FileText size={13} aria-hidden="true" />
      </button>
    </div>
  );
}
