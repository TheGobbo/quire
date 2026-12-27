import { useEffect } from 'react';
import type { ReplaceTextOptions } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, QPendingSpinner, useSingleFlightDryRun } from '@/ui';
import { QFieldNote } from '@/ui/options/QOptionsFieldNote';
import styles from './ReviewWords.module.css';

/** A case-insensitive match can already have the requested spelling. Count actual edits in scope. */
export function WordReplaceConfirmation({ options, total, onCancel, onApply }: {
  options: ReplaceTextOptions;
  total: number;
  onCancel: () => void;
  onApply: () => void;
}) {
  const { t, tp, formatNumber } = useI18n();
  const { projectGen, scope, bookId, replaceText } = useStudioShallow((s) => ({
    projectGen: s.projectGen, scope: s.editTool.scope, bookId: s.activeVolumeId, replaceText: s.replaceText,
  }));
  const { data, run, error } = useSingleFlightDryRun({
    generation: projectGen,
    execute: async (request: ReplaceTextOptions) => ({
      report: await replaceText({ ...request, dryRun: true, samples: { offset: 0, limit: 1 } }),
    }),
  });
  useEffect(() => { run(options); }, [options, run]);
  const report = data?.report;
  // The group label may already equal the draft. Show the first actual edit, even on a later page.
  const original = report?.samples[0]?.segments?.find((segment) => segment.ordinal != null)?.text;
  const valid = report && report.state_version === options.expectedStateVersion && report.matches === total &&
    (!report.replacements || !!original);
  const scopeName = scope === 'book' ? t('edit.scopeBook', { id: bookId })
    : t(scope === 'chapter' ? 'edit.scopeCurrentChapter' : 'edit.scopeManuscript');
  const count = formatNumber(total, 0);
  const title = t('words.replaceAllConfirmTitle', { count });
  return (
    <QDialog open confirm size="sm" title={title} onOpenChange={(open) => { if (!open) onCancel(); }}
      testId="word-replace-confirm" footer={<>
        <QButton dialogDismiss onClick={onCancel} testId="word-cancel-all">{t('common.cancel')}</QButton>
        <QButton variant="primary" agentConfirm={title} testId="word-confirm-all"
          disabled={!valid || !report.replacements} onClick={onApply}>
          {valid ? tp('edit.applyChangesCount', report.replacements) : t('common.apply')}
        </QButton>
      </>}>
      {valid && original && (
        <p className={styles.confirmText}>
          {t('words.replaceAllConfirmBody', { word: original, replacement: options.replace ?? '' })}
        </p>
      )}
      {valid && !report.replacements && <QFieldNote text={t('edit.noChanges')} />}
      <p>{t('common.colonPair', { a: t('edit.scope'), b: scopeName })}</p>
      {valid && !!options.skip?.length && (
        <QFieldNote text={tp('words.outsideReview', options.skip.length)} />
      )}
      {error || (data && !valid) ? <QFieldNote className={styles.error} text={t('words.scanError')} />
        : <QPendingSpinner pending={!data} variant="inline" label={t('common.loading')} />}
    </QDialog>
  );
}
