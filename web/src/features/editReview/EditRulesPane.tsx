import { Quote, Replace } from '@/ui/icons';
import { useMemo } from 'react';
import type { SmartRule } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QCheckbox, QInput, QSectionHeading } from '@/ui';
import { canLimitToChapter, formatRulePair, SMART_RULES, visibleWhitespace } from './editReviewModel';
import { FindOptionsBar } from './FindOptionsBar';
import styles from './EditReview.module.css';

/**
 * Rules & Find controls mounted inside `LeftPane` (desktop 3-column proofing)
 * or inline inside `EditReviewBody` (compact phone sheets).
 */
export function EditRulesPane({ mode }: { mode: 'smart' | 'find' }) {
  const { t, formatNumber } = useI18n();
  const { editTool, noChapterSelected, patchEditTool } = useStudioShallow((s) => ({
    editTool: s.editTool,
    noChapterSelected: !s.editTool.currentChapterOnly && !canLimitToChapter(s),
    patchEditTool: s.patchEditTool,
  }));

  const enabledSet = useMemo(() => new Set(editTool.enabledRules), [editTool.enabledRules]);
  const hasSkipped = editTool.skippedKeys.length > 0;
  const allRulesChecked = enabledSet.size === SMART_RULES.length && !hasSkipped;
  const someRulesChecked =
    (enabledSet.size > 0 && enabledSet.size < SMART_RULES.length) ||
    (enabledSet.size === SMART_RULES.length && hasSkipped);

  if (mode === 'smart') {
    const totalSmart = SMART_RULES.reduce(
      (sum, r) => sum + (enabledSet.has(r) ? (editTool.smartByRule[r] ?? 0) : 0),
      0,
    );
    const activeIncluded = Math.max(0, totalSmart - editTool.skippedKeys.length);

    return (
      <section className={styles.rulesPane} aria-label={t('edit.rulesHeading')} data-testid="edit-rules-pane">
        <QSectionHeading icon={<Quote size={13} />} label={t('edit.rulesHeading')} />
        <div className={styles.rulesScroll}>
          <div
            className={`${styles.ruleRow} ${editTool.activeRuleFilter === 'all' ? styles.ruleRowActive : ''}`}
            data-testid="smart-rule-all"
          >
            <span className={styles.ruleCheckWrap}>
              <QCheckbox
                label={t('edit.rulesAll')}
                checked={allRulesChecked}
                indeterminate={someRulesChecked}
                onChange={(checked) => {
                  patchEditTool({
                    enabledRules: checked ? [...SMART_RULES] : [],
                    skippedKeys: [],
                    skipsResetChapter: null,
                  });
                }}
              />
            </span>
            <span />
            <span className={styles.ruleCount}>
              {hasSkipped
                ? `${formatNumber(activeIncluded, 0)}/${formatNumber(totalSmart, 0)}`
                : formatNumber(totalSmart, 0)}
            </span>
          </div>

          {SMART_RULES.map((rule) => {
            const count = editTool.smartByRule[rule] ?? 0;
            const enabled = enabledSet.has(rule);
            const active = editTool.activeRuleFilter === rule;
            const pair = formatRulePair(rule, editTool.smartRuleExamples);
            return (
              <div
                key={rule}
                className={`${styles.ruleRow} ${active ? styles.ruleRowActive : ''} ${
                  !enabled || count === 0 ? styles.ruleRowMuted : ''
                }`}
              >
                <span className={styles.ruleCheckWrap}>
                  <QCheckbox
                    label={t(`edit.rule.${rule}`)}
                    hideLabel
                    checked={enabled}
                    testId={`smart-rule-${rule}`}
                    onChange={(on) => {
                      const nextRules: SmartRule[] = on
                        ? SMART_RULES.filter((r) => r === rule || enabledSet.has(r))
                        : SMART_RULES.filter((r) => r !== rule && enabledSet.has(r));
                      patchEditTool({
                        enabledRules: nextRules,
                        skippedKeys: [],
                        skipsResetChapter: null,
                      });
                    }}
                  />
                  <button
                    type="button"
                    className={styles.ruleFilterBtn}
                    aria-pressed={active}
                    data-testid={`smart-rule-filter-${rule}`}
                    data-q-tip={`${pair.before} → ${pair.after}`}
                    onClick={() =>
                      patchEditTool({
                        activeRuleFilter: active ? 'all' : rule,
                      })
                    }
                  >
                    {t(`edit.rule.${rule}`)}
                  </button>
                </span>
                <span className={styles.rulePair} aria-hidden="true">
                  <span className={styles.glyphBoxBefore}>{pair.before}</span>
                  <span className={styles.changeArrow}>→</span>
                  <span className={styles.glyphBoxAfter}>{pair.after}</span>
                </span>
                <span className={styles.ruleCount}>{formatNumber(count, 0)}</span>
              </div>
            );
          })}
        </div>

        <div className={styles.rulesFooter}>
          <QCheckbox
            label={t('edit.scopeCurrentChapter')}
            checked={editTool.currentChapterOnly}
            disabled={noChapterSelected}
            title={noChapterSelected ? t('edit.tip.pickChapterFirst') : undefined}
            testId="smart-scope-current"
            onChange={(checked) =>
              patchEditTool({
                currentChapterOnly: checked,
                skippedKeys: [],
                skipsResetChapter: null,
              })
            }
          />
        </div>
      </section>
    );
  }

  return (
    <section className={styles.rulesPane} aria-label={t('edit.findReplace')} data-testid="edit-rules-pane">
      <QSectionHeading icon={<Replace size={13} />} label={t('edit.findReplace')} />
      <div className={styles.findRuleCard}>
        <div
          className={styles.findPreviewRow}
          aria-busy={editTool.scanPending ? true : undefined}
          data-testid="find-rule-preview"
        >
          {editTool.findScannedQuery ? (
            <span className={styles.findPreviewPair}>
              <span
                className={`${styles.findPreviewChip} ${styles.findPreviewChipDel}`}
                data-q-user-text=""
              >
                {visibleWhitespace(editTool.findScannedQuery)}
              </span>
              <span className={styles.changeArrow} aria-hidden="true">
                →
              </span>
              <span
                className={`${styles.findPreviewChip} ${styles.findPreviewChipIns}`}
                data-q-user-text=""
              >
                {visibleWhitespace(editTool.findScannedReplacement)}
              </span>
            </span>
          ) : (
            <span className={styles.findPreviewEmpty}>{t('edit.findPlaceholder')}</span>
          )}
          {editTool.findTotalCount !== null && editTool.findScannedQuery && (
            <span className={styles.ruleCount}>{formatNumber(editTool.findTotalCount, 0)}</span>
          )}
        </div>

        <div className={styles.findInputsStack}>
          <QInput
            label={t('edit.findLabel')}
            value={editTool.findQuery}
            placeholder={t('edit.findPlaceholder')}
            testId="input-find-text"
            onChange={(val) =>
              patchEditTool({
                findQuery: val,
                skippedKeys: [],
                skipsResetChapter: null,
              })
            }
          />
          <QInput
            label={t('edit.replaceLabel')}
            value={editTool.replaceText}
            placeholder={t('edit.replacePlaceholder')}
            testId="input-replace-text"
            onChange={(val) =>
              patchEditTool({
                replaceText: val,
                skippedKeys: [],
                skipsResetChapter: null,
              })
            }
          />
        </div>

        <FindOptionsBar />
      </div>
    </section>
  );
}
