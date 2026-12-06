import { useCallback, useEffect } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { modalDialogOpen } from '@/ui';
import { EditReviewBody } from './EditReviewBody';
import styles from './EditReview.module.css';

/**
 * Desktop proofing column wrapper for `EditReviewBody` (`DA-10`).
 * Mounts beside `TextEditView` inside `CanvasArea` and honors unified Escape ordering.
 */
export function EditReviewPanel({ showInlineRules = false }: { showInlineRules?: boolean } = {}) {
  const { t } = useI18n();
  const { rightToolPanel, structure, projectGen, closeEditReview } = useStudioShallow((s) => ({
    rightToolPanel: s.rightToolPanel,
    structure: s.structure,
    projectGen: s.projectGen,
    closeEditReview: s.closeEditReview,
  }));

  const handleEscapeClose = useCallback(() => {
    closeEditReview('return_to_quick');
  }, [closeEditReview]);

  const handleButtonClose = useCallback(() => {
    closeEditReview('close');
  }, [closeEditReview]);

  useEffect(() => {
    if (!rightToolPanel) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      handleEscapeClose();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [rightToolPanel, handleEscapeClose]);

  if (!rightToolPanel || !structure) return null;

  return (
    <aside
      className={styles.reviewPanel}
      aria-label={rightToolPanel === 'smart' ? t('edit.smartTypography') : t('edit.findReplace')}
    >
      <EditReviewBody
        key={`${projectGen}:${rightToolPanel}`}
        mode={rightToolPanel}
        onClose={handleButtonClose}
        showInlineRules={showInlineRules}
      />
    </aside>
  );
}
