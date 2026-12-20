import { useMemo } from 'react';
import type { SmartRule } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QCheckbox, QInput } from '@/ui';
import { formatRulePair, SMART_RULES, visibleWhitespace } from './editReviewModel';
import { FindOptionsBar } from './FindOptionsBar';
import styles from './EditReview.module.css';

/**
 * Rules & Find controls mounted inside `LeftPane` (desktop 3-column proofing)
 * or inline inside `TextDiffReviewBody` (compact phone sheets).
 */
export function EditRulesPane({ tool }: { tool: 'smart' | 'find' }) {
  const { t, formatNumber } = useI18n();
  const { editTool, patchEditTool } = useStudioShallow((s) => ({
    editTool: s.editTool,
    patchEditTool: s.patchEditTool,
  }));

  const enabledSet = useMemo(() => new Set(editTool.enabledRules), [editTool.enabledRules]);
  const hasSkipped = editTool.skippedKeys.length > 0;
  const allRulesChecked = enabledSet.size === SMART_RULES.length && !hasSkipped;
  const someRulesChecked =
    (enabledSet.size > 0 && enabledSet.size < SMART_RULES.length) ||
    (enabledSet.size === SMART_RULES.length && hasSkipped);

  if (tool === 'smart') {
    const selectRules = (enabledRules: SmartRule[]) =>
      patchEditTool({
        enabledRules,
        currentOccurrenceKey: null,
        skippedKeys: [],
        skipsResetChapter: null,
      });
    const totalSmart = SMART_RULES.reduce(
      (sum, r) => sum + (enabledSet.has(r) ? (editTool.smartByRule[r] ?? 0) : 0),
      0,
    );
    const activeIncluded = Math.max(0, totalSmart - editTool.skippedKeys.length);

    return (
      <section className={styles.rulesPane} aria-label={t('edit.rulesHeading')} data-q-slot="edit-rules" data-testid="edit-rules-pane">
        <div className={styles.rulesScroll}>
          <div
            className={`${styles.ruleRow} ${allRulesChecked ? styles.ruleRowActive : ''}`}
            data-testid="smart-rule-all"
          >
            <span className={styles.ruleCheckWrap}>
              <QCheckbox
                label={t('edit.rulesAll')}
                checked={allRulesChecked}
                indeterminate={someRulesChecked}
                onChange={(checked) => selectRules(checked ? [...SMART_RULES] : [])}
              />
            </span>
            <span className={styles.ruleCount}>
              {hasSkipped
                ? `${formatNumber(activeIncluded, 0)}/${formatNumber(totalSmart, 0)}`
                : formatNumber(totalSmart, 0)}
            </span>
          </div>

          {SMART_RULES.map((rule) => {
            const count = editTool.smartByRule[rule] ?? 0;
            const enabled = enabledSet.has(rule);
            const active = enabled && enabledSet.size === 1;
            const label = t(`edit.rule.${rule}`);
            const only = t('edit.onlyRule', { rule: label });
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
                    label={label}
                    hideLabel
                    checked={enabled}
                    testId={`smart-rule-${rule}`}
                    onChange={(on) => {
                      selectRules(SMART_RULES.filter((r) => r === rule ? on : enabledSet.has(r)));
                    }}
                  />
                  <button
                    type="button"
                    className={styles.ruleFilterBtn}
                    aria-pressed={active}
                    data-testid={`smart-rule-filter-${rule}`}
                    aria-label={only}
                    data-q-tip={only}
                    onClick={() => { if (!active) selectRules([rule]); }}
                  >
                    {label}
                  </button>
                </span>
                <span className={styles.rulePair} aria-hidden="true">
                  <span className={styles.glyphBoxBefore}>{pair.before}</span>
                  <span className={styles.changeArrow}>→</span>
                  <span className={styles.glyphBoxAfter}>{pair.after}</span>
                </span>
                <span className={styles.ruleCount}>{enabled && formatNumber(count, 0)}</span>
              </div>
            );
          })}
        </div>
      </section>
    );
  }

  return (
    <section className={styles.rulesPane} aria-label={t('edit.findReplace')} data-q-slot="edit-rules" data-testid="edit-rules-pane">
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
