import { useCallback, useEffect, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import {
  modalDialogOpen,
  QButton,
  QPendingSpinner,
  QSheet,
  useBackDismiss,
  usePhoneLayout,
} from '@/ui';
import { Quote, RefreshCw, Replace } from '@/ui/icons';
import { EditReviewBody } from './EditReviewBody';
import styles from './EditReview.module.css';

/**
 * Desktop proofing column and phone full-sheet wrapper for `EditReviewBody` (`DA-10`).
 * Mounts beside `TextEditView` on desktop/tablet/short-landscape and as a `QSheet size="full"`
 * (with List/Rules drill-in and Peek/Return) on phone (`(max-width: 640px) and (min-height: 501px)`).
 */
export function EditReviewPanel({ showInlineRules = false }: { showInlineRules?: boolean } = {}) {
  const { t } = useI18n();
  const isPhone = usePhoneLayout();
  const { rightToolPanel, structure, projectGen, editTool, closeEditReview, patchEditTool } =
    useStudioShallow((s) => ({
      rightToolPanel: s.rightToolPanel,
      structure: s.structure,
      projectGen: s.projectGen,
      editTool: s.editTool,
      closeEditReview: s.closeEditReview,
      patchEditTool: s.patchEditTool,
    }));

  const scopeKey = `${projectGen}:${rightToolPanel ?? 'none'}`;
  const [prevScopeKey, setPrevScopeKey] = useState(scopeKey);
  const [rulesView, setRulesView] = useState(false);
  const [rescanRequest, setRescanRequest] = useState(0);
  const [scanPending, setScanPending] = useState(false);
  const [savedOpenNodes, setSavedOpenNodes] = useState<ReadonlySet<number> | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (rightToolPanel) {
      const active = document.activeElement;
      if (
        active instanceof HTMLElement &&
        active !== document.body &&
        !active.closest('[data-testid="smart-typography-dialog"], [data-testid="find-replace-dialog"]')
      ) {
        openerRef.current = active;
      }
    }
  }, [rightToolPanel]);

  const restoreFocusAfterClose = useCallback((panel: 'smart' | 'find' | null) => {
    const savedOpener = openerRef.current;
    window.requestAnimationFrame(() => {
      const fallbackTestId =
        panel === 'smart' ? 'ribbon-smart-typography' : 'ribbon-find-replace';
      const candidates = [
        savedOpener,
        document.querySelector<HTMLElement>(`[data-testid="${fallbackTestId}"]`),
        document.querySelector<HTMLElement>('[data-testid="ribbon-tab-edit"]'),
        document.querySelector<HTMLElement>('[data-testid="view-mode-edit"]'),
      ];
      for (const el of candidates) {
        if (el && el.isConnected && el.getClientRects().length > 0 && !el.closest('[inert]')) {
          el.focus();
          return;
        }
      }
    });
  }, []);

  if (prevScopeKey !== scopeKey) {
    setPrevScopeKey(scopeKey);
    setRulesView(false);
    setSavedOpenNodes(null);
  }

  const handleEscapeClose = useCallback(() => {
    const closingPanel = rightToolPanel;
    closeEditReview('return_to_quick');
    if (closingPanel === 'smart') {
      restoreFocusAfterClose(closingPanel);
    }
  }, [closeEditReview, rightToolPanel, restoreFocusAfterClose]);

  const handleButtonClose = useCallback(() => {
    const closingPanel = rightToolPanel;
    setRulesView(false);
    closeEditReview('close');
    restoreFocusAfterClose(closingPanel);
  }, [closeEditReview, rightToolPanel, restoreFocusAfterClose]);

  const handleReturnFromPeek = useCallback(() => {
    patchEditTool({ peeking: false });
  }, [patchEditTool]);

  const handleBackFromRules = useCallback(() => {
    setRulesView(false);
  }, []);

  const handleOpenNodesChange = useCallback((nodes: ReadonlySet<number>) => {
    setSavedOpenNodes(nodes);
  }, []);

  // Desktop Escape: returns Find review to Quick Find or closes Smart review.
  useEffect(() => {
    if (!rightToolPanel || isPhone) return;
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
  }, [rightToolPanel, isPhone, handleEscapeClose]);

  // Phone Rules sub-view history back layer (pops Rules -> List without closing the sheet).
  useBackDismiss(Boolean(isPhone && rightToolPanel && !editTool.peeking && rulesView), handleBackFromRules);

  // Phone Peek history back + Escape returns to the Review sheet one level at a time.
  const phonePeeking = Boolean(isPhone && rightToolPanel && structure && editTool.peeking);
  useBackDismiss(phonePeeking, handleReturnFromPeek);

  useEffect(() => {
    if (!phonePeeking) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      handleReturnFromPeek();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [phonePeeking, handleReturnFromPeek]);

  if (!rightToolPanel || !structure) return null;

  const baseTitle = rightToolPanel === 'smart' ? t('edit.smartTypography') : t('edit.findReplace');

  if (isPhone) {
    const sheetTitle =
      rulesView && rightToolPanel === 'smart' ? t('edit.rulesHeading') : baseTitle;
    return (
      <QSheet
        open={!editTool.peeking}
        size="full"
        onOpenChange={(open) => {
          if (!open) {
            if (rulesView) {
              setRulesView(false);
            } else {
              handleEscapeClose();
            }
          }
        }}
        title={sheetTitle}
        icon={
          rulesView ? undefined : rightToolPanel === 'smart' ? (
            <Quote size={16} aria-hidden="true" />
          ) : (
            <Replace size={16} aria-hidden="true" />
          )
        }
        onBack={rulesView ? handleBackFromRules : undefined}
        onCloseClick={handleButtonClose}
        backLabel={t('common.back')}
        closeAriaLabel={t('common.colonPair', { a: t('common.close'), b: baseTitle })}
        closeTestId="btn-edit-review-close"
        testId={rightToolPanel === 'smart' ? 'smart-typography-dialog' : 'find-replace-dialog'}
        bodyScrollable={false}
        headerActions={
          !rulesView ? (
            <QButton
              variant="ghost"
              size="xs"
              disabled={rightToolPanel === 'find' && !editTool.findQuery}
              icon={
                scanPending ? (
                  <QPendingSpinner pending={scanPending} variant="compact" label={t('common.loading')} />
                ) : (
                  <RefreshCw size={14} />
                )
              }
              ariaLabel={t('edit.dryRun')}
              title={t('edit.dryRun')}
              testId={rightToolPanel === 'smart' ? 'btn-smart-dry-run' : 'btn-replace-dry-run'}
              onClick={() => setRescanRequest((n) => n + 1)}
            />
          ) : undefined
        }
      >
        <EditReviewBody
          key={`${projectGen}:${rightToolPanel}`}
          mode={rightToolPanel}
          onClose={handleButtonClose}
          phoneMode
          rulesView={rulesView}
          onOpenRules={() => setRulesView(true)}
          rescanRequest={rescanRequest}
          onScanPendingChange={setScanPending}
          initialOpenNodes={savedOpenNodes}
          onOpenNodesChange={handleOpenNodesChange}
          onJumpPeek={() => patchEditTool({ peeking: true })}
        />
      </QSheet>
    );
  }

  return (
    <aside className={styles.reviewPanel} aria-label={baseTitle}>
      <EditReviewBody
        key={`${projectGen}:${rightToolPanel}`}
        mode={rightToolPanel}
        onClose={handleButtonClose}
        showInlineRules={showInlineRules}
      />
    </aside>
  );
}
