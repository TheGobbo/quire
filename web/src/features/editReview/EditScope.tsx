import { useEffect, useMemo } from 'react';
import type { ReplaceReport, TypographyCleanReport } from '@/client/types';
import { useI18n } from '@/i18n';
import type { EditToolState } from '@/state/store/types';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QSegmentedControl } from '@/ui';
import { editChapterId, editScopeIds } from './editReviewModel';

function useScopeTargets() {
  return useStudioShallow((s) => ({
    scope: s.editTool.scope,
    bookId: s.activeVolumeId,
    book: s.structure?.volumes.find((v) => v.volume_id === s.activeVolumeId)?.node_ids,
    chapter: editChapterId(s),
    patchEditTool: s.patchEditTool,
  }));
}

export function useEditScopeIds() {
  const { scope, book, chapter } = useScopeTargets();
  return useMemo(() => editScopeIds(scope, book, chapter), [scope, book, chapter]);
}

// Only the accepted scan for this scope owns telemetry. Chapter pages can finish much later.
export function useReviewSummary(report: ReplaceReport | TypographyCleanReport | undefined) {
  const store = useStudioStoreApi();
  useEffect(() => {
    if (!report) return;
    const dryRunSummary = 'replacements' in report
      ? `replace_text dry-run: ${report.matches} match(es), ${report.replacements} replacement(s) across ${report.affected_nodes.length} chapter(s)`
      : `smart_typography dry-run: ${report.blocks_modified} block(s), ${report.titles_modified} title(s)`;
    store.setState({ dryRunSummary });
  }, [store, report]);
}

export function EditScope() {
  const { t } = useI18n();
  const { scope, bookId, book, chapter, patchEditTool } = useScopeTargets();
  return (
    <QSegmentedControl<EditToolState['scope']>
      ariaLabel={t('edit.scope')}
      value={scope}
      testId="edit-scope"
      options={[
        {
          value: 'manuscript',
          label: t('edit.scopeManuscript'),
          testId: 'edit-scope-manuscript',
        },
        {
          value: 'book',
          label: t('pane.volBadge', { id: bookId }),
          title: t('edit.scopeBook', { id: bookId }),
          disabled: !book?.length,
          testId: 'edit-scope-book',
        },
        {
          value: 'chapter',
          label: t('structure.kind.chapter'),
          title: chapter === null ? t('edit.tip.pickChapterFirst') : t('edit.scopeCurrentChapter'),
          disabled: chapter === null,
          testId: 'find-scope-current',
        },
      ]}
      onChange={(scope) =>
        patchEditTool({
          scope,
          skippedKeys: [],
          skipsResetChapter: null,
          currentOccurrenceKey: null,
          wordGroupIndex: 0,
        })
      }
    />
  );
}
