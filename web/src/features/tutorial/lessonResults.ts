import type { MessageKey } from '@/i18n';
import type { RowProgress, StepId, TutorialStep } from './steps';

const outcomes = {
  spreads: 'tutorial.result.spreads',
  edit: 'tutorial.result.edit',
  typeset: 'tutorial.result.typeset',
  inspect: 'tutorial.result.inspect',
  impose: 'tutorial.result.impose',
  export: 'tutorial.result.export',
  search: 'tutorial.result.search',
} as const satisfies Record<StepId, MessageKey>;

function checkpoint(row: string): MessageKey | null {
  switch (row) {
    case 'edit.fixParagraph': return 'tutorial.result.saved';
    case 'inspect.showBreak': return 'tutorial.result.break';
    case 'inspect.compileRestored': return 'tutorial.result.restored';
    default: return null;
  }
}

/** A single change can earn several rows, e.g. compiling with the next section already open.
 * A refresh can briefly withdraw and restore proof of an edit. Acknowledged results stay read. */
export function lessonResult(
  step: TutorialStep,
  progress: RowProgress,
  reviewedThrough = progress.latched,
): MessageKey | null {
  if (progress.latched === step.rows.length) return outcomes[step.id];
  for (let i = progress.latched - 1; i >= reviewedThrough; i--) {
    if (progress.skipped.includes(i)) continue;
    const result = checkpoint(step.rows[i].id);
    if (result) return result;
  }
  return null;
}
