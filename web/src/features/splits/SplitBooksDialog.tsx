import { useEffect, useRef, useState } from 'react';
import studioStyles from '@/components/studio.module.css';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { activeModalOf, useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog } from '@/ui';
import { SplitsBody, type SplitsBodyHandle } from './SplitsBody';

/** Loads the complete literary tree when the initial window was truncated (200 top-level nodes). */
function SplitBooksLoading() {
  const { t } = useI18n();
  const { loadAllTreeNodes, closeSplitEditor } = useStudioShallow((s) => ({
    loadAllTreeNodes: s.loadAllTreeNodes,
    closeSplitEditor: s.closeSplitEditor,
  }));

  useEffect(() => {
    let live = true;
    void loadAllTreeNodes().then((report) => {
      if (live && (!report || report.tree_truncated)) closeSplitEditor();
    });
    return () => {
      live = false;
    };
  }, [loadAllTreeNodes, closeSplitEditor]);

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) closeSplitEditor();
      }}
      title={t('structure.explicitTitle')}
      size="lg"
      testId="split-books-dialog"
    >
      <div className={studioStyles.optHint} role="status" data-testid="split-books-loading">
        {t('pane.loadingChapters')}
      </div>
    </QDialog>
  );
}

/**
 * Unified "Split into Books" modal dialog (`DA-10`), replacing both Auto-Split and Explicit Splits.
 * Mounts pure reusable `SplitsBody` inside a wide `QDialog` with standard dirty-guard protection.
 */
export function SplitBooksDialog() {
  const { t } = useI18n();
  const { structure, splitEditorRequest, closeSplitEditor } = useStudioShallow((s) => ({
    structure: s.structure,
    splitEditorRequest: activeModalOf(s, 'splitBooks'),
    closeSplitEditor: s.closeSplitEditor,
  }));

  const bodyRef = useRef<SplitsBodyHandle | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const [dirty, setDirty, isDirtyRef] = useDirtyState(false);
  const [applying, setApplying] = useState(false);

  useEffect(() => {
    if (splitEditorRequest) {
      const active = document.activeElement;
      openerRef.current = active instanceof HTMLElement ? active : null;
    }
  }, [splitEditorRequest]);

  const closeAndReturnFocus = () => {
    setDirty(false);
    closeSplitEditor();
    window.requestAnimationFrame(() => {
      const target = openerRef.current;
      if (target && target.isConnected && target.getClientRects().length > 0) {
        target.focus();
      } else {
        document.querySelector<HTMLElement>('[data-testid="ribbon-split-books"]')?.focus();
      }
    });
  };

  const dirtyGuard = useDirtyGuard(dirty, () => {
    bodyRef.current?.cancelInnerEdit();
    setDirty(false);
  }, isDirtyRef);

  if (!splitEditorRequest || !structure || !structure.capabilities.can_split_volumes) return null;
  if (structure.tree_truncated) return <SplitBooksLoading />;

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (open || applying) return;
        closeAndReturnFocus();
      }}
      title={t('structure.explicitTitle')}
      size="lg"
      testId="split-books-dialog"
      dirtyGuard={applying ? undefined : dirtyGuard}
      footer={({ requestClose }) => (
        <>
          <QButton
            variant="secondary"
            size="sm"
            held={applying}
            onClick={() => {
              if (!applying) requestClose();
            }}
          >
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            size="sm"
            disabled={!dirty}
            busy={applying}
            reserveBusyWidth
            title={!dirty ? t('tip.nothingToSave') : undefined}
            testId="confirm-split-books"
            onClick={() => void bodyRef.current?.apply()}
          >
            {t('common.apply')}
          </QButton>
        </>
      )}
    >
      <SplitsBody
        structure={structure}
        initialTargetPages={splitEditorRequest.targetPages}
        bodyRef={bodyRef}
        onDirtyChange={setDirty}
        onApplyingChange={setApplying}
        onApplied={closeAndReturnFocus}
      />
    </QDialog>
  );
}
