import { useCallback, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QSheet, useBackDismiss, usePhoneLayout } from '@/ui';
import { PROOFING_CHROME, ProofingRescanButton } from './ProofingReviewFrame';
import { useReviewEscape, useReviewOpener } from './proofingReviewHooks';
import { proofingTool } from './proofingTools';
import styles from './EditReview.module.css';

/**
 * Desktop proofing column and phone full-sheet wrapper for the active tool's review body (`DA-10`).
 * Mounts beside `TextEditView` on desktop/tablet/short-landscape and as a `QSheet size="full"`
 * (with List/Rules drill-in and Peek/Return) on phone (`(max-width: 640px) and (min-height: 501px)`).
 * The body comes from `proofingTool(tool).ReviewBody` and renders inside `ProofingReviewFrame`.
 */
export function EditReviewPanel() {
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
  const restoreOpener = useReviewOpener(rightToolPanel);

  if (prevScopeKey !== scopeKey) {
    setPrevScopeKey(scopeKey);
    setRulesView(false);
    setSavedOpenNodes(null);
  }

  const handleEscapeClose = useCallback(() => {
    const closingPanel = rightToolPanel;
    closeEditReview('return_to_quick');
    if (closingPanel && !PROOFING_CHROME[closingPanel].escapeReturnsToQuickFind) {
      restoreOpener(closingPanel);
    }
  }, [closeEditReview, rightToolPanel, restoreOpener]);

  const handleButtonClose = useCallback(() => {
    const closingPanel = rightToolPanel;
    setRulesView(false);
    closeEditReview('close');
    if (closingPanel) restoreOpener(closingPanel);
  }, [closeEditReview, rightToolPanel, restoreOpener]);

  const handleReturnFromPeek = useCallback(() => {
    patchEditTool({ peeking: false });
  }, [patchEditTool]);

  const handleBackFromRules = useCallback(() => {
    setRulesView(false);
  }, []);

  const handleOpenNodesChange = useCallback((nodes: ReadonlySet<number>) => {
    setSavedOpenNodes(nodes);
  }, []);

  // Desktop Escape: returns Find review to Quick Find or closes the review.
  useReviewEscape(Boolean(rightToolPanel && !isPhone), handleEscapeClose);

  // Phone Rules sub-view history back layer (pops Rules -> List without closing the sheet).
  useBackDismiss(Boolean(isPhone && rightToolPanel && !editTool.peeking && rulesView), handleBackFromRules);

  // Phone Peek history back + Escape returns to the Review sheet one level at a time.
  const phonePeeking = Boolean(isPhone && rightToolPanel && structure && editTool.peeking);
  useBackDismiss(phonePeeking, handleReturnFromPeek);
  useReviewEscape(phonePeeking, handleReturnFromPeek);

  if (!rightToolPanel || !structure) return null;

  const tool = rightToolPanel;
  const { titleKey, ReviewBody } = proofingTool(tool);
  const chrome = PROOFING_CHROME[tool];
  const baseTitle = t(titleKey);

  if (isPhone) {
    const sheetTitle = rulesView && chrome.rulesTitleKey ? t(chrome.rulesTitleKey) : baseTitle;
    const Icon = chrome.icon;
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
        icon={rulesView ? undefined : <Icon size={16} aria-hidden="true" />}
        onBack={rulesView ? handleBackFromRules : undefined}
        onCloseClick={handleButtonClose}
        backLabel={t('common.back')}
        closeAriaLabel={t('common.colonPair', { a: t('common.close'), b: baseTitle })}
        closeTestId="btn-edit-review-close"
        testId={chrome.dialogTestId}
        bodyScrollable={false}
        headerActions={
          !rulesView ? (
            <ProofingRescanButton
              tool={tool}
              pending={scanPending}
              iconSize={14}
              onRescan={() => setRescanRequest((n) => n + 1)}
            />
          ) : undefined
        }
      >
        <ReviewBody
          key={`${projectGen}:${tool}`}
          tool={tool}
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
      <ReviewBody key={`${projectGen}:${tool}`} tool={tool} onClose={handleButtonClose} />
    </aside>
  );
}
