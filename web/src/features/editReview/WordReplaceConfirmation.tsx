import { useEffect } from 'react';
import type { ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, QPendingSpinner, useSingleFlightDryRun } from '@/ui';
import { ArrowRight, FindReplace } from '@/ui/icons';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import { keyOf } from './editReviewModel';
import styles from './ReviewWords.module.css';

/** A case-insensitive match can already have the requested spelling. Count actual edits in scope. */
export function WordReplaceConfirmation({ options, total, onCancel, onApply }: {
  options: ReplaceTextOptions;
  total: number;
  onCancel: () => void;
  onApply: () => void;
}) {
  const { t, tp, formatNumber } = useI18n();
  const { projectGen, version, scope, bookId, replaceText, fixReviewWord } = useStudioShallow((s) => ({
    projectGen: s.projectGen, scope: s.editTool.scope, bookId: s.activeVolumeId,
    version: s.structure?.state_version,
    replaceText: s.replaceText, fixReviewWord: s.fixReviewWord,
  }));
  const { data, run, error } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async (request: ReplaceTextOptions) => {
      const report = await replaceText({ ...request, dryRun: true, samples: { offset: 0, limit: 1 } });
      if (!report || !request.skip?.length) return { report, canInspect: false };
      // Find counts each placement of a shared caption. Extra placements shift the skip ordinals.
      const search = await replaceText({
        ...request, dryRun: true, captionPlacements: true, skip: undefined, replace: undefined, samples: { limit: 0 },
      });
      return {
        report,
        canInspect: search?.state_version === report.state_version && search.matches === report.matches + request.skip.length,
      };
    },
  });
  useEffect(() => { run(options); }, [options, run]);
  const report = data?.report;
  // The group label may already equal the draft. Show the first actual edit, even on a later page.
  const original = report?.samples[0]?.segments?.find((segment) => segment.ordinal != null)?.text;
  const valid = report && report.state_version === version && version === options.expectedStateVersion &&
    report.matches === total && (!report.replacements || !!original);
  const extra = options.skip ?? [];
  const scopeName = scope === 'book' ? t('edit.scopeBook', { id: bookId })
    : t(scope === 'chapter' ? 'edit.scopeCurrentChapter' : 'edit.scopeManuscript');
  const count = formatNumber(total, 0);
  const title = t('words.replaceAllConfirmTitle', { count });
  return (
    <QDialog open confirm size="sm" title={title} onOpenChange={(open) => { if (!open) onCancel(); }}
      description={t('common.colonPair', { a: t('edit.scope'), b: scopeName })}
      testId="word-replace-confirm" footer={<>
        <QButton dialogDismiss onClick={onCancel} testId="word-cancel-all">{t('common.cancel')}</QButton>
        <QButton variant="primary" agentConfirm={title} testId="word-confirm-all"
          disabled={!valid || !report.replacements} onClick={onApply}>
          {valid ? tp('edit.applyChangesCount', report.replacements) : t('common.apply')}
        </QButton>
      </>}>
      {valid && original && (
        <div className={styles.confirmPair} data-agent-watch="">
          <span className="q-sr-only">{t('words.replaceAllConfirmBody', { word: original, replacement: options.replace ?? '' })}</span>
          <bdi aria-hidden="true">{original}</bdi>
          <span className={styles.confirmTarget} aria-hidden="true">
            <ArrowRight />
            <bdi><strong>{options.replace}</strong></bdi>
          </span>
        </div>
      )}
      {valid && !report.replacements && <span role="status">{t('edit.noChanges')}</span>}
      {valid && extra.length > 0 && (
        <div className={styles.outsideReview}>
          <span>{tp('words.outsideReview', extra.length)}</span>
          {data.canInspect && (
            <QButton variant="ghost" size="sm" icon={<FindReplace size={14} />} testId="word-review-in-find"
              onClick={() => fixReviewWord(options.find, options.replace ?? '', {
                version: report.state_version, skippedKeys: extra.map(keyOf),
              })}>
              {t('words.reviewInFind')}
            </QButton>
          )}
        </div>
      )}
      {error || (data && !valid) ? <QFieldNote className={styles.error} text={t('words.scanError')} />
        : <QPendingSpinner pending={!data} variant="inline" label={t('common.loading')} />}
    </QDialog>
  );
}
