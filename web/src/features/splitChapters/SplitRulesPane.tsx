import { useEffect, useRef, useState } from 'react';
import type { FormatBreakSignal } from '@/client/types';
import reviewStyles from '@/features/editReview/EditReview.module.css';
import { useI18n } from '@/i18n';
import { chapterBreakRuleKind } from '@/state/store/helpers';
import type { ChapterBreakRuleKind } from '@/state/store/types';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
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

/**
 * A prefix or pattern field with its case switch. It keeps what the reader types and hands it on
 * after a pause; the case switch and leaving the field hand on the latest text at once, so a
 * draft is never lost or sent stale. A draft never lands in a book opened after it was typed.
 */
function RuleTextField({
  label,
  value,
  caseSensitive,
  fault,
  testId,
  onCommit,
}: {
  label: string;
  value: string;
  caseSensitive: boolean;
  fault?: string;
  testId: string;
  onCommit: (text: string, caseSensitive: boolean) => void;
}) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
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
  // The book the draft was typed in.
  const typedGenRef = useRef(store.getState().projectGen);
  const commit = (text: string, nextCase = caseSensitive) => {
    setCommitted(text);
    onCommit(text, nextCase);
  };
  const latestRef = useRef({ draft, committed, caseSensitive, onCommit, commit });
  useEffect(() => {
    latestRef.current = { draft, committed, caseSensitive, onCommit, commit };
  });
  useEffect(() => {
    if (draft === committed) return;
    const timer = window.setTimeout(() => {
      if (typedGenRef.current === store.getState().projectGen) latestRef.current.commit(draft);
    }, TEXT_RULE_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [draft, committed, store]);
  // Leaving the pane (phone Back, closing the tool) inside the pause still keeps the typing.
  useEffect(
    () => () => {
      const latest = latestRef.current;
      if (latest.draft !== latest.committed && typedGenRef.current === store.getState().projectGen) {
        latest.onCommit(latest.draft, latest.caseSensitive);
      }
    },
    [store],
  );
  const commitNow = () => {
    if (draft !== committed) commit(draft);
  };
  return (
    <div className={styles.ruleTextRow}>
      <QInput
        label={label}
        value={draft}
        testId={testId}
        invalid={!!fault}
        ariaDescribedBy={fault && 'split-pattern-note'}
        onChange={(text) => {
          typedGenRef.current = store.getState().projectGen;
          setDraft(text);
        }}
        onEnter={commitNow}
        onBlur={commitNow}
      />
      <QButton
        variant="secondary"
        size="xs"
        ariaLabel={t('edit.caseSensitive')}
        pressed={caseSensitive}
        title={t('edit.caseSensitive')}
        testId="split-case-sensitive"
        onClick={() => commit(draft, !caseSensitive)}
      >
        Aa
      </QButton>
    </div>
  );
}

/** The proofing dialog keeps each rule's input when the reader switches rules or folds them. */
export function SplitRulesPane({ fault }: { fault?: string }) {
  const { t } = useI18n();
  const {
    rule,
    rulesByKind,
    maxChars,
    includeHeadings,
    maxCharsBound,
    textMatches,
    setSplitRule,
    setSplitMaxChars,
    setSplitIncludeHeadings,
  } = useStudioShallow((s) => ({
    rule: s.splitTool.rule,
    rulesByKind: s.splitTool.rulesByKind,
    maxChars: s.splitTool.maxChars,
    includeHeadings: s.splitTool.includeHeadings,
    maxCharsBound: s.structure?.bounds.chapter_split.max_chars,
    textMatches: s.structure?.bounds.chapter_split.text_matches,
    setSplitRule: s.setSplitRule,
    setSplitMaxChars: s.setSplitMaxChars,
    setSplitIncludeHeadings: s.setSplitIncludeHeadings,
  }));

  const kind = chapterBreakRuleKind(rule);
  const pickKind = (next: ChapterBreakRuleKind) => {
    if (next !== kind) setSplitRule(rulesByKind[next] ?? defaultRule(next));
  };

  let options = null;
  if (typeof rule !== 'string' && 'starts_with' in rule) {
    options = (
      <RuleTextField
        key="prefix"
        label={t('chapterSplit.prefixLabel')}
        value={rule.starts_with.prefix}
        caseSensitive={rule.starts_with.case_sensitive ?? false}
        testId="split-rule-prefix"
        onCommit={(prefix, caseSensitive) => setSplitRule({ starts_with: { prefix, case_sensitive: caseSensitive } })}
      />
    );
  } else if (typeof rule !== 'string' && 'regex' in rule) {
    options = (
      <RuleTextField
        key="pattern"
        label={t('chapterSplit.rule.regex')}
        value={rule.regex.pattern}
        caseSensitive={rule.regex.case_sensitive ?? false}
        testId="split-rule-pattern"
        fault={fault}
        onCommit={(pattern, caseSensitive) => setSplitRule({ regex: { pattern, case_sensitive: caseSensitive } })}
      />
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
      className={`${reviewStyles.rulesPane} ${reviewStyles.splitRules}`}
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
      {kind !== 'regex' && <p className={styles.ruleHint}>{t(RULE_HINTS[kind])}</p>}
      {options}
      {kind === 'regex' && (
        <p
          id="split-pattern-note"
          className={`${reviewStyles.findNote} ${styles.patternNote}`}
          role="status"
          data-fault={fault ? '' : undefined}
          data-testid="split-pattern-note"
        >
          {fault ?? t(RULE_HINTS.regex)}
        </p>
      )}
      {maxCharsBound && textMatches && readsBlockText(rule, textMatches) && (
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
