import { useEffect, useRef, useState } from 'react';
import type { ChapterBreakRule, FormatBreakSignal } from '@/client/types';
import reviewStyles from '@/features/editReview/EditReview.module.css';
import { useI18n } from '@/i18n';
import { chapterBreakRuleKind } from '@/state/store/helpers';
import type { ChapterBreakRuleKind } from '@/state/store/types';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QInput, QNumberInput, QSegmentedControl, QSelect, QSwitch, QToggleChip } from '@/ui';
import {
  defaultRule,
  HEADING_LEVELS,
  readsBlockText,
  RULE_HINTS,
  RULE_KINDS,
  RULE_LABELS,
  SIGNAL_LABELS,
} from './splitChaptersModel';
import styles from './SplitChapters.module.css';

/** Typing pauses this long before a prefix or pattern rescans; Enter and blur rescan at once. */
const TEXT_RULE_DEBOUNCE_MS = 300;

/** A prefix or pattern field that keeps what the reader types and hands it on after a pause. */
function RuleTextField({
  label,
  value,
  testId,
  onCommit,
}: {
  label: string;
  value: string;
  testId: string;
  onCommit: (value: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  const [committed, setCommitted] = useState(value);
  const [shown, setShown] = useState(value);
  // Another control changed the rule: show its text. Our own commit arriving keeps newer typing.
  if (shown !== value) {
    setShown(value);
    if (value !== committed) {
      setDraft(value);
      setCommitted(value);
    }
  }
  const commit = (text: string) => {
    setCommitted(text);
    onCommit(text);
  };
  const commitRef = useRef(commit);
  useEffect(() => {
    commitRef.current = commit;
  });
  useEffect(() => {
    if (draft === committed) return;
    const timer = window.setTimeout(() => commitRef.current(draft), TEXT_RULE_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [draft, committed]);
  const commitNow = () => {
    if (draft !== committed) commit(draft);
  };
  return (
    <QInput
      label={label}
      value={draft}
      testId={testId}
      onChange={setDraft}
      onEnter={commitNow}
      onBlur={commitNow}
    />
  );
}

/**
 * Split Chapters rules: which blocks open a chapter, and how much of a block the text rules
 * read. Mounted in `LeftPane` on desktop and in the phone Rules sub-view; every change rescans
 * through the store.
 */
export function SplitRulesPane() {
  const { t } = useI18n();
  const {
    rule,
    rulesByKind,
    maxChars,
    includeHeadings,
    maxCharsBound,
    setSplitRule,
    setSplitMaxChars,
    setSplitIncludeHeadings,
  } = useStudioShallow((s) => ({
    rule: s.splitTool.rule,
    rulesByKind: s.splitTool.rulesByKind,
    maxChars: s.splitTool.maxChars,
    includeHeadings: s.splitTool.includeHeadings,
    maxCharsBound: s.structure?.bounds.chapter_split.max_chars,
    setSplitRule: s.setSplitRule,
    setSplitMaxChars: s.setSplitMaxChars,
    setSplitIncludeHeadings: s.setSplitIncludeHeadings,
  }));

  const kind = chapterBreakRuleKind(rule);
  const pickKind = (next: ChapterBreakRuleKind) => {
    if (next !== kind) setSplitRule(rulesByKind[next] ?? defaultRule(next));
  };
  const caseToggle = (caseSensitive: boolean, toggle: (next: boolean) => ChapterBreakRule) => (
    <QButton
      variant="secondary"
      size="xs"
      ariaLabel={t('edit.caseSensitive')}
      pressed={caseSensitive}
      title={t('edit.caseSensitive')}
      testId="split-case-sensitive"
      onClick={() => setSplitRule(toggle(!caseSensitive))}
    >
      Aa
    </QButton>
  );

  let options = null;
  if (typeof rule !== 'string' && 'starts_with' in rule) {
    const { prefix, case_sensitive: caseSensitive = false } = rule.starts_with;
    options = (
      <div className={styles.ruleTextRow}>
        <RuleTextField
          key="prefix"
          label={t('chapterSplit.prefixLabel')}
          value={prefix}
          testId="split-rule-prefix"
          onCommit={(next) => setSplitRule({ starts_with: { prefix: next, case_sensitive: caseSensitive } })}
        />
        {caseToggle(caseSensitive, (next) => ({ starts_with: { prefix, case_sensitive: next } }))}
      </div>
    );
  } else if (typeof rule !== 'string' && 'regex' in rule) {
    const { pattern, case_sensitive: caseSensitive = false } = rule.regex;
    options = (
      <div className={styles.ruleTextRow}>
        <RuleTextField
          key="pattern"
          label={t('chapterSplit.rule.regex')}
          value={pattern}
          testId="split-rule-pattern"
          onCommit={(next) => setSplitRule({ regex: { pattern: next, case_sensitive: caseSensitive } })}
        />
        {caseToggle(caseSensitive, (next) => ({ regex: { pattern, case_sensitive: next } }))}
      </div>
    );
  } else if (typeof rule !== 'string' && 'headings' in rule) {
    const levels = rule.headings.levels ?? [];
    options = (
      <div className={styles.levelChips} role="group" aria-label={t('chapterSplit.levels')}>
        {HEADING_LEVELS.map((level) => (
          <QToggleChip
            key={level}
            label={t('chapterSplit.levelAria', { level })}
            glyph={`H${level}`}
            pressed={levels.includes(level)}
            testId={`split-rule-level-${level}`}
            onChange={(on) => {
              const next = HEADING_LEVELS.filter((l) => (l === level ? on : levels.includes(l)));
              setSplitRule({ headings: next.length > 0 ? { levels: next } : {} });
            }}
          />
        ))}
      </div>
    );
  } else if (typeof rule !== 'string' && 'format' in rule) {
    options = (
      <QSegmentedControl<FormatBreakSignal>
        ariaLabel={t('chapterSplit.rule.format')}
        value={rule.format.signal}
        testId="split-rule-signal"
        options={(Object.keys(SIGNAL_LABELS) as FormatBreakSignal[]).map((signal) => ({
          value: signal,
          label: t(SIGNAL_LABELS[signal]),
          testId: `split-rule-signal-${signal}`,
        }))}
        onChange={(signal) => setSplitRule({ format: { signal } })}
      />
    );
  }

  return (
    <section
      className={reviewStyles.rulesPane}
      aria-label={t('edit.rulesHeading')}
      data-q-slot="edit-rules"
      data-testid="split-rules-pane"
    >
      <QSelect<ChapterBreakRuleKind>
        label={t('chapterSplit.findBy')}
        value={kind}
        testId="split-rule-kind"
        options={RULE_KINDS.map((k) => ({ value: k, label: t(RULE_LABELS[k]) }))}
        onChange={pickKind}
      />
      <p className={styles.ruleHint}>{t(RULE_HINTS[kind])}</p>
      {options}
      {readsBlockText(rule) && maxCharsBound && (
        <div className={styles.ruleLimits}>
          <QNumberInput
            label={t('chapterSplit.maxLength')}
            value={maxChars ?? maxCharsBound.default}
            min={maxCharsBound.min}
            max={maxCharsBound.max}
            integer
            unit={t('errors.field.characters')}
            title={t('chapterSplit.maxLengthTip')}
            testId="split-max-chars"
            onChange={setSplitMaxChars}
          />
          <QSwitch
            label={t('chapterSplit.includeHeadings')}
            checked={includeHeadings}
            testId="split-include-headings"
            onChange={setSplitIncludeHeadings}
          />
        </div>
      )}
    </section>
  );
}
