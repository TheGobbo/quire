import { useState } from 'react';
import { SplitChaptersReviewBody } from '@/features/splitChapters/SplitChaptersReviewBody';
import { useI18n } from '@/i18n';
import { proofingToolOf } from '@/state/store/helpers';
import { type ProofingTool, useStudioShallow } from '@/state/studioStore';
import { QDialog, QSegmentedControl, QSelect, useMediaQuery } from '@/ui';
import { proofingTools } from './ProofingReviewFrame';
import { TextDiffReviewBody } from './TextDiffReviewBody';
import styles from './EditReview.module.css';

/** Keep the dialog and its original focus target alive while a pass changes its actions. */
export function ProofingDialog({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const [header, setHeader] = useState<HTMLDivElement | null>(null);
  const [footer, setFooter] = useState<HTMLDivElement | null>(null);
  const { tool, setProofingTool, openSplitChapters, canSplit } = useStudioShallow((s) => ({
    tool: proofingToolOf(s),
    setProofingTool: s.setProofingTool,
    openSplitChapters: s.openSplitChapters,
    canSplit: s.capabilities.can_typeset,
  }));
  const compact = useMediaQuery('(max-width: 760px)');
  if (!tool) return null;
  const choose = (next: ProofingTool) => {
    if (next === tool) return;
    if (next === 'chapters') openSplitChapters();
    else setProofingTool(next);
  };
  const switcher = {
    ariaLabel: t('ribbon.group.proofing'),
    value: tool,
    onChange: choose,
    testId: 'proofing-tool',
    options: (Object.keys(proofingTools) as ProofingTool[]).map((value) => ({
      value, label: t(proofingTools[value].title), testId: 'proofing-tool-' + value,
      disabled: value === 'chapters' && !canSplit,
    })),
  };

  const slots = { compact, header, footer, mobileSwitcher: compact && <QSelect {...switcher} /> };
  return (
    <QDialog
      open
      size="xl"
      bodyLayout="fill"
      title={t('ribbon.group.proofing')}
      testId={proofingTools[tool].id}
      onOpenChange={(open) => { if (!open) onClose(); }}
      headerActions={
        <>
          {!compact && <QSegmentedControl {...switcher} />}
          <div ref={setHeader} className={styles.actionSlot} />
        </>
      }
      footer={<div ref={setFooter} className={styles.actionSlot} />}
    >
      {tool === 'chapters'
        ? <SplitChaptersReviewBody tool={tool} slots={slots} onClose={onClose} />
        : <TextDiffReviewBody key={tool} tool={tool} slots={slots} onClose={onClose} />}
    </QDialog>
  );
}
