import { lazy, Suspense, useLayoutEffect, useState } from 'react';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { SplitChaptersReviewBody } from '@/features/splitChapters/SplitChaptersReviewBody';
import { useI18n } from '@/i18n';
import { proofingToolOf } from '@/state/store/helpers';
import { type ProofingTool, type StudioState, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QDialog, type QDialogActions, QPendingSpinner, QSegmentedControl, QSelect, useMediaQuery } from '@/ui';
import { proofingTools } from './ProofingReviewFrame';
import { TextDiffReviewBody } from './TextDiffReviewBody';
import styles from './EditReview.module.css';

const ReviewWordsBody = lazy(() => import('./ReviewWordsBody'));

function hasSkips(s: StudioState) {
  const { skippedKeys, returnToWords } = s.editTool;
  return (skippedKeys.length > 0 && skippedKeys !== returnToWords?.skippedKeys) || s.splitTool.excludedKeys.length > 0;
}

/** Keep the dialog and its original focus target alive while a pass changes its actions. */
export function ProofingDialog({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const [header, setHeader] = useState<HTMLDivElement | null>(null);
  const [footer, setFooter] = useState<HTMLDivElement | null>(null);
  const { tool, setProofingTool, openSplitChapters, canSplit, projectGen } = useStudioShallow((s) => ({
    tool: proofingToolOf(s),
    projectGen: s.projectGen,
    setProofingTool: s.setProofingTool,
    openSplitChapters: s.openSplitChapters,
    canSplit: s.capabilities.can_typeset,
  }));
  const store = useStudioStoreApi();
  const [dirty, setDirty, isDirty] = useDirtyState(hasSkips(store.getState()));
  useLayoutEffect(() => {
    setDirty(hasSkips(store.getState()));
    return store.subscribe((next, prev) => {
      if (hasSkips(next) !== hasSkips(prev)) setDirty(hasSkips(next));
    });
  }, [store, setDirty]);
  const guard = useDirtyGuard(dirty, undefined, isDirty);
  const [applying, setApplying] = useState(false);
  const compact = useMediaQuery('(max-width: 760px)');
  if (!tool) return null;
  const choose = (next: ProofingTool) => {
    if (next === tool) return;
    if (next === 'chapters') openSplitChapters();
    else setProofingTool(next);
  };
  const switcher = ({ requestGuard }: QDialogActions) => ({
    ariaLabel: t('ribbon.group.proofing'),
    value: tool,
    disabled: applying,
    onChange: (next: ProofingTool) => { if (next !== tool) requestGuard(() => choose(next)); },
    testId: 'proofing-tool',
    options: (Object.keys(proofingTools) as ProofingTool[]).map((value) => ({
      value, label: t(proofingTools[value].title), testId: 'proofing-tool-' + value,
      disabled: value === 'chapters' && !canSplit,
    })),
  });
  return (
    <QDialog
      open
      size="xl"
      bodyLayout="fill"
      title={t('ribbon.group.proofing')}
      testId={proofingTools[tool].id}
      onOpenChange={(open) => { if (!open) onClose(); }}
      dismissDisabled={applying}
      dirtyGuard={guard}
      headerActions={(dialog) => (
        <>
          {!compact && <QSegmentedControl {...switcher(dialog)} />}
          <div ref={setHeader} className={styles.actionSlot} />
        </>
      )}
      footer={<div ref={setFooter} className={styles.actionSlot} />}
    >
      {(dialog) => {
        const slots = {
          compact, header, footer, dialog, applying, setApplying,
          mobileSwitcher: compact && <QSelect {...switcher(dialog)} />,
        };
        if (tool === 'words') return (
          <Suspense fallback={<QPendingSpinner pending variant="inline" label={t('common.loading')} />}>
            <ReviewWordsBody key={projectGen} tool={tool} slots={slots} onClose={onClose} />
          </Suspense>
        );
        return tool === 'chapters'
          ? <SplitChaptersReviewBody tool={tool} slots={slots} onClose={onClose} />
          : <TextDiffReviewBody key={tool} tool={tool} slots={slots} onClose={onClose} />;
      }}
    </QDialog>
  );
}
